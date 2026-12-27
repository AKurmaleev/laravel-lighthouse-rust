//! Ordered pages on PostgreSQL. One statement reads the pages and totals of every parent.

mod layout;

use std::fmt::Write as _;
use std::sync::Arc;

use ::laravel::Result;
use ::laravel::db::{self, Builder, col};
use serde_json::Value as Json;

use self::layout::{KeyType, Layout};
use super::super::{LaravelSource, Tables, builder, decode_column, text_key_value};
use crate::datasource::Row;
use crate::query::{Condition, HasPivot, Operator, Partition, PartitionBatch, PartitionPage, QuerySpec};

const PARENT: &str = "__lighthouse_parent";
const ORDER: &str = "__lighthouse_order_";
const BOUNDARY: &str = "__lighthouse_link_boundary";

// Two flags for the layout, then the parent index, position and total precede the matches.
const MATCH_START: usize = 5;

// A missing column inside LATERAL would resolve to an alias of the outer query.
fn plain_column(column: &str) -> bool {
    super::simple_column(column) && !column.starts_with("__lighthouse_")
}

// Bind and compare plain columns only. Casts of a JSON path or a date part can fail on the
// rows of one parent, and it depends on the plan whether PostgreSQL evaluates them at all.
fn supported(condition: &Condition) -> bool {
    let scalar = |v: &Json| !v.is_array() && !v.is_object();
    match condition {
        Condition::Compare {
            column,
            operator,
            part: None,
            value,
        } => {
            // LIKE rejects a trailing escape character only once it reaches a row.
            let pattern = matches!(operator, Operator::Like | Operator::NotLike);
            plain_column(column) && scalar(value) && !(pattern && value.as_str().is_some_and(|v| v.ends_with('\\')))
        }
        Condition::In { column, values, .. } => plain_column(column) && values.iter().all(scalar),
        Condition::Between { column, low, high, .. } => plain_column(column) && scalar(low) && scalar(high),
        Condition::Null { column, .. } | Condition::Text { column, .. } => plain_column(column),
        Condition::All(items) | Condition::Any(items) => items.iter().all(supported),
        Condition::Not(item) => supported(item),
        _ => false,
    }
}

// All keys travel as one array literal, so their number changes neither the statement nor its
// parameter count. A key that the column's type cannot represent keeps the original error.
fn key_array(kind: KeyType, table: &str, tables: &Tables, partition: &Partition) -> Option<String> {
    let text_keys = tables.get(table).map_or(&[][..], |info| info.text_keys.as_ref());
    let mut array = String::from("{");
    for (index, key) in partition.keys.iter().enumerate() {
        if index > 0 {
            array.push(',');
        }
        match kind {
            KeyType::Integer => write!(array, "{}", key.as_i64()?).ok()?,
            KeyType::Uuid => {
                let text = key.as_str()?;
                let hyphenated = text.len() == 36
                    && text.bytes().enumerate().all(|(i, byte)| match i {
                        8 | 13 | 18 | 23 => byte == b'-',
                        _ => byte.is_ascii_hexdigit(),
                    });
                if !hyphenated {
                    return None;
                }
                array.push_str(text);
            }
            KeyType::Text => {
                // An integer only compares with a text column that is known to be a key.
                let converted = text_key_value(&partition.column, key, text_keys);
                let text = converted.as_deref().or_else(|| key.as_str())?;
                if text.contains('\0') {
                    return None;
                }
                array.push('"');
                for c in text.chars() {
                    if matches!(c, '"' | '\\') {
                        array.push('\\');
                    }
                    array.push(c);
                }
                array.push('"');
            }
        }
    }
    array.push('}');
    Some(array)
}

// Every match with its parent key and sort columns under names that no table uses.
fn matches(query: &QuerySpec, pivot: Option<&HasPivot>, tables: &Tables, partition: &Partition) -> Builder {
    let model = builder(query, tables, false);
    let sorted = |mut rows: Builder, table: &str| {
        for (index, order) in query.orders.iter().enumerate() {
            rows = rows.add_select([col(format!("{table}{}", order.column)).alias(format!("{ORDER}{index}"))]);
        }
        rows
    };
    let Some(pivot) = pivot else {
        return sorted(model.select([col(&partition.column).alias(PARENT)]), "").add_select(["*"]);
    };
    // Filter each table in its own scope. Both can have a column of the same name.
    let links = builder(&pivot.query, tables, false);
    let rows = db::table(db::sub(links, "links"))
        .join(
            db::sub(model, "related"),
            col(format!("links.{}", pivot.related_pivot_key)).eq(col(format!("related.{}", pivot.related_key))),
        )
        .select([col(format!("links.{}", partition.column)).alias(PARENT)]);
    sorted(rows, "related.").add_select(("related.*", db::raw!("0").alias(BOUNDARY), "links.*"))
}

