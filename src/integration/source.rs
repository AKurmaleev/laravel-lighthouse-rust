//! The [`DataSource`] on the framework's query builder, validation, hashing and rate limiter.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use ::laravel::db::{self, AnyRow, Builder, Decode, FromRow, Values, col};
use ::laravel::validation::{DatabaseRules, Rule, Rules, ValidationError};
use futures_util::future::BoxFuture;
use serde_json::{Map, Value as Json};

use crate::datasource::{DataSource, Mutation, MutationOutput, Row};
use crate::error::{Error, Result};
use crate::query::{Aggregate, Condition, DatePart, Operator, QuerySpec, TextPosition};
use crate::rules::{FieldRules, RuleSpec, ValueKind};

/// A row decoded without a struct: every column becomes a JSON value.
struct DynRow(Row);

fn decode_column(row: &AnyRow, index: usize) -> Json {
    fn attempt<T: Decode>(row: &AnyRow, index: usize) -> Option<Option<T>> {
        Option::<T>::decode(row, index).ok()
    }

    if let Some(value) = attempt::<i64>(row, index) {
        return value.map_or(Json::Null, Json::from);
    }
    if let Some(value) = attempt::<f64>(row, index) {
        return value.map_or(Json::Null, |value| {
            serde_json::Number::from_f64(value).map_or(Json::Null, Json::Number)
        });
    }
    if let Some(value) = attempt::<String>(row, index) {
        return value.map_or(Json::Null, Json::String);
    }
    if let Some(value) = attempt::<bool>(row, index) {
        return value.map_or(Json::Null, Json::Bool);
    }
    if let Some(value) = attempt::<jiff::Timestamp>(row, index) {
        return value.map_or(Json::Null, |value| Json::String(value.to_string()));
    }
    if let Some(value) = attempt::<jiff::civil::DateTime>(row, index) {
        return value.map_or(Json::Null, |value| Json::String(value.to_string()));
    }
    if let Some(value) = attempt::<jiff::civil::Date>(row, index) {
        return value.map_or(Json::Null, |value| Json::String(value.to_string()));
    }
    if let Some(value) = attempt::<jiff::civil::Time>(row, index) {
        return value.map_or(Json::Null, |value| Json::String(value.to_string()));
    }
    if let Some(value) = attempt::<::laravel::numeric::Decimal>(row, index) {
        return value.map_or(Json::Null, |value| Json::String(value.to_string()));
    }
    if let Some(value) = attempt::<Json>(row, index) {
        return value.unwrap_or(Json::Null);
    }

    Json::Null
}

impl FromRow for DynRow {
    fn from_row(row: &AnyRow) -> ::laravel::Result<Self> {
        let names: Vec<String> = row.column_names().into_iter().map(str::to_owned).collect();
        let mut out = Map::new();

        for (index, name) in names.into_iter().enumerate() {
            out.insert(name, decode_column(row, index));
        }

        Ok(Self(out))
    }
}

fn internal(error: impl std::fmt::Display) -> Error {
    Error::internal(error)
}

/// A JSON value as a bound database value.
fn bind(value: &Json) -> db::Value<'static> {
    match value {
        Json::Null => db::Value::Text(None),
        Json::Bool(flag) => db::Value::Boolean(Some(*flag)),
        Json::Number(number) => {
            if let Some(int) = number.as_i64() {
                db::Value::BigInteger(Some(int))
            } else if let Some(unsigned) = number.as_u64() {
                db::Value::UnsignedInteger(Some(unsigned))
            } else {
                db::Value::Double(number.as_f64())
            }
        }
        Json::String(text) => db::Value::Text(Some(Cow::Owned(text.clone()))),
        other => db::Value::Text(Some(Cow::Owned(other.to_string()))),
    }
}

fn binds(values: &[Json]) -> Vec<db::Value<'static>> {
    values.iter().map(bind).collect()
}

