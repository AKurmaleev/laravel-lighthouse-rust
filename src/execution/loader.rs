//! Batch loading for relation fields, so a list of N parents costs one query per relation instead of N.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use async_graphql::dataloader::Loader;
use serde_json::Value as Json;

use super::plan::Relation;
use crate::datasource::{DataSource, Row};
use crate::error::Error;
use crate::query::{Aggregate, Condition, QuerySpec};

/// A key value, normalized so that `1` and `"1"` match.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum KeyValue {
    Int(i64),
    Text(String),
}

impl KeyValue {
    pub(crate) fn from_json(value: &Json) -> Option<Self> {
        match value {
            Json::Number(number) => Some(
                number
                    .as_i64()
                    .map_or_else(|| Self::Text(number.to_string()), Self::Int),
            ),
            Json::String(text) => Some(match text.parse::<i64>() {
                Ok(int) if int.to_string() == *text => Self::Int(int),
                _ => Self::Text(text.clone()),
            }),
            Json::Bool(flag) => Some(Self::Int(i64::from(*flag))),
            _ => None,
        }
    }

    pub(crate) fn to_json(&self) -> Json {
        match self {
            Self::Int(int) => Json::from(*int),
            Self::Text(text) => Json::String(text.clone()),
        }
    }
}

/// One relation query shape: the relation plus the constraints from the field's arguments.
#[derive(Debug)]
pub(crate) struct Batch {
    pub(crate) id: String,
    pub(crate) relation: Relation,
    /// Conditions and ordering on the related table, without the parent key condition.
    pub(crate) query: QuerySpec,
    /// A `@limit` per parent.
    pub(crate) limit: Option<u64>,
}

/// A request for the related rows of one parent.
#[derive(Debug, Clone)]
pub(crate) struct RelationKey {
    pub(crate) batch: Arc<Batch>,
    pub(crate) value: KeyValue,
}

impl PartialEq for RelationKey {
    fn eq(&self, other: &Self) -> bool {
        self.batch.id == other.batch.id && self.value == other.value
    }
}

impl Eq for RelationKey {}

impl Hash for RelationKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.batch.id.hash(state);
        self.value.hash(state);
    }
}

/// A request for an aggregate over the related rows of one parent.
#[derive(Debug, Clone)]
pub(crate) struct AggregateKey {
    pub(crate) batch: Arc<AggregateBatch>,
    pub(crate) value: KeyValue,
}

/// One aggregate query shape.
#[derive(Debug)]
pub(crate) struct AggregateBatch {
    pub(crate) id: String,
    pub(crate) relation: Relation,
    pub(crate) query: QuerySpec,
    pub(crate) function: Aggregate,
    pub(crate) column: String,
}

impl PartialEq for AggregateKey {
    fn eq(&self, other: &Self) -> bool {
        self.batch.id == other.batch.id && self.value == other.value
    }
}

impl Eq for AggregateKey {}

impl Hash for AggregateKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.batch.id.hash(state);
        self.value.hash(state);
    }
}

/// The loader behind relation and aggregate batching.
pub(crate) struct BatchLoader {
    pub(crate) source: Arc<dyn DataSource>,
}

fn group_by_batch<K: Clone, B: ?Sized>(keys: &[K], batch_id: impl Fn(&K) -> (&str, Arc<B>)) -> Vec<(Arc<B>, Vec<K>)> {
    let mut groups: Vec<(String, Arc<B>, Vec<K>)> = Vec::new();

    for key in keys {
        let (id, batch) = batch_id(key);
        match groups.iter_mut().find(|(existing, _, _)| existing == id) {
            Some((_, _, members)) => members.push(key.clone()),
            None => groups.push((id.to_owned(), batch, vec![key.clone()])),
        }
    }

    groups.into_iter().map(|(_, batch, members)| (batch, members)).collect()
}

