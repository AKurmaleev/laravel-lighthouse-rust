//! Running a field: guards, throttling, the argument pipeline, authorization and the resolver itself.

use std::sync::Arc;
use std::time::Duration;

use async_graphql::dataloader::DataLoader;
use base64::Engine as _;
use serde_json::{Map, Value as Json, json};

use super::args::{BuilderArgs, builder_args, collect_rules, finalize, inject, prepare, transform};
use super::loader::{AggregateBatch, AggregateKey, Batch, BatchLoader, KeyValue, RelationKey, load_related};
use super::plan::{FieldPlan, ModelRef, Relation, RelationKind, Resolver};
use super::value::Enums;
use crate::datasource::{Context, Mutation, MutationOutput, Row};
use crate::error::{Error, Result};
use crate::query::{Aggregate, Condition, QuerySpec};
use crate::registry::{GateCheck, Lighthouse, ResolveInfo};
use crate::schema::Pagination;
use crate::schema::{Directive, Document, PaginationKind};

/// State shared by every resolver of a schema.
pub(crate) struct Shared {
    pub(crate) document: Document,
    pub(crate) enums: Enums,
    pub(crate) lighthouse: Lighthouse,
}

/// The inputs of one field resolution.
pub(crate) struct Call<'a> {
    pub(crate) context: &'a Context,
    pub(crate) loader: Option<&'a DataLoader<BatchLoader>>,
    pub(crate) root: Option<&'a Row>,
    pub(crate) args: Row,
}

/// Resolve a field to JSON, which the caller converts into a GraphQL value of the field's type.
pub(crate) async fn run(shared: &Shared, plan: &FieldPlan, call: Call<'_>) -> Result<Json> {
    if let Resolver::Attribute(attribute) = &plan.resolver
        && plan.guards.is_none()
        && plan.cans.is_empty()
        && plan.throttle.is_none()
    {
        return Ok(call
            .root
            .and_then(|root| root.get(attribute))
            .cloned()
            .unwrap_or(Json::Null));
    }

    let context = call.context;

    if let Some(guards) = &plan.guards
        && context.user().is_none()
    {
        return Err(Error::Authentication { guards: guards.clone() });
    }

    if let Some(throttle) = &plan.throttle {
        check_throttle(plan, throttle, context).await?;
    }

    let document = &shared.document;
    let mut args = call.args;
    prepare(
        document,
        &shared.enums,
        &plan.field.args,
        &mut args,
        plan.trim,
        plan.empty_to_null,
    );

    if plan.has_rules {
        let mut rules = Vec::new();
        collect_rules(document, &plan.field.args, &args, "", &mut rules);
        if !rules.is_empty() {
            context.source().validate(rules, args.clone()).await?;
        }
    }

    if plan.has_hash {
        transform(document, &plan.field.args, &mut args, context.source().as_ref()).await?;
    }

    inject(&mut args, &plan.injects, context);

    let mut builder = BuilderArgs::default();
    builder_args(document, &plan.field.args, &args, &mut builder)?;
    let final_args = finalize(document, &plan.field.args, args);

    for can in plan.cans.iter().filter(|can| !can.bool("resolved").unwrap_or(false)) {
        let outcome = authorize(shared, plan, can, context, &final_args, call.root, &builder, None).await;
        if let Some(value) = can_outcome(can, outcome)? {
            return Ok(value);
        }
    }

    let result = resolve(shared, plan, context, call.loader, call.root, &final_args, &builder).await?;

    for can in plan.cans.iter().filter(|can| can.bool("resolved").unwrap_or(false)) {
        let outcome = authorize(
            shared,
            plan,
            can,
            context,
            &final_args,
            call.root,
            &builder,
            Some(&result),
        )
        .await;
        if let Some(value) = can_outcome(can, outcome)? {
            return Ok(value);
        }
    }

    Ok(result)
}