fn to_condition(condition: &Condition) -> db::Condition {
    match condition {
        Condition::Compare {
            column,
            operator,
            value,
            part,
        } => {
            let mut expr = col(column);
            expr = match part {
                None => expr,
                Some(DatePart::Date) => expr.date(),
                Some(DatePart::Year) => expr.year(),
                Some(DatePart::Month) => expr.month(),
                Some(DatePart::Day) => expr.day(),
                Some(DatePart::Time) => expr.time(),
            };

            match (operator, value) {
                (Operator::Eq, Json::Null) => expr.is_null(),
                (Operator::Ne, Json::Null) => expr.is_not_null(),
                (Operator::Eq, value) => expr.eq(bind(value)),
                (Operator::Ne, value) => expr.ne(bind(value)),
                (Operator::Lt, value) => expr.lt(bind(value)),
                (Operator::Le, value) => expr.le(bind(value)),
                (Operator::Gt, value) => expr.gt(bind(value)),
                (Operator::Ge, value) => expr.ge(bind(value)),
                (Operator::Like, value) => expr.like(bind(value)),
                (Operator::NotLike, value) => !expr.like(bind(value)),
            }
        }
        Condition::In { column, values, negate } => {
            if *negate {
                col(column).is_not_in(binds(values))
            } else {
                col(column).is_in(binds(values))
            }
        }
        Condition::Between {
            column,
            low,
            high,
            negate,
        } => {
            let between = col(column).between(bind(low), bind(high));
            if *negate { !between } else { between }
        }
        Condition::Null { column, negate } => {
            if *negate {
                col(column).is_not_null()
            } else {
                col(column).is_null()
            }
        }
        Condition::Text {
            column,
            position,
            value,
        } => match position {
            TextPosition::Contains => col(column).contains(value),
            TextPosition::StartsWith => col(column).starts_with(value),
            TextPosition::EndsWith => col(column).ends_with(value),
            TextPosition::Exact => col(column).eq(value.as_str()),
        },
        Condition::JsonContains { column, value } => match value {
            // Containing a list means containing each of its items.
            Json::Array(items) => db::all(
                items
                    .iter()
                    .map(|item| col(column).json_contains(bind(item)))
                    .collect::<Vec<_>>(),
            ),
            other => col(column).json_contains(bind(other)),
        },
        Condition::All(conditions) => db::all(conditions.iter().map(to_condition).collect::<Vec<_>>()),
        Condition::Any(conditions) => db::any(conditions.iter().map(to_condition).collect::<Vec<_>>()),
        Condition::Not(inner) => !to_condition(inner),
    }
}

/// The query builder for a spec: conditions, and optionally ordering and paging.
fn builder(spec: &QuerySpec, with_order: bool) -> Builder {
    let mut query = db::table(spec.table.as_str());

    for item in &spec.conditions {
        query = query.filter(to_condition(item));
    }

    if with_order {
        for order in &spec.orders {
            query = query.order_by(if order.descending {
                col(&order.column).desc()
            } else {
                col(&order.column).asc()
            });
        }
        if let Some(limit) = spec.limit {
            query = query.limit(limit);
        }
        if let Some(offset) = spec.offset {
            if spec.limit.is_none() {
                query = query.limit(u64::MAX >> 1);
            }
            query = query.offset(offset);
        }
    }

    query
}

/// The timestamp columns a table has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Timestamps {
    pub(crate) created_at: Option<String>,
    pub(crate) updated_at: Option<String>,
}

/// The data source behind the `/graphql` route.
pub(crate) struct LaravelSource {
    known: HashMap<String, Timestamps>,
    discovered: Mutex<HashMap<String, Timestamps>>,
    transactional: bool,
}

impl LaravelSource {
    pub(crate) fn new(known: HashMap<String, Timestamps>, transactional: bool) -> Self {
        Self {
            known,
            discovered: Mutex::new(HashMap::new()),
            transactional,
        }
    }

    async fn timestamps(&self, table: &str) -> Result<Timestamps> {
        if let Some(known) = self.known.get(table) {
            return Ok(known.clone());
        }

        if let Some(found) = self.discovered.lock().ok().and_then(|cache| cache.get(table).cloned()) {
            return Ok(found);
        }

        let connection = db::default_connection().map_err(internal)?;
        let columns = connection.schema().columns(table).await.map_err(internal)?;
        let has = |name: &str| columns.iter().any(|column| column.name == name);
        let found = Timestamps {
            created_at: has("created_at").then(|| "created_at".to_owned()),
            updated_at: has("updated_at").then(|| "updated_at".to_owned()),
        };

        if let Ok(mut cache) = self.discovered.lock() {
            cache.insert(table.to_owned(), found.clone());
        }

        Ok(found)
    }
}