/// The slice to read of each parent's matches.
struct Slice {
    start: u64,
    limit: u64,
}

impl Slice {
    // Repeated links to one model tie in every sort order. Read a neighbour at both edges
    // so that a repeat is noticed even when it crosses a page boundary.
    fn new(partition: &Partition, via: bool) -> Self {
        let before = u64::from(via && partition.offset > 0 && partition.limit > 0);
        Self {
            start: partition.offset - before,
            limit: partition.limit + before + u64::from(via && partition.limit > 0),
        }
    }
}

// The builder cannot write LATERAL, so join its compiled matches here. Only checked identifiers,
// numbers and fixed keywords enter the text. The matches can appear twice, because numbered
// placeholders share one bound value.
fn page_sql(
    matches: &str,
    keys: usize,
    query: &QuerySpec,
    partition: &Partition,
    slice: &Slice,
    layout: &Layout,
) -> String {
    let order = |table: &str| {
        let columns: Vec<_> = (0..query.orders.len())
            .map(|i| {
                let direction = if query.orders[i].descending { "desc" } else { "asc" };
                format!("{table}\"{ORDER}{i}\" {direction}")
            })
            .collect();
        columns.join(", ")
    };
    let keys = format!("${keys}::{}[]", layout.key.sql());
    let Slice { start, limit } = slice;
    let parents = format!("unnest({keys}) with ordinality as __lighthouse_keys(__lighthouse_key, __lighthouse_n)");
    let requested = format!("from ({matches}) as __lighthouse_matches where \"{PARENT}\" = any({keys})");
    let pages = if layout.ranks(query, partition) {
        // The first row carries the total of a page past the end.
        let (total, first) = if partition.include_total {
            (
                format!("count(*) over (partition by \"{PARENT}\")"),
                "__lighthouse_position = 1 or ",
            )
        } else {
            ("0::bigint".to_owned(), "")
        };
        format!(
            "select __lighthouse_n, __lighthouse_page.* from {parents} left join (select row_number() over \
             (partition by \"{PARENT}\" order by {}) as __lighthouse_position, {total} as __lighthouse_total, \
             __lighthouse_matches.* {requested}) as __lighthouse_page on __lighthouse_page.\"{PARENT}\" = \
             __lighthouse_key and ({first}(__lighthouse_position > {start} and __lighthouse_position <= {}))",
            order(""),
            start + limit
        )
    } else {
        // Each parent stops at its LIMIT, as it would on its own.
        let (total, totals) = if partition.include_total {
            (
                "coalesce(__lighthouse_totals.__lighthouse_total, 0)",
                format!(
                    " left join (select \"{PARENT}\", count(*) as __lighthouse_total {requested} group by \"{PARENT}\") \
                     as __lighthouse_totals on __lighthouse_totals.\"{PARENT}\" = __lighthouse_key"
                ),
            )
        } else {
            ("0::bigint", String::new())
        };
        format!(
            "select __lighthouse_n, null::bigint as __lighthouse_position, {total} as __lighthouse_total, \
             __lighthouse_page.* from {parents}{totals} left join lateral (select * from ({matches}) as \
             __lighthouse_matches where \"{PARENT}\" = __lighthouse_key order by {} limit {limit} offset {start}) \
             as __lighthouse_page on true",
            order("")
        )
    };
    format!(
        "select __lighthouse_layout.*, __lighthouse_pages.* from (select {}) as __lighthouse_layout left join \
         ({pages}) as __lighthouse_pages on __lighthouse_valid order by __lighthouse_n, {}",
        layout.check(query, partition),
        order("__lighthouse_pages.")
    )
}