/// Apply a `@can*` directive's `action` to a failed check: pass the error on, report it as unauthorized, or
/// return the `returnValue` instead.
fn can_outcome(can: &Directive, outcome: Result<()>) -> Result<Option<Json>> {
    let Err(error) = outcome else {
        return Ok(None);
    };

    match can.string("action").unwrap_or("EXCEPTION_PASS") {
        "EXCEPTION_NOT_AUTHORIZED" => Err(Error::Authorization(None)),
        "RETURN_VALUE" => Ok(Some(
            can.args
                .get("returnValue")
                .cloned()
                .map_or(Json::Null, super::value::to_json),
        )),
        _ => Err(error),
    }
}

async fn check_throttle(plan: &FieldPlan, throttle: &Directive, context: &Context) -> Result<()> {
    if throttle.has("name") {
        return Err(Error::internal(
            "named rate limiters are not supported by @throttle in laravel-lighthouse 0.1",
        ));
    }

    let max = throttle
        .int("maxAttempts")
        .and_then(|max| u32::try_from(max).ok())
        .unwrap_or(60);
    let decay_minutes = throttle.float("decayMinutes").unwrap_or(1.0);
    let prefix = throttle.string("prefix").unwrap_or_default();
    let key = format!("lighthouse:throttle:{prefix}{}", context.ip().unwrap_or_default());
    let decay = Duration::from_secs_f64((decay_minutes * 60.0).max(0.001));

    if context.source().throttle(key, max.max(1), decay).await? {
        Ok(())
    } else {
        Err(Error::RateLimit(plan.reference()))
    }
}

/// Apply the builder arguments, field-level conditions, scopes, a custom builder and searches to a model query.
async fn model_query(
    shared: &Shared,
    plan: &FieldPlan,
    model: &ModelRef,
    builder: &BuilderArgs,
    final_args: &Row,
    with_field_constraints: bool,
) -> Result<QuerySpec> {
    let lighthouse = &shared.lighthouse;
    let mut spec = QuerySpec::table(model.table.clone());

    if with_field_constraints {
        spec.conditions.extend(plan.field_conditions.iter().cloned());
    }
    spec.conditions.extend(builder.conditions.iter().cloned());

    if !builder.keys.is_empty() {
        spec.filter(Condition::is_in(model.key.clone(), builder.keys.clone()));
    }

    spec.orders.extend(builder.orders.iter().cloned());
    if with_field_constraints {
        spec.orders.extend(plan.field_orders.iter().cloned());
    }
    spec.limit = builder.limit;

    let scopes = plan
        .scopes
        .iter()
        .map(|name| (name.clone(), Json::Null))
        .chain(builder.scopes.iter().cloned());

    for (name, value) in scopes {
        let scope = lighthouse
            .scopes
            .get(&(model.name.clone(), name.clone()))
            .ok_or_else(|| Error::internal(format!("no scope [{name}] is registered for [{}]", model.name)))?;
        scope(&mut spec, &value);
    }

    if let Some(name) = &plan.builder
        && let Some(custom) = lighthouse.builders.get(name)
    {
        custom(&mut spec, final_args);
    }

    for terms in &builder.searches {
        let search = lighthouse
            .searches
            .get(&model.name)
            .ok_or_else(|| Error::internal(format!("no search is registered for [{}]", model.name)))?;
        let keys = search(terms.clone()).await?;
        spec.filter(Condition::is_in(model.key.clone(), keys));
    }

    Ok(spec)
}

fn rows_json(rows: Vec<Row>) -> Json {
    Json::Array(rows.into_iter().map(Json::Object).collect())
}

fn single(rows: Vec<Row>) -> Json {
    rows.into_iter().next().map_or(Json::Null, Json::Object)
}