fn values(row: &Row) -> Values {
    row.iter()
        .fold(Values::new(), |values, (column, value)| values.set(column, bind(value)))
}

fn now() -> Json {
    Json::String(::laravel::now().timestamp().strftime("%Y-%m-%d %H:%M:%S").to_string())
}

async fn find(table: &str, key: &str, id: &Json) -> ::laravel::Result<Option<Row>> {
    let row: Option<DynRow> = db::table(table).filter(col(key).eq(bind(id))).first().await?;
    Ok(row.map(|row| row.0))
}

async fn create(table: &str, key: &str, mut row: Row, stamps: &Timestamps) -> ::laravel::Result<Option<Row>> {
    for column in [&stamps.created_at, &stamps.updated_at].into_iter().flatten() {
        row.entry(column.clone()).or_insert_with(now);
    }

    match row.get(key).filter(|id| !id.is_null()).cloned() {
        Some(id) => {
            db::table(table).insert(values(&row)).await?;
            find(table, key, &id).await
        }
        None => {
            let id = db::table(table).insert_get_id(values(&row), key).await?;
            find(table, key, &Json::from(id)).await
        }
    }
}

async fn update(
    table: &str,
    key: &str,
    id: &Json,
    mut row: Row,
    stamps: &Timestamps,
) -> ::laravel::Result<Option<Row>> {
    if find(table, key, id).await?.is_none() {
        return Ok(None);
    }

    row.remove(key);
    if let Some(column) = &stamps.updated_at {
        row.entry(column.clone()).or_insert_with(now);
    }

    if !row.is_empty() {
        db::table(table)
            .filter(col(key).eq(bind(id)))
            .update(values(&row))
            .await?;
    }

    find(table, key, id).await
}

async fn run(mutation: &Mutation, stamps: &HashMap<String, Timestamps>) -> ::laravel::Result<MutationOutput> {
    let empty = Timestamps::default();

    match mutation {
        Mutation::Create { table, key, values } => {
            let stamps = stamps.get(table).unwrap_or(&empty);
            Ok(MutationOutput::One(create(table, key, values.clone(), stamps).await?))
        }
        Mutation::Update { table, key, id, values } => {
            let stamps = stamps.get(table).unwrap_or(&empty);
            Ok(MutationOutput::One(
                update(table, key, id, values.clone(), stamps).await?,
            ))
        }
        Mutation::Upsert {
            table,
            key,
            identifying,
            values,
        } => {
            let stamps = stamps.get(table).unwrap_or(&empty);
            let columns: Vec<&String> = if identifying.is_empty() {
                vec![key]
            } else {
                identifying.iter().collect()
            };

            let existing = if columns
                .iter()
                .all(|column| values.get(*column).is_some_and(|value| !value.is_null()))
            {
                let mut query = db::table(table.as_str());
                for column in &columns {
                    query = query.filter(col(column.as_str()).eq(bind(&values[column.as_str()])));
                }
                let found: Option<DynRow> = query.first().await?;
                found.map(|row| row.0)
            } else {
                None
            };

            match existing.and_then(|row| row.get(key).cloned()) {
                Some(id) => Ok(MutationOutput::One(
                    update(table, key, &id, values.clone(), stamps).await?,
                )),
                None => Ok(MutationOutput::One(create(table, key, values.clone(), stamps).await?)),
            }
        }
        Mutation::Delete { query } => {
            let rows: Vec<DynRow> = builder(query, true).get().await?;
            if !rows.is_empty() {
                builder(query, false).delete().await?;
            }
            Ok(MutationOutput::Many(rows.into_iter().map(|row| row.0).collect()))
        }
    }
}

fn aggregate_expr(function: Aggregate, column: &str) -> db::Expr {
    let expr = col(column);
    match function {
        Aggregate::Count => expr.count(),
        Aggregate::CountDistinct => expr.count_distinct(),
        Aggregate::Sum => expr.sum(),
        Aggregate::Avg => expr.avg(),
        Aggregate::Min => expr.min(),
        Aggregate::Max => expr.max(),
    }
}

