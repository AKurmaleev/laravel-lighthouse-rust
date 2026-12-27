//! What a batch relies on: exact key types and a primary key that makes the order unique.
//!
//! The catalog is read once per pool and pair of tables. Every page statement checks in its own
//! snapshot and session that the facts it uses still hold, so a migration, another `search_path`
//! or a temporary table that hides the original never changes a result.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ::laravel::Result;
use ::laravel::db;

use super::super::simple_column;
use super::cannot_batch;
use crate::query::{Condition, HasPivot, Operator, Partition, QuerySpec};

// Older servers are past their end of life and not tested.
const MIN_VERSION: i32 = 140_000;
// How long an unsupported table keeps its separate queries before another look.
const RETRY_AFTER: Duration = Duration::from_secs(60);
const MAX_ENTRIES: usize = 1024;

/// Key types whose SQL equality matches the exact comparison of the per-parent loader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyType {
    Integer,
    Uuid,
    Text,
}

impl KeyType {
    // A nondeterministic collation makes different texts equal, and char(n) ignores trailing
    // spaces. Domains and enums have their own type and stay on the original path.
    fn new(column: &Column) -> Option<Self> {
        match column.type_oid {
            20 | 21 | 23 => Some(Self::Integer),
            2950 => Some(Self::Uuid),
            25 | 1043 if column.deterministic => Some(Self::Text),
            _ => None,
        }
    }

    pub(super) fn sql(self) -> &'static str {
        match self {
            Self::Integer => "bigint",
            Self::Uuid => "uuid",
            Self::Text => "text",
        }
    }
}

#[derive(Debug)]
struct Column {
    number: i64,
    type_oid: i64,
    collation: i64,
    deterministic: bool,
}

#[derive(Debug)]
struct Table {
    /// The quoted name, as it resolves in the session's search path.
    name: String,
    oid: i64,
    columns: HashMap<String, Column>,
    primary_index: i64,
    primary: Vec<String>,
    /// The leading columns of each index. An expression has no name.
    indexes: Vec<Vec<Option<String>>>,
    /// Changes when an index is added or removed.
    index_sum: i64,
}

#[derive(Debug)]
pub(super) struct Found {
    model: Table,
    link: Option<Table>,
}

type Key = (usize, String, Option<String>);
type Entry = (Instant, Option<Arc<Found>>);

static KNOWN: LazyLock<Mutex<HashMap<Key, Entry>>> = LazyLock::new(Mutex::default);

// The configuration lives as long as the pool. If its address is ever reused for another pool,
// the check in the page statement rejects the entry.
fn cache_key(connection: &db::Connection, query: &QuerySpec, pivot: Option<&HasPivot>) -> Key {
    (
        std::ptr::from_ref(connection.configuration()).addr(),
        query.table.clone(),
        pivot.map(|link| link.query.table.clone()),
    )
}

pub(super) fn forget(connection: &db::Connection, query: &QuerySpec, pivot: Option<&HasPivot>) {
    KNOWN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&cache_key(connection, query, pivot));
}

pub(super) async fn find(
    connection: &db::Connection,
    query: &QuerySpec,
    pivot: Option<&HasPivot>,
) -> Result<Option<Arc<Found>>> {
    let Some(model) = quoted(&query.table) else {
        return Ok(None);
    };
    let link = match pivot {
        Some(pivot) => match quoted(&pivot.query.table) {
            Some(link) => Some(link),
            None => return Ok(None),
        },
        None => None,
    };
    let key = cache_key(connection, query, pivot);
    if let Some((read, found)) = KNOWN.lock().unwrap_or_else(PoisonError::into_inner).get(&key)
        && (found.is_some() || read.elapsed() < RETRY_AFTER)
    {
        return Ok(found.clone());
    }

    let found = match inspect(connection, model, link).await {
        Ok(found) => found.map(Arc::new),
        // An older server, or a server that only speaks the protocol, may lack a catalog column.
        Err(error) if cannot_batch(&error) => None,
        Err(error) => return Err(error),
    };
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if known.len() >= MAX_ENTRIES {
        known.clear();
    }
    known.insert(key, (Instant::now(), found.clone()));
    Ok(found)
}

// The framework reads `a.b` as a table in a schema and quotes both parts.
fn quoted(table: &str) -> Option<String> {
    let parts: Vec<_> = table.split('.').collect();
    (parts.len() <= 2 && parts.iter().all(|part| simple_column(part))).then(|| format!("\"{}\"", parts.join("\".\"")))
}