#[allow(clippy::too_many_arguments)]
async fn resolve(
    shared: &Shared,
    plan: &FieldPlan,
    context: &Context,
    loader: Option<&DataLoader<BatchLoader>>,
    root: Option<&Row>,
    final_args: &Row,
    builder: &BuilderArgs,
) -> Result<Json> {
    let source = context.source();
    let model = &plan.model;

    match &plan.resolver {
        Resolver::Attribute(attribute) => Ok(root.and_then(|root| root.get(attribute)).cloned().unwrap_or(Json::Null)),
        Resolver::Method(name) => {
            let lighthouse = &shared.lighthouse;
            let method = lighthouse
                .methods
                .get(&(plan.parent.clone(), name.clone()))
                .or_else(|| {
                    let parent_model = super::plan::model_for_type(&shared.document, lighthouse, &plan.parent);
                    lighthouse.methods.get(&(parent_model.name, name.clone()))
                })
                .ok_or_else(|| Error::internal(format!("no method [{name}] is registered")))?;
            let empty = Map::new();
            method(root.unwrap_or(&empty), final_args)
        }
        Resolver::Custom(resolver) => {
            resolver(ResolveInfo {
                root: root.cloned(),
                args: final_args.clone(),
                context: context.clone(),
                parent_type: plan.parent.clone(),
                field_name: plan.field.name.clone(),
            })
            .await
        }
        Resolver::Auth => Ok(context
            .user()
            .map_or(Json::Null, |user| Json::Object(user.attributes().clone()))),
        Resolver::All => {
            let spec = model_query(shared, plan, model, builder, final_args, true).await?;
            Ok(rows_json(source.select(spec).await?))
        }
        Resolver::First => {
            let mut spec = model_query(shared, plan, model, builder, final_args, true).await?;
            spec.limit(1);
            Ok(single(source.select(spec).await?))
        }
        Resolver::Find => {
            let mut spec = model_query(shared, plan, model, builder, final_args, true).await?;
            spec.limit(2);
            let rows = source.select(spec).await?;
            if rows.len() > 1 {
                return Err(Error::client("The query returned more than one result."));
            }
            Ok(single(rows))
        }
        Resolver::Paginate(pagination) => {
            let spec = model_query(shared, plan, model, builder, final_args, true).await?;
            paginate(context, spec, pagination, final_args).await
        }
        Resolver::Count {
            relation,
            column,
            distinct,
        } => {
            let function = if *distinct {
                Aggregate::CountDistinct
            } else {
                Aggregate::Count
            };
            aggregate(
                shared,
                plan,
                context,
                loader,
                root,
                final_args,
                builder,
                relation.as_ref(),
                function,
                column,
            )
            .await
        }
        Resolver::Aggregate {
            relation,
            column,
            function,
        } => {
            aggregate(
                shared,
                plan,
                context,
                loader,
                root,
                final_args,
                builder,
                relation.as_ref(),
                *function,
                column,
            )
            .await
        }
        Resolver::Relation(relation, pagination) => {
            relation_field(
                shared,
                plan,
                context,
                loader,
                root,
                final_args,
                builder,
                relation,
                pagination.as_ref(),
            )
            .await
        }
        Resolver::Create => {
            let output = mutate_one(
                context,
                Mutation::Create {
                    table: model.table.clone(),
                    key: model.key.clone(),
                    values: final_args.clone(),
                },
            )
            .await?;
            Ok(output.map_or(Json::Null, Json::Object))
        }
        Resolver::CreateMany | Resolver::UpdateMany | Resolver::UpsertMany(_) => {
            let items = list_argument(final_args, &plan.reference())?;
            let mut mutations = Vec::with_capacity(items.len());

            for item in items {
                mutations.push(match &plan.resolver {
                    Resolver::CreateMany => Mutation::Create {
                        table: model.table.clone(),
                        key: model.key.clone(),
                        values: item,
                    },
                    Resolver::UpdateMany => update_mutation(model, item)?,
                    Resolver::UpsertMany(identifying) => Mutation::Upsert {
                        table: model.table.clone(),
                        key: model.key.clone(),
                        identifying: identifying.clone(),
                        values: item,
                    },
                    _ => unreachable_mutation()?,
                });
            }

            let ids: Vec<Json> = mutations
                .iter()
                .map(|mutation| match mutation {
                    Mutation::Update { id, .. } => id.clone(),
                    _ => Json::Null,
                })
                .collect();

            let outputs = source.mutate(mutations).await?;
            let mut rows = Vec::with_capacity(outputs.len());
            for (output, id) in outputs.into_iter().zip(ids) {
                match output {
                    MutationOutput::One(Some(row)) => rows.push(Json::Object(row)),
                    _ => return Err(not_found(model, &id)),
                }
            }
            Ok(Json::Array(rows))
        }
        Resolver::Update => {
            let mutation = update_mutation(model, final_args.clone())?;
            let id = match &mutation {
                Mutation::Update { id, .. } => id.clone(),
                _ => Json::Null,
            };
            match mutate_one(context, mutation).await? {
                Some(row) => Ok(Json::Object(row)),
                None => Err(not_found(model, &id)),
            }
        }
        Resolver::Upsert(identifying) => {
            let output = mutate_one(
                context,
                Mutation::Upsert {
                    table: model.table.clone(),
                    key: model.key.clone(),
                    identifying: identifying.clone(),
                    values: final_args.clone(),
                },
            )
            .await?;
            Ok(output.map_or(Json::Null, Json::Object))
        }
        Resolver::Delete => {
            let spec = if builder.is_empty() {
                let ids: Vec<Json> = match final_args.values().next() {
                    Some(Json::Array(ids)) => ids.clone(),
                    Some(Json::Null) | None => Vec::new(),
                    Some(id) => vec![id.clone()],
                };
                let mut spec = QuerySpec::table(model.table.clone());
                spec.filter(Condition::is_in(model.key.clone(), ids));
                for scope in &plan.scopes {
                    if let Some(apply) = shared.lighthouse.scopes.get(&(model.name.clone(), scope.clone())) {
                        apply(&mut spec, &Json::Null);
                    }
                }
                spec
            } else {
                model_query(shared, plan, model, builder, final_args, true).await?
            };

            let outputs = source.mutate(vec![Mutation::Delete { query: spec }]).await?;
            let rows = match outputs.into_iter().next() {
                Some(MutationOutput::Many(rows)) => rows,
                _ => Vec::new(),
            };

            Ok(if plan.field.ty.is_list() {
                rows_json(rows)
            } else {
                single(rows)
            })
        }
    }
}