impl DataSource for LaravelSource {
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        Box::pin(async move {
            let rows: Vec<DynRow> = builder(&query, true).get().await.map_err(internal)?;
            Ok(rows.into_iter().map(|row| row.0).collect())
        })
    }

    fn aggregate(
        &self,
        query: QuerySpec,
        function: Aggregate,
        column: String,
        group_by: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        Box::pin(async move {
            let base = builder(&query, false);
            let expr = aggregate_expr(function, &column).alias("lighthouse_aggregate");

            let rows: Vec<DynRow> = match &group_by {
                Some(group) => base
                    .select((group.as_str(), expr))
                    .group_by([group.as_str()])
                    .get()
                    .await
                    .map_err(internal)?,
                None => base.select([expr]).get().await.map_err(internal)?,
            };

            Ok(rows
                .into_iter()
                .map(|row| {
                    let key = group_by
                        .as_ref()
                        .and_then(|group| row.0.get(group).cloned())
                        .unwrap_or(Json::Null);
                    let value = row.0.get("lighthouse_aggregate").cloned().unwrap_or(Json::Null);
                    (key, value)
                })
                .collect())
        })
    }

    fn mutate(&self, mutations: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        Box::pin(async move {
            // Read the table columns before the transaction holds the connection.
            let mut stamps = HashMap::new();
            for mutation in &mutations {
                let table = match mutation {
                    Mutation::Create { table, .. }
                    | Mutation::Update { table, .. }
                    | Mutation::Upsert { table, .. } => table,
                    Mutation::Delete { .. } => continue,
                };
                if !stamps.contains_key(table) {
                    stamps.insert(table.clone(), self.timestamps(table).await?);
                }
            }

            let stamps = &stamps;
            let mutations = &mutations;
            let work = async move || {
                let mut outputs = Vec::with_capacity(mutations.len());
                for mutation in mutations {
                    outputs.push(run(mutation, stamps).await?);
                }
                Ok::<_, ::laravel::Error>(outputs)
            };

            if self.transactional {
                db::transaction(async |_| work().await).await.map_err(internal)
            } else {
                work().await.map_err(internal)
            }
        })
    }

    fn validate(&self, rules: Vec<FieldRules>, input: Row) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let mut set = Rules::new();

            for field in rules {
                let mut list = Vec::new();
                for spec in &field.rules {
                    match spec.name.as_str() {
                        "nullable" => set = set.nullable(field.path.clone()),
                        "sometimes" => set = set.sometimes(field.path.clone()),
                        _ => {}
                    }

                    let message = field
                        .messages
                        .iter()
                        .find(|(rule, _)| rule == &spec.name)
                        .map(|(_, message)| message.clone());

                    for rule in to_rules(spec, field.kind, &field.path)? {
                        list.push(match &message {
                            Some(message) => rule.message(message.clone()),
                            None => rule,
                        });
                    }
                }

                set = set.field(field.path.clone(), list);
                if let Some(attribute) = field.attribute {
                    set = set.label(field.path, attribute);
                }
            }

            match set.validate(&input).await {
                Ok(()) => Ok(()),
                Err(ValidationError::Invalid(errors)) => Err(Error::validation(errors.errors().clone())),
                Err(ValidationError::Failed(error)) => Err(internal(error)),
            }
        })
    }

    fn hash(&self, value: String) -> BoxFuture<'_, Result<String>> {
        Box::pin(async move {
            let hashed = ::laravel::hash::make(&value).await.map_err(internal)?;
            Ok(String::from(hashed))
        })
    }

    fn throttle(&self, key: String, max_attempts: u32, decay: Duration) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async move {
            let span = jiff::SignedDuration::try_from(decay).map_err(internal)?;
            let limit = ::laravel::rate_limit::Limit::per(max_attempts.max(1), span);

            match ::laravel::rate_limit::attempt(&key, limit).await.map_err(internal)? {
                Ok(_) => Ok(true),
                Err(_) => Ok(false),
            }
        })
    }
}

fn number(value: &str) -> Result<f64> {
    value
        .parse::<f64>()
        .map_err(|_| Error::internal(format!("the rule parameter [{value}] is not a number")))
}

fn size(value: &str) -> Result<usize> {
    value
        .parse::<usize>()
        .map_err(|_| Error::internal(format!("the rule parameter [{value}] is not a whole number")))
}

