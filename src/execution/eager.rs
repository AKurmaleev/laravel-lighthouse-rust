//! `@with`, `@withCount` and `@lazyLoad`: loading relations onto records before or after a field resolves.

use serde_json::Value as Json;

use super::loader::{KeyValue, load_related};
use super::plan::EagerLoadSpec;
use super::resolve::{Shared, apply_global_scopes};
use crate::datasource::{Context, Row};
use crate::error::{Error, Result};
use crate::naming::snake;
use crate::query::QuerySpec;

/// Load relations (or their counts) onto the parent record before a field such as a `@method` reads them.
pub(crate) async fn load_withs(
    shared: &Shared,
    context: &Context,
    type_name: &str,
    withs: &[EagerLoadSpec],
    row: &mut Row,
) -> Result<()> {
    for entry in withs {
        let name = &entry.relation;
        let mut rows = vec![row.clone()];
        attach(shared, context, type_name, name, &entry.scopes, &mut rows).await?;
        let Some(loaded) = rows.pop().and_then(|mut loaded| loaded.remove(name)) else {
            continue;
        };

        if entry.count {
            let total = match &loaded {
                Json::Array(items) => items.len(),
                Json::Null => 0,
                _ => 1,
            };
            row.insert(format!("{}_count", snake(name)), Json::from(total));
        } else {
            row.insert(name.clone(), loaded);
        }
    }

    Ok(())
}

/// Load relations onto the records a field returned.
pub(crate) async fn lazy_load(
    shared: &Shared,
    context: &Context,
    type_name: &str,
    relations: &[String],
    result: &mut Json,
) -> Result<()> {
    let mut rows: Vec<Row> = match result {
        Json::Object(row) => vec![std::mem::take(row)],
        Json::Array(items) => items
            .iter_mut()
            .filter_map(|item| item.as_object_mut().map(std::mem::take))
            .collect(),
        _ => return Ok(()),
    };

    for name in relations {
        attach(shared, context, type_name, name, &[], &mut rows).await?;
    }

    match result {
        Json::Object(row) => {
            if let Some(loaded) = rows.pop() {
                *row = loaded;
            }
        }
        Json::Array(items) => {
            let mut loaded = rows.into_iter();
            for item in items.iter_mut() {
                if item.is_object()
                    && let Some(row) = loaded.next()
                {
                    *item = Json::Object(row);
                }
            }
        }
        _ => {}
    }

    Ok(())
}

/// Attach the relation `name` to every row, in one batch.
async fn attach(
    shared: &Shared,
    context: &Context,
    type_name: &str,
    name: &str,
    scopes: &[String],
    rows: &mut [Row],
) -> Result<()> {
    let relation = shared
        .relation(type_name, name)
        .ok_or_else(|| Error::internal(format!("no relation [{name}] on [{type_name}]")))?;

    let values: Vec<KeyValue> = rows
        .iter()
        .filter_map(|row| row.get(&relation.parent_key).and_then(KeyValue::from_json))
        .collect();

    let mut spec = QuerySpec::table(relation.related.table.clone());
    for name in scopes {
        let scope = shared
            .lighthouse
            .scopes
            .get(&(relation.related.name.clone(), name.clone()))
            .ok_or_else(|| {
                Error::internal(format!(
                    "no scope [{name}] is registered for [{}]",
                    relation.related.name
                ))
            })?;
        scope(&mut spec, &Json::Null);
    }
    apply_global_scopes(&shared.lighthouse, &relation.related, &mut spec, None, &[]);
    let mut loaded = if values.is_empty() {
        std::collections::HashMap::new()
    } else {
        load_related(context.source().as_ref(), relation, &spec, &values).await?
    };

    for row in rows.iter_mut() {
        let related = row
            .get(&relation.parent_key)
            .and_then(KeyValue::from_json)
            .and_then(|key| loaded.get(&key).cloned())
            .unwrap_or_default();
        let value = if relation.kind.is_many() {
            Json::Array(related.into_iter().map(Json::Object).collect())
        } else {
            related.into_iter().next().map_or(Json::Null, Json::Object)
        };
        row.insert(name.to_owned(), value);
    }

    loaded.clear();
    Ok(())
}