fn unreachable_mutation() -> Result<Mutation> {
    Err(Error::internal("unexpected mutation kind"))
}

fn not_found(model: &ModelRef, id: &Json) -> Error {
    let id = match id {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    };

    Error::client(format!("No query results for model [{}] {id}", model.name))
}

fn update_mutation(model: &ModelRef, mut values: Row) -> Result<Mutation> {
    let id = values.remove(&model.key).filter(|id| !id.is_null()).ok_or_else(|| {
        Error::client(format!(
            "The argument [{}] is required to update a {}.",
            model.key, model.name
        ))
    })?;

    Ok(Mutation::Update {
        table: model.table.clone(),
        key: model.key.clone(),
        id,
        values,
    })
}

fn list_argument(final_args: &Row, reference: &str) -> Result<Vec<Row>> {
    let mut lists = final_args.values().filter_map(Json::as_array);
    let (Some(list), None) = (lists.next(), lists.next()) else {
        return Err(Error::internal(format!(
            "{reference} must have exactly one list argument"
        )));
    };

    Ok(list.iter().filter_map(|item| item.as_object().cloned()).collect())
}

async fn mutate_one(context: &Context, mutation: Mutation) -> Result<Option<Row>> {
    match context.source().mutate(vec![mutation]).await?.into_iter().next() {
        Some(MutationOutput::One(row)) => Ok(row),
        Some(MutationOutput::Many(rows)) => Ok(rows.into_iter().next()),
        None => Ok(None),
    }
}

fn parent_value(root: Option<&Row>, relation: &Relation) -> Option<KeyValue> {
    root.and_then(|root| root.get(&relation.parent_key))
        .and_then(KeyValue::from_json)
}