fn strip_delimiters(pattern: &str) -> String {
    let mut chars = pattern.chars();
    match (chars.next(), pattern.rfind(|ch: char| !ch.is_ascii_alphabetic())) {
        (Some(delimiter), Some(end))
            if !delimiter.is_alphanumeric() && end > 0 && pattern[end..].starts_with(delimiter) =>
        {
            let flags = &pattern[end + delimiter.len_utf8()..];
            let body = &pattern[delimiter.len_utf8()..end];
            if flags.is_empty() {
                body.to_owned()
            } else {
                format!("(?{flags}){body}")
            }
        }
        _ => pattern.to_owned(),
    }
}

/// Map a Laravel rule string onto the framework's rules.
fn to_rules(spec: &RuleSpec, kind: ValueKind, path: &str) -> Result<Vec<Rule>> {
    let params = &spec.params;
    let first = params.first().map(String::as_str).unwrap_or_default();
    let second = params.get(1).map(String::as_str).unwrap_or_default();
    let field_name = path.rsplit('.').next().unwrap_or(path).to_owned();

    Ok(match spec.name.as_str() {
        "nullable" | "sometimes" | "integer" | "numeric" | "boolean" | "array" => Vec::new(),
        "required" => vec![Rule::required()],
        "filled" => vec![Rule::filled()],
        "present" => vec![Rule::present()],
        "missing" => vec![Rule::missing()],
        "prohibited" => vec![Rule::prohibited()],
        "accepted" => vec![Rule::accepted()],
        "declined" => vec![Rule::declined()],
        "bail" => vec![Rule::bail()],
        "string" => vec![Rule::string()],
        "email" => vec![Rule::email()],
        "url" => vec![Rule::url(params.clone())],
        "uuid" => vec![Rule::uuid(
            params.first().and_then(|version| version.parse::<u8>().ok()),
        )],
        "ulid" => vec![Rule::ulid()],
        "ip" => vec![Rule::ip()],
        "ipv4" => vec![Rule::ipv4()],
        "ipv6" => vec![Rule::ipv6()],
        "mac_address" => vec![Rule::mac_address()],
        "json" => vec![Rule::json()],
        "alpha" => vec![Rule::alpha()],
        "alpha_num" => vec![Rule::alpha_num()],
        "alpha_dash" => vec![Rule::alpha_dash()],
        "ascii" => vec![Rule::ascii()],
        "lowercase" => vec![Rule::lowercase()],
        "uppercase" => vec![Rule::uppercase()],
        "confirmed" => vec![Rule::confirmed()],
        "date" => vec![Rule::date()],
        "timezone" => vec![Rule::timezone()],
        "hex_color" => vec![Rule::hex_color()],
        "base64" => vec![Rule::base64()],
        "distinct" => vec![Rule::distinct()],
        "list" => vec![Rule::list()],
        "file" => vec![Rule::file()],
        "image" => vec![Rule::image()],
        "min" => match kind {
            ValueKind::Number => vec![Rule::min_value(number(first)?)],
            ValueKind::List => vec![Rule::min_items(size(first)?)],
            _ => vec![Rule::min_length(size(first)?)],
        },
        "max" => match kind {
            ValueKind::Number => vec![Rule::max_value(number(first)?)],
            ValueKind::List => vec![Rule::max_items(size(first)?)],
            _ => vec![Rule::max_length(size(first)?)],
        },
        "size" => match kind {
            ValueKind::Number => vec![Rule::between(number(first)?, number(first)?)],
            ValueKind::List => vec![Rule::min_items(size(first)?), Rule::max_items(size(first)?)],
            _ => vec![Rule::min_length(size(first)?), Rule::max_length(size(first)?)],
        },
        "between" => match kind {
            ValueKind::Number => vec![Rule::between(number(first)?, number(second)?)],
            ValueKind::List => vec![Rule::min_items(size(first)?), Rule::max_items(size(second)?)],
            _ => vec![Rule::min_length(size(first)?), Rule::max_length(size(second)?)],
        },
        "in" => vec![Rule::one_of(params.clone())],
        "not_in" => vec![Rule::not_one_of(params.clone())],
        "starts_with" => vec![Rule::starts_with(params.clone())],
        "ends_with" => vec![Rule::ends_with(params.clone())],
        "doesnt_start_with" => vec![Rule::doesnt_start_with(params.clone())],
        "doesnt_end_with" => vec![Rule::doesnt_end_with(params.clone())],
        "same" => vec![Rule::same(first)],
        "different" => vec![Rule::different(first)],
        "gt" => vec![Rule::gt(first)],
        "gte" => vec![Rule::gte(first)],
        "lt" => vec![Rule::lt(first)],
        "lte" => vec![Rule::lte(first)],
        "digits" => vec![Rule::digits(size(first)?)],
        "digits_between" => vec![Rule::digits_between(size(first)?, size(second)?)],
        "min_digits" => vec![Rule::min_digits(size(first)?)],
        "max_digits" => vec![Rule::max_digits(size(first)?)],
        "decimal" => match params.get(1) {
            Some(max) => vec![Rule::decimal_between(size(first)?, size(max)?)],
            None => vec![Rule::decimal(size(first)?)],
        },
        "multiple_of" => vec![Rule::multiple_of(number(first)?)],
        "date_format" => vec![Rule::date_format(params.clone()).map_err(internal)?],
        "after" => match first {
            "today" => vec![Rule::after_today()],
            other => vec![Rule::after(other)],
        },
        "after_or_equal" => match first {
            "today" => vec![Rule::today_or_after()],
            other => vec![Rule::after_or_equal(other)],
        },
        "before" => match first {
            "today" => vec![Rule::before_today()],
            other => vec![Rule::before(other)],
        },
        "before_or_equal" => match first {
            "today" => vec![Rule::today_or_before()],
            other => vec![Rule::before_or_equal(other)],
        },
        "date_equals" => vec![Rule::date_equals(first)],
        "regex" => vec![Rule::regex(strip_delimiters(first)).map_err(internal)?],
        "not_regex" => vec![Rule::not_regex(strip_delimiters(first)).map_err(internal)?],
        "required_if" => vec![Rule::required_if(first, second)],
        "required_unless" => vec![Rule::required_unless(first, second)],
        "required_with" => vec![Rule::required_with(params.clone())],
        "required_with_all" => vec![Rule::required_with_all(params.clone())],
        "required_without" => vec![Rule::required_without(params.clone())],
        "required_without_all" => vec![Rule::required_without_all(params.clone())],
        "required_if_accepted" => vec![Rule::required_if_accepted(first)],
        "required_if_declined" => vec![Rule::required_if_declined(first)],
        "prohibited_if" => vec![Rule::prohibited_if(first, second)],
        "prohibited_unless" => vec![Rule::prohibited_unless(first, second)],
        "prohibited_if_accepted" => vec![Rule::prohibited_if_accepted(first)],
        "prohibited_if_declined" => vec![Rule::prohibited_if_declined(first)],
        "prohibits" => vec![Rule::prohibits(params.clone())],
        "accepted_if" => vec![Rule::accepted_if(first, second)],
        "declined_if" => vec![Rule::declined_if(first, second)],
        "present_if" => vec![Rule::present_if(first, second)],
        "present_unless" => vec![Rule::present_unless(first, second)],
        "present_with" => vec![Rule::present_with(params.clone())],
        "present_with_all" => vec![Rule::present_with_all(params.clone())],
        "missing_if" => vec![Rule::missing_if(first, second)],
        "missing_unless" => vec![Rule::missing_unless(first, second)],
        "missing_with" => vec![Rule::missing_with(params.clone())],
        "missing_with_all" => vec![Rule::missing_with_all(params.clone())],
        "unique" | "exists" => {
            let table = first.to_owned();
            let column = params
                .get(1)
                .filter(|column| !column.is_empty() && *column != "NULL")
                .cloned()
                .unwrap_or(field_name);

            if spec.name == "exists" {
                vec![match kind {
                    ValueKind::Number => Rule::exists_in::<f64>(table, column).into(),
                    _ => Rule::exists_in::<String>(table, column).into(),
                }]
            } else {
                let rule = match kind {
                    ValueKind::Number => Rule::unique_in::<f64>(table, column),
                    _ => Rule::unique_in::<String>(table, column),
                };
                let rule = match params.get(2).filter(|id| !id.is_empty() && *id != "NULL") {
                    Some(id) => rule.ignore(id.clone()),
                    None => rule,
                };
                vec![rule.into()]
            }
        }
        other => {
            return Err(Error::internal(format!(
                "the validation rule [{other}] is not supported"
            )));
        }
    })
}