pub(super) async fn load(
    connection: &db::Connection,
    source: &LaravelSource,
    query: QuerySpec,
    pivot: Option<HasPivot>,
    partition: Partition,
) -> Result<Option<PartitionBatch>> {
    let config = connection.configuration();
    if config.read.is_some()
        || config.write.is_some()
        || connection.in_transaction()
        || partition.keys.len() < 2
        || query.orders.is_empty()
        || partition.offset.saturating_add(partition.limit) >= i64::MAX as u64 - 1
        || !plain_column(&partition.column)
        || !query.orders.iter().all(|order| plain_column(&order.column))
        || !query.conditions.iter().all(supported)
        || pivot.as_ref().is_some_and(|link| {
            !plain_column(&link.related_key)
                || !plain_column(&link.related_pivot_key)
                || !link.query.conditions.iter().all(supported)
        })
    {
        return Ok(None);
    }

    let Some(found) = layout::find(connection, &query, pivot.as_ref()).await? else {
        return Ok(None);
    };
    let Some(layout) = Layout::new(Arc::clone(&found), &query, pivot.as_ref(), &partition) else {
        return Ok(None);
    };
    let link = pivot.as_ref().map_or(&query, |link| &link.query);
    let tables = source.tables(&[&query, link]).await;
    let Some(keys) = key_array(layout.key, &link.table, &tables, &partition) else {
        return Ok(None);
    };

    let matches = matches(&query, pivot.as_ref(), &tables, &partition).to_sql()?;
    // The protocol counts parameters in two bytes.
    if matches.bindings().len() >= usize::from(u16::MAX) {
        return Ok(None);
    }
    let slice = Slice::new(&partition, pivot.is_some());
    let position = matches.bindings().len() + 1;
    let sql = page_sql(matches.text(), position, &query, &partition, &slice, &layout);
    let mut page = connection.query(db::AssertSqlSafe(sql));
    for value in matches.bindings() {
        page = page.bind(value.clone());
    }
    let rows = match page.bind(keys).select().await {
        Ok(rows) => rows,
        Err(error) => {
            // A changed table is a likely reason, so read its layout again next time.
            layout::forget(connection, &query, pivot.as_ref());
            return Err(error);
        }
    };
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let valid = first.try_get::<bool>(0)?;
    if !valid || !first.try_get::<bool>(1)? {
        layout::forget(connection, &query, pivot.as_ref());
    }
    if !valid {
        return Ok(None);
    }
    decode(&rows, &partition, &slice, query.orders.len(), pivot.is_some())
}

/// Whether separate queries could still succeed, or would report the error on the right parent.
pub(super) fn cannot_batch(error: &::laravel::Error) -> bool {
    match error.downcast_ref::<db::DatabaseError>() {
        Some(db::DatabaseError::Encode(_)) => true,
        Some(db::DatabaseError::Database(server)) => server.code.as_deref().is_some_and(|code| {
            // Bad values, unknown names and types, and errors raised by a policy can belong to
            // one parent. Limits on memory, disk, columns and time can depend on the batch.
            // Report lost connections, shutdowns, deadlocks and lock timeouts as they are.
            code != "53300" && matches!(code.get(..2), Some("21" | "22" | "42" | "53" | "54" | "P0")) || code == "57014"
        }),
        _ => false,
    }
}

fn decode(
    rows: &[db::Row],
    partition: &Partition,
    slice: &Slice,
    orders: usize,
    via: bool,
) -> Result<Option<PartitionBatch>> {
    let mut batch = PartitionBatch::default();
    let columns = rows.first().map(db::Row::column_names).unwrap_or_default();
    let model_start = MATCH_START + 1 + orders;
    let boundary = if via {
        let Some(boundary) = columns.iter().position(|name| *name == BOUNDARY) else {
            return Ok(None);
        };
        boundary
    } else {
        columns.len()
    };
    let decode = |row: &db::Row, range: std::ops::Range<usize>| -> Row {
        range.map(|i| (columns[i].to_owned(), decode_column(row, i))).collect()
    };
    let end = partition.offset + partition.limit;

    // Rows are contiguous by parent and follow the requested order.
    for rows in rows.chunk_by(|a, b| matches!((a.try_get::<i64>(2), b.try_get::<i64>(2)), (Ok(a), Ok(b)) if a == b)) {
        let index = usize::try_from(rows[0].try_get::<i64>(2)?)? - 1;
        let key = &partition.keys[index];
        let mut page = PartitionPage {
            key: key.clone(),
            rows: Vec::new(),
            total: rows[0].try_get::<Option<i64>>(4)?.unwrap_or(0).try_into()?,
        };
        let mut previous: Option<(Vec<Json>, bool)> = None;
        let mut repeated = false;
        for (n, row) in rows.iter().enumerate() {
            // A parent without a match, or without one on this page, has an empty row.
            if columns.len() <= MATCH_START || decode_column(row, MATCH_START).is_null() {
                continue;
            }
            let position = match row.try_get::<Option<i64>>(3)? {
                Some(position) => u64::try_from(position)?,
                None => slice.start + n as u64 + 1,
            };
            let visible = position > partition.offset && position <= end;
            if via {
                // The original queries decide the order of repeated links.
                let sort: Vec<Json> = (MATCH_START + 1..model_start).map(|i| decode_column(row, i)).collect();
                repeated |= previous
                    .as_ref()
                    .is_some_and(|(last, shown)| (visible || *shown) && *last == sort);
                previous = Some((sort, visible));
            }
            if visible {
                let mut model = decode(row, model_start..boundary);
                if via {
                    model.insert(
                        "pivot".to_owned(),
                        Json::Object(decode(row, boundary + 1..columns.len())),
                    );
                }
                page.rows.push(model);
            }
        }
        if repeated {
            batch.retry.push(page.key);
        } else {
            batch.pages.push(page);
        }
    }
    Ok(Some(batch))
}