#[allow(clippy::too_many_arguments)]
async fn relation_field(
    shared: &Shared,
    plan: &FieldPlan,
    context: &Context,
    loader: Option<&DataLoader<BatchLoader>>,
    root: Option<&Row>,
    final_args: &Row,
    builder: &BuilderArgs,
    relation: &Relation,
    pagination: Option<&Pagination>,
) -> Result<Json> {
    let many = matches!(relation.kind, RelationKind::HasMany | RelationKind::BelongsToMany);
    let mut spec = model_query(shared, plan, &relation.related, builder, final_args, true).await?;
    let limit = spec.limit.take();

    let Some(value) = parent_value(root, relation) else {
        return match pagination {
            Some(pagination) => paginate_rows(context, Vec::new(), 0, pagination, final_args),
            None if many => Ok(Json::Array(Vec::new())),
            None => Ok(Json::Null),
        };
    };

    if let Some(pagination) = pagination {
        match &relation.pivot {
            None => {
                spec.filter(Condition::eq(relation.foreign.clone(), value.to_json()));
            }
            Some(pivot) => {
                let mut pivot_query = QuerySpec::table(pivot.table.clone());
                pivot_query.filter(Condition::eq(pivot.foreign_pivot_key.clone(), value.to_json()));
                let related: Vec<Json> = context
                    .source()
                    .select(pivot_query)
                    .await?
                    .into_iter()
                    .filter_map(|row| row.get(&pivot.related_pivot_key).cloned())
                    .collect();
                spec.filter(Condition::is_in(relation.foreign.clone(), related));
            }
        }

        return paginate(context, spec, pagination, final_args).await;
    }

    let rows = match loader.filter(|_| shared.lighthouse.settings.batchload_relations) {
        Some(loader) => {
            let batch = Arc::new(Batch {
                id: format!("{}|{spec:?}|{limit:?}", plan.reference()),
                relation: relation.clone(),
                query: spec,
                limit,
            });
            loader.load_one(RelationKey { batch, value }).await?.unwrap_or_default()
        }
        None => {
            let mut rows = load_related(context.source().as_ref(), relation, &spec, std::slice::from_ref(&value))
                .await?
                .remove(&value)
                .unwrap_or_default();
            if let Some(limit) = limit {
                rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            }
            rows
        }
    };

    Ok(if many { rows_json(rows) } else { single(rows) })
}

#[allow(clippy::too_many_arguments)]
async fn aggregate(
    shared: &Shared,
    plan: &FieldPlan,
    context: &Context,
    loader: Option<&DataLoader<BatchLoader>>,
    root: Option<&Row>,
    final_args: &Row,
    builder: &BuilderArgs,
    relation: Option<&Relation>,
    function: Aggregate,
    column: &str,
) -> Result<Json> {
    let model = relation.map_or(&plan.model, |relation| &relation.related);
    let mut spec = model_query(shared, plan, model, builder, final_args, true).await?;
    spec.orders.clear();
    spec.limit = None;

    let Some(relation) = relation else {
        let results = context
            .source()
            .aggregate(spec, function, column.to_owned(), None)
            .await?;
        return Ok(normalize_aggregate(
            function,
            results.into_iter().next().map(|(_, value)| value),
        ));
    };

    let Some(value) = parent_value(root, relation) else {
        return Ok(normalize_aggregate(function, None));
    };

    let batch = Arc::new(AggregateBatch {
        id: format!("{}|{spec:?}|{function:?}|{column}", plan.reference()),
        relation: relation.clone(),
        query: spec,
        function,
        column: column.to_owned(),
    });
    let key = AggregateKey { batch, value };

    let result = match loader {
        Some(loader) => loader.load_one(key).await?,
        None => super::loader_for(context).load_one(key).await?,
    };

    Ok(normalize_aggregate(function, result))
}

fn normalize_aggregate(function: Aggregate, value: Option<Json>) -> Json {
    match (function, value) {
        (Aggregate::Count | Aggregate::CountDistinct, None | Some(Json::Null)) => Json::from(0),
        (_, None) => Json::Null,
        (_, Some(value)) => value,
    }
}

fn arg_i64(args: &Row, name: &str) -> Option<i64> {
    args.get(name).and_then(Json::as_i64)
}