async fn inspect(connection: &db::Connection, model: String, link: Option<String>) -> Result<Option<Found>> {
    let rows = connection
        .query(
            "select r.n, version(), current_setting('server_version_num')::int, \
             c.relkind = 'p' or (c.relkind = 'r' and not c.relhassubclass), c.oid::bigint, \
             (select coalesce(json_agg(json_build_array(a.attname, a.attnum, a.atttypid::bigint, a.attcollation::bigint, \
                coalesce(l.collisdeterministic, true))), '[]')::text \
                from pg_catalog.pg_attribute a left join pg_catalog.pg_collation l on l.oid = a.attcollation \
                where a.attrelid = c.oid and a.attnum > 0 and not a.attisdropped), \
             (select coalesce(json_agg(json_build_array(i.indexrelid::bigint, \
                i.indisprimary and i.indimmediate, i.indpred is null and m.amname in ('btree', 'hash'), \
                (select json_agg(a.attname order by k.n) from unnest(i.indkey::int2[]) with ordinality k(number, n) \
                    left join pg_catalog.pg_attribute a on a.attrelid = c.oid and a.attnum = k.number \
                    where k.n <= i.indnkeyatts))), '[]')::text \
                from pg_catalog.pg_index i join pg_catalog.pg_class x on x.oid = i.indexrelid \
                left join pg_catalog.pg_am m on m.oid = x.relam where i.indrelid = c.oid and i.indisvalid) \
             from (values (0, to_regclass($1)), (1, to_regclass($2))) r(n, oid) \
             join pg_catalog.pg_class c on c.oid = r.oid order by r.n",
        )
        .bind(model.clone())
        .bind(link.clone())
        .select()
        .await?;

    let mut tables = Vec::new();
    for row in &rows {
        let supported = row.try_get::<String>(1)?.starts_with("PostgreSQL ")
            && row.try_get::<i32>(2)? >= MIN_VERSION
            // Children of an inherited table are outside its primary key. Views have none.
            && row.try_get::<bool>(3)?;
        if !supported {
            return Ok(None);
        }
        let columns: Vec<(String, i64, i64, i64, bool)> = serde_json::from_str(&row.try_get::<String>(5)?)?;
        if columns.iter().any(|(name, ..)| name.starts_with("__lighthouse_")) {
            return Ok(None);
        }
        let mut table = Table {
            name: if row.try_get::<i32>(0)? == 0 {
                model.clone()
            } else {
                link.clone().unwrap_or_default()
            },
            oid: row.try_get(4)?,
            columns: columns
                .into_iter()
                .map(|(name, number, type_oid, collation, deterministic)| {
                    let column = Column {
                        number,
                        type_oid,
                        collation,
                        deterministic,
                    };
                    (name, column)
                })
                .collect(),
            primary_index: 0,
            primary: Vec::new(),
            indexes: Vec::new(),
            index_sum: 0,
        };
        let indexes: Vec<(i64, bool, bool, Vec<Option<String>>)> = serde_json::from_str(&row.try_get::<String>(6)?)?;
        for (oid, primary, complete, columns) in indexes {
            table.index_sum += oid;
            if primary {
                table.primary_index = oid;
                table.primary = columns.iter().flatten().cloned().collect();
            }
            if complete {
                table.indexes.push(columns);
            }
        }
        tables.push(table);
    }
    if tables.len() != 1 + usize::from(link.is_some()) {
        return Ok(None);
    }
    let link = link.and_then(|_| tables.pop());
    Ok(tables.pop().map(|model| Found { model, link }))
}

/// The facts that one relation uses.
pub(super) struct Layout {
    found: Arc<Found>,
    pub(super) key: KeyType,
    related: Option<Related>,
}

struct Related {
    target: String,
    key: String,
    filters: Vec<Condition>,
}