/// The related rows for each parent value: one query, or two with a pivot table.
pub(crate) async fn load_related(
    source: &dyn DataSource,
    relation: &Relation,
    query: &QuerySpec,
    values: &[KeyValue],
) -> Result<HashMap<KeyValue, Vec<Row>>, Error> {
    let mut out: HashMap<KeyValue, Vec<Row>> = HashMap::new();
    let parent_values: Vec<Json> = values.iter().map(KeyValue::to_json).collect();

    match &relation.pivot {
        None => {
            let mut spec = query.clone();
            spec.filter(Condition::is_in(relation.foreign.clone(), parent_values));

            for row in source.select(spec).await? {
                if let Some(key) = row.get(&relation.foreign).and_then(KeyValue::from_json) {
                    out.entry(key).or_default().push(row);
                }
            }
        }
        Some(pivot) => {
            let mut pivot_query = QuerySpec::table(pivot.table.clone());
            pivot_query.filter(Condition::is_in(pivot.foreign_pivot_key.clone(), parent_values));
            let pivot_rows = source.select(pivot_query).await?;

            let related_values: Vec<Json> = pivot_rows
                .iter()
                .filter_map(|row| row.get(&pivot.related_pivot_key).cloned())
                .collect();

            let mut spec = query.clone();
            spec.filter(Condition::is_in(relation.foreign.clone(), related_values));
            let related = source.select(spec).await?;

            // Keep the related query's order for every parent.
            for row in &related {
                let Some(related_key) = row.get(&relation.foreign).and_then(KeyValue::from_json) else {
                    continue;
                };

                for pivot_row in &pivot_rows {
                    let matches = pivot_row
                        .get(&pivot.related_pivot_key)
                        .and_then(KeyValue::from_json)
                        .is_some_and(|key| key == related_key);

                    if matches
                        && let Some(parent) = pivot_row.get(&pivot.foreign_pivot_key).and_then(KeyValue::from_json)
                    {
                        let mut with_pivot = row.clone();
                        with_pivot.insert("pivot".to_owned(), Json::Object(pivot_row.clone()));
                        out.entry(parent).or_default().push(with_pivot);
                    }
                }
            }
        }
    }

    Ok(out)
}

impl Loader<RelationKey> for BatchLoader {
    type Value = Vec<Row>;
    type Error = Error;

    async fn load(&self, keys: &[RelationKey]) -> Result<HashMap<RelationKey, Vec<Row>>, Error> {
        let mut out = HashMap::new();

        for (batch, members) in group_by_batch(keys, |key| (key.batch.id.as_str(), Arc::clone(&key.batch))) {
            let values: Vec<KeyValue> = members.iter().map(|key| key.value.clone()).collect();
            let mut rows = load_related(self.source.as_ref(), &batch.relation, &batch.query, &values).await?;

            for key in members {
                let mut related = rows.remove(&key.value).unwrap_or_default();
                if let Some(limit) = batch.limit {
                    related.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
                }
                out.insert(key, related);
            }
        }

        Ok(out)
    }
}

impl Loader<AggregateKey> for BatchLoader {
    type Value = Json;
    type Error = Error;

    async fn load(&self, keys: &[AggregateKey]) -> Result<HashMap<AggregateKey, Json>, Error> {
        let mut out = HashMap::new();

        for (batch, members) in group_by_batch(keys, |key| (key.batch.id.as_str(), Arc::clone(&key.batch))) {
            let values: Vec<Json> = members.iter().map(|key| key.value.to_json()).collect();

            let (spec, group_column) = match &batch.relation.pivot {
                None => {
                    let mut spec = batch.query.clone();
                    spec.filter(Condition::is_in(batch.relation.foreign.clone(), values));
                    (spec, batch.relation.foreign.clone())
                }
                Some(pivot) => {
                    let mut spec = QuerySpec::table(pivot.table.clone());
                    spec.filter(Condition::is_in(pivot.foreign_pivot_key.clone(), values));
                    (spec, pivot.foreign_pivot_key.clone())
                }
            };

            let results = self
                .source
                .aggregate(spec, batch.function, batch.column.clone(), Some(group_column))
                .await?;

            let by_key: HashMap<KeyValue, Json> = results
                .into_iter()
                .filter_map(|(key, value)| Some((KeyValue::from_json(&key)?, value)))
                .collect();

            let empty = match batch.function {
                Aggregate::Count | Aggregate::CountDistinct => Json::from(0),
                _ => Json::Null,
            };

            for key in members {
                let value = by_key.get(&key.value).cloned().unwrap_or_else(|| empty.clone());
                out.insert(key, value);
            }
        }

        Ok(out)
    }
}