fn decode_cursor(cursor: &str) -> i64 {
    base64::engine::general_purpose::STANDARD
        .decode(cursor)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn encode_cursor(offset: u64) -> String {
    base64::engine::general_purpose::STANDARD.encode(offset.to_string())
}

/// The page size and page number, checked against the limits like Lighthouse does.
fn page_args(pagination: &Pagination, args: &Row) -> Result<(u64, u64)> {
    let first = arg_i64(args, "first").unwrap_or(0);

    if first < 0 {
        return Err(Error::client(format!(
            "Requested pagination amount must be non-negative, got {first}."
        )));
    }

    let first = first.unsigned_abs();

    if let Some(max) = pagination.max_count
        && first > max
    {
        return Err(Error::client(format!(
            "Maximum number of {max} requested items exceeded, got {first}. Fetch smaller chunks."
        )));
    }

    let page = match pagination.kind {
        PaginationKind::Connection => {
            let after = args
                .get("after")
                .and_then(Json::as_str)
                .map_or(0, decode_cursor)
                .max(0)
                .unsigned_abs();
            if first > 0 && after > 0 {
                (first + after) / first
            } else {
                1
            }
        }
        _ => arg_i64(args, "page")
            .filter(|page| *page > 0)
            .map_or(1, i64::unsigned_abs),
    };

    Ok((first, page))
}

async fn paginate(context: &Context, spec: QuerySpec, pagination: &Pagination, args: &Row) -> Result<Json> {
    let (first, page) = page_args(pagination, args)?;
    let source = context.source();
    let offset = (page - 1).saturating_mul(first);

    let total = if pagination.kind == PaginationKind::Simple {
        0
    } else {
        let mut count_spec = spec.clone();
        count_spec.orders.clear();
        count_spec.limit = None;
        let results = source
            .aggregate(count_spec, Aggregate::Count, "*".to_owned(), None)
            .await?;
        results
            .into_iter()
            .next()
            .and_then(|(_, value)| {
                value
                    .as_u64()
                    .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
            })
            .unwrap_or(0)
    };

    let rows = if first == 0 {
        Vec::new()
    } else {
        let mut page_spec = spec;
        page_spec.limit = Some(if pagination.kind == PaginationKind::Simple {
            first + 1
        } else {
            first
        });
        page_spec.offset = (offset > 0).then_some(offset);
        source.select(page_spec).await?
    };

    paginate_rows(context, rows, total, pagination, args)
}

fn paginate_rows(
    _context: &Context,
    mut rows: Vec<Row>,
    total: u64,
    pagination: &Pagination,
    args: &Row,
) -> Result<Json> {
    let (first, page) = page_args(pagination, args)?;
    let offset = (page - 1).saturating_mul(first);

    let simple_more = pagination.kind == PaginationKind::Simple && u64::try_from(rows.len()).unwrap_or(0) > first;
    if simple_more {
        rows.truncate(usize::try_from(first).unwrap_or(usize::MAX));
    }

    let count = u64::try_from(rows.len()).unwrap_or(0);
    let first_item = (count > 0).then_some(offset + 1);
    let last_item = first_item.map(|first_item| first_item + count - 1);
    let last_page = if first == 0 { 1 } else { total.div_ceil(first).max(1) };
    let has_more = match pagination.kind {
        PaginationKind::Simple => simple_more,
        _ => first > 0 && page < last_page,
    };

    Ok(match pagination.kind {
        PaginationKind::Paginator => json!({
            "paginatorInfo": {
                "count": count,
                "currentPage": page,
                "firstItem": first_item,
                "hasMorePages": has_more,
                "lastItem": last_item,
                "lastPage": last_page,
                "perPage": first,
                "total": total,
            },
            "data": rows_json(rows),
        }),
        PaginationKind::Simple => json!({
            "paginatorInfo": {
                "count": count,
                "currentPage": page,
                "firstItem": first_item,
                "lastItem": last_item,
                "perPage": first,
                "hasMorePages": has_more,
            },
            "data": rows_json(rows),
        }),
        PaginationKind::Connection => {
            let edges: Vec<Json> = rows
                .into_iter()
                .enumerate()
                .map(|(index, row)| {
                    json!({
                        "node": Json::Object(row),
                        "cursor": encode_cursor(offset + 1 + u64::try_from(index).unwrap_or(0)),
                    })
                })
                .collect();

            json!({
                "pageInfo": {
                    "hasNextPage": has_more,
                    "hasPreviousPage": page > 1,
                    "startCursor": first_item.map(encode_cursor),
                    "endCursor": last_item.map(encode_cursor),
                    "total": total,
                    "count": count,
                    "currentPage": page,
                    "lastPage": last_page,
                },
                "edges": edges,
            })
        }
    })
}

fn path_value<'a>(args: &'a Row, path: &str) -> Option<&'a Json> {
    let mut segments = path.split('.');
    let mut current = args.get(segments.next()?)?;

    for segment in segments {
        current = current.get(segment)?;
    }

    Some(current)
}