impl Layout {
    pub(super) fn new(
        found: Arc<Found>,
        query: &QuerySpec,
        pivot: Option<&HasPivot>,
        partition: &Partition,
    ) -> Option<Self> {
        // The order is only the same in every plan if it includes the whole primary key.
        let primary = &found.model.primary;
        if primary.is_empty()
            || !primary
                .iter()
                .all(|column| query.orders.iter().any(|order| order.column == *column))
        {
            return None;
        }
        let links = found.link.as_ref().unwrap_or(&found.model);
        let key = KeyType::new(links.columns.get(&partition.column)?)?;
        let related = match pivot {
            Some(pivot) => {
                let target = KeyType::new(links.columns.get(&pivot.related_pivot_key)?)?;
                let model = KeyType::new(found.model.columns.get(&pivot.related_key)?)?;
                if target != model {
                    return None;
                }
                Some(Related {
                    target: pivot.related_pivot_key.clone(),
                    key: pivot.related_key.clone(),
                    filters: pivot.query.conditions.clone(),
                })
            }
            None => None,
        };
        Some(Self { found, key, related })
    }

    /// Whether to rank the matches of all parents in one pass instead of reading each parent's
    /// page on its own. This only chooses the faster plan.
    pub(super) fn ranks(&self, query: &QuerySpec, partition: &Partition) -> bool {
        let model = &self.found.model;
        let seeks = match (&self.related, &self.found.link) {
            (Some(related), Some(link)) => {
                // Each link has at most one model, so a page cannot stop before it has read all
                // links of its parent. A through key can match thousands of models per link.
                if model.primary.as_slice() == [related.key.as_str()] {
                    return true;
                }
                seekable(link, &partition.column, &related.filters) && seekable(model, &related.key, &query.conditions)
            }
            _ => seekable(model, &partition.column, &query.conditions),
        };
        // Without an index every page and count would scan the table again. A page without a
        // count can still stop early, as it does in the original query.
        !seeks && partition.include_total
    }

    /// Two columns for the page statement. If the first is false, the batch must not be used.
    /// The second only says that the indexes are still the ones that chose the plan.
    pub(super) fn check(&self, query: &QuerySpec, partition: &Partition) -> String {
        let Found { model, link } = &*self.found;
        let mut model_columns: Vec<&str> = query
            .orders
            .iter()
            .map(|order| order.column.as_str())
            .filter(|column| model.primary.iter().any(|key| key == column))
            .collect();
        let mut checks = vec![format!(
            "exists(select 1 from pg_catalog.pg_index where indexrelid = {} and indisprimary and indisvalid)",
            model.primary_index
        )];
        let mut index_sum = model.index_sum;
        if let (Some(related), Some(link)) = (&self.related, link) {
            model_columns.push(&related.key);
            checks.push(link.check(vec![&partition.column, &related.target]));
            index_sum += link.index_sum;
        } else {
            model_columns.push(&partition.column);
        }
        checks.push(model.check(model_columns));
        let sums: Vec<_> = std::iter::once(model)
            .chain(link)
            .map(|table| {
                format!(
                    "(select coalesce(sum(indexrelid::bigint), 0) from pg_catalog.pg_index \
                     where indrelid = {} and indisvalid)",
                    table.oid
                )
            })
            .collect();
        format!(
            "{} as __lighthouse_valid, {} = {index_sum} as __lighthouse_indexes",
            checks.join(" and "),
            sums.join(" + ")
        )
    }
}

impl Table {
    // Catalog names are checked identifiers here, so they are safe inside a string literal.
    fn check(&self, mut columns: Vec<&str>) -> String {
        columns.sort_unstable();
        columns.dedup();
        let expected: Vec<_> = columns
            .iter()
            .filter_map(|name| {
                let column = self.columns.get(*name)?;
                Some(format!(
                    "('{name}', {}, {}, {})",
                    column.number, column.type_oid, column.collation
                ))
            })
            .collect();
        format!(
            "exists(select 1 from pg_catalog.pg_class where oid = to_regclass('{}') and oid = {} \
             and (relkind = 'p' or not relhassubclass)) \
             and (select count(*) from pg_catalog.pg_attribute where attrelid = {} and not attisdropped \
             and (attname, attnum, atttypid, attcollation) in ({})) = {}",
            self.name,
            self.oid,
            self.oid,
            expected.join(", "),
            columns.len()
        )
    }
}

// Equality filters, such as a morph type, can fill the columns before the key.
fn seekable(table: &Table, key: &str, filters: &[Condition]) -> bool {
    let fixed = |name: &str| {
        filters.iter().any(|filter| {
            matches!(filter, Condition::Compare { column, operator: Operator::Eq, part: None, value }
                if column == name && !value.is_null())
        })
    };
    table.indexes.iter().any(|columns| {
        columns
            .iter()
            .map(Option::as_deref)
            .find(|column| !column.is_some_and(|name| name != key && fixed(name)))
            == Some(Some(key))
    })
}