#[allow(clippy::too_many_arguments)]
async fn authorize(
    shared: &Shared,
    plan: &FieldPlan,
    can: &Directive,
    context: &Context,
    final_args: &Row,
    root: Option<&Row>,
    builder: &BuilderArgs,
    resolved: Option<&Json>,
) -> Result<()> {
    let abilities = can.strings("ability").unwrap_or_default();
    let model = match can.string("model") {
        Some(class) => super::plan::model_by_class(&shared.lighthouse, class),
        None if can.bool("root").unwrap_or(false) => {
            super::plan::model_for_type(&shared.document, &shared.lighthouse, &plan.parent)
        }
        None => plan.model.clone(),
    };

    let mut gate_args = Vec::new();
    if can.bool("injectArgs").unwrap_or(false) {
        gate_args.push(Json::Object(final_args.clone()));
    }
    match can.args.get("args").cloned().map(super::value::to_json) {
        Some(Json::Array(values)) => gate_args.extend(values),
        Some(Json::Null) | None => {}
        Some(value) => gate_args.push(value),
    }

    let subjects: Vec<Option<Row>> = if let Some(resolved) = resolved {
        match resolved {
            Json::Object(row) => vec![Some(row.clone())],
            Json::Array(items) => items
                .iter()
                .filter_map(|item| item.as_object().cloned().map(Some))
                .collect(),
            _ => Vec::new(),
        }
    } else if can.bool("root").unwrap_or(false) {
        vec![root.cloned()]
    } else if let Some(find) = can.string("find") {
        let ids: Vec<Json> = match path_value(final_args, find) {
            Some(Json::Array(ids)) => ids.clone(),
            Some(Json::Null) | None => Vec::new(),
            Some(id) => vec![id.clone()],
        };
        let mut spec = QuerySpec::table(model.table.clone());
        spec.filter(Condition::is_in(model.key.clone(), ids.clone()));
        for scope in can.strings("scopes").unwrap_or_default() {
            if let Some(apply) = shared.lighthouse.scopes.get(&(model.name.clone(), scope)) {
                apply(&mut spec, &Json::Null);
            }
        }
        let rows = context.source().select(spec).await?;

        if can.bool("findOrFail").unwrap_or(true) && rows.len() < ids.len() {
            let missing = ids
                .iter()
                .find(|id| {
                    let wanted = KeyValue::from_json(id);
                    !rows
                        .iter()
                        .any(|row| row.get(&model.key).and_then(KeyValue::from_json) == wanted)
                })
                .cloned()
                .unwrap_or(Json::Null);
            return Err(not_found(&model, &missing));
        }

        rows.into_iter().map(Some).collect()
    } else if can.bool("query").unwrap_or(false) {
        let spec = model_query(shared, plan, &model, builder, final_args, true).await?;
        context.source().select(spec).await?.into_iter().map(Some).collect()
    } else {
        vec![None]
    };

    for ability in &abilities {
        let gate = shared
            .lighthouse
            .gate_for(Some(&model.name), ability)
            .ok_or_else(|| Error::internal(format!("no gate for [{ability}]")))?
            .clone();

        for subject in &subjects {
            let allowed = gate(GateCheck {
                ability: ability.clone(),
                model: Some(model.name.clone()),
                subject: subject.clone(),
                args: gate_args.clone(),
                user: context.user().cloned(),
            })
            .await?;

            if !allowed {
                return Err(Error::Authorization(None));
            }
        }
    }

    Ok(())
}
