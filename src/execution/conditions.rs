//! `@whereConditions` and `@whereHasConditions`: client-built condition trees with `AND`, `OR` and `HAS`.

use serde_json::Value as Json;

use super::plan::Relation;
use super::resolve::{Shared, apply_global_scopes};
use crate::error::{Error, Result};
use crate::query::{Condition, HasCondition, HasPivot, Operator, QuerySpec};

/// The condition for a `@whereConditions` value, or a `@whereHasConditions` value on `relation`.
pub(crate) fn where_conditions(
    shared: &Shared,
    model_type: &str,
    value: &Json,
    relation: Option<&str>,
) -> Result<Condition> {
    match relation {
        None => build(shared, model_type, value),
        Some(relation) => has(shared, model_type, relation, Some(value), Operator::Ge, 1),
    }
}

fn operator_of(value: Option<&Json>, default: Operator) -> Result<Operator> {
    match value.and_then(Json::as_str) {
        None => Ok(default),
        Some(text) => {
            Operator::parse(text).ok_or_else(|| Error::client(format!("The operator {text} is not supported.")))
        }
    }
}

/// Shared built-in leaf translation. Unknown/JSON operators remain with the caller's dispatch policy.
fn builtin_condition(column: String, operator: &str, given: Option<&Json>) -> Result<Option<Condition>> {
    let missing = || {
        Error::client(format!(
            "Did not receive a value to match the WhereConditions for column {column}."
        ))
    };
    Ok(Some(match operator {
        "Null" | "NotNull" => Condition::Null {
            column,
            negate: operator == "NotNull",
        },
        "In" | "NotIn" => {
            let values = given.and_then(Json::as_array).cloned().ok_or_else(missing)?;
            Condition::In {
                column,
                values,
                negate: operator == "NotIn",
            }
        }
        "Between" | "NotBetween" => {
            let bounds = given
                .and_then(Json::as_array)
                .filter(|bounds| bounds.len() == 2)
                .ok_or_else(missing)?;
            Condition::Between {
                column,
                low: bounds[0].clone(),
                high: bounds[1].clone(),
                negate: operator == "NotBetween",
            }
        }
        other => {
            let Some(operator) = Operator::parse(other) else {
                return Ok(None);
            };
            let value = given.cloned().ok_or_else(missing)?;
            Condition::Compare {
                column,
                operator,
                value,
                part: None,
            }
        }
    }))
}

/// One level of a condition tree: its own comparison, then `AND`, `OR` and `HAS`, all combined with `and`.
fn build(shared: &Shared, model_type: &str, value: &Json) -> Result<Condition> {
    let Json::Object(input) = value else {
        return Ok(Condition::All(Vec::new()));
    };

    let mut parts = Vec::new();

    if let Some(column) = input.get("column").and_then(Json::as_str) {
        let operator = input.get("operator").and_then(Json::as_str).unwrap_or("=");
        let given = input.get("value");
        let missing = || {
            Error::client(format!(
                "Did not receive a value to match the WhereConditions for column {column}."
            ))
        };
        let column = column.to_owned();

        parts.push(match operator {
            "Null" | "NotNull" | "In" | "NotIn" | "Between" | "NotBetween" => {
                builtin_condition(column, operator, given)?
                    .ok_or_else(|| Error::client(format!("The operator {operator} is not supported.")))?
            }
            "JsonContainsKey" => Condition::JsonHasKey { column },
            "JsonDoesntContainKey" => Condition::Not(Box::new(Condition::JsonHasKey { column })),

            "JsonContains" | "JsonDoesntContain" => {
                let contains = Condition::JsonContains {
                    column,
                    value: given.cloned().ok_or_else(missing)?,
                };
                if operator == "JsonContains" {
                    contains
                } else {
                    Condition::Not(Box::new(contains))
                }
            }
            length if length.starts_with(crate::query::JSON_LENGTH_PREFIX) => {
                let operator = match &length[crate::query::JSON_LENGTH_PREFIX.len()..] {
                    "Eq" => Operator::Eq,
                    "Neq" => Operator::Ne,
                    "Lt" => Operator::Lt,
                    "Gt" => Operator::Gt,
                    "Lte" => Operator::Le,
                    _ => Operator::Ge,
                };
                Condition::JsonLength {
                    column,
                    operator,
                    value: given.cloned().ok_or_else(missing)?,
                }
            }
            other => {
                if let Some(condition) = crate::schema::operators::apply(&shared.lighthouse, other, &column, given) {
                    condition?
                } else {
                    builtin_condition(column, other, given)?
                        .ok_or_else(|| Error::client(format!("The operator {other} is not supported.")))?
                }
            }
        });
    }

    if let Some(Json::Array(items)) = input.get("AND") {
        parts.push(Condition::All(
            items
                .iter()
                .map(|item| build(shared, model_type, item))
                .collect::<Result<_>>()?,
        ));
    }

    if let Some(Json::Array(items)) = input.get("OR") {
        parts.push(Condition::Any(
            items
                .iter()
                .map(|item| build(shared, model_type, item))
                .collect::<Result<_>>()?,
        ));
    }

    if let Some(Json::Object(relation_input)) = input.get("HAS") {
        let relation = relation_input
            .get("relation")
            .and_then(Json::as_str)
            .ok_or_else(|| Error::client("HAS needs a relation."))?;
        let operator = operator_of(relation_input.get("operator"), Operator::Ge)?;
        let amount = relation_input.get("amount").and_then(Json::as_i64).unwrap_or(1);
        parts.push(has(
            shared,
            model_type,
            relation,
            relation_input.get("condition"),
            operator,
            amount,
        )?);
    }

    Ok(Condition::All(parts))
}

/// Normalize the supported non-relation subset used by caller-owned builders.
/// Unlike native empty groups, non-emitting helper children contribute no predicate.
#[cfg(feature = "laravel")]
pub(super) fn enhancement_conditions(
    value: &Json,
    columns: &[String],
    operators: &[(String, crate::schema::operators::WhereOperatorFn)],
) -> Result<Option<Condition>> {
    enum Task<'a> {
        Node(&'a Json),
        Group(&'a [Json], bool),
        Finish(usize, bool),
    }
    let invalid = || Error::internal("Query enhancement requires supported built-in conditions on registered columns.");
    let scalar = |value: &Json| !value.is_array() && !value.is_object();
    let mut tasks = vec![Task::Node(value)];
    let mut results = Vec::new();
    while let Some(task) = tasks.pop() {
        match task {
            Task::Node(Json::Null) => results.push(None),
            Task::Node(Json::Object(input)) => {
                if input
                    .keys()
                    .any(|key| !matches!(key.as_str(), "column" | "operator" | "value" | "AND" | "OR"))
                {
                    return Err(invalid());
                }
                let mut count = 1;
                for key in ["AND", "OR"] {
                    if input.get(key).is_some_and(|value| !value.is_null()) {
                        count += 1;
                    }
                }
                tasks.push(Task::Finish(count, false));
                for (key, any) in [("OR", true), ("AND", false)] {
                    if let Some(value) = input.get(key).filter(|value| !value.is_null()) {
                        tasks.push(Task::Group(value.as_array().ok_or_else(invalid)?, any));
                    }
                }
                let leaf = match input.get("column").filter(|value| !value.is_null()) {
                    None => {
                        if input.contains_key("operator") || input.contains_key("value") {
                            return Err(invalid());
                        }
                        None
                    }
                    Some(column) => {
                        let column = column
                            .as_str()
                            .filter(|column| columns.iter().any(|known| known == *column))
                            .ok_or_else(invalid)?
                            .to_owned();
                        let operator = input.get("operator").and_then(Json::as_str).unwrap_or("=");
                        let given = input.get("value");
                        let condition = if let Some(result) =
                            crate::schema::operators::apply_callbacks(operators, operator, &column, given)
                        {
                            let condition = result?;
                            let mut pending = vec![&condition];
                            while let Some(node) = pending.pop() {
                                match node {
                                    Condition::All(children) | Condition::Any(children) => {
                                        pending.extend(children.iter().rev());
                                    }
                                    Condition::Compare {
                                        column,
                                        value,
                                        part: None,
                                        ..
                                    } if columns.contains(column) && scalar(value) => {}
                                    Condition::In { column, values, .. }
                                        if columns.contains(column) && values.iter().all(scalar) => {}
                                    Condition::Between { column, low, high, .. }
                                        if columns.contains(column) && scalar(low) && scalar(high) => {}
                                    Condition::Null { column, .. } if columns.contains(column) => {}
                                    _ => {
                                        return Err(Error::internal(
                                            "Query enhancement produced an unsupported registered condition.",
                                        ));
                                    }
                                }
                            }
                            condition
                        } else {
                            let scalar_values = match operator {
                                "Null" | "NotNull" => true,
                                "In" | "NotIn" | "Between" | "NotBetween" => given
                                    .and_then(Json::as_array)
                                    .is_some_and(|items| items.iter().all(scalar)),
                                _ => given.is_none_or(scalar),
                            };
                            if !scalar_values {
                                return Err(invalid());
                            }
                            builtin_condition(column, operator, given)
                                .map_err(|_| invalid())?
                                .ok_or_else(invalid)?
                        };
                        Some(condition)
                    }
                };
                results.push(leaf);
            }
            Task::Node(_) => return Err(invalid()),
            Task::Group(items, any) => {
                tasks.push(Task::Finish(items.len(), any));
                tasks.extend(items.iter().rev().map(Task::Node));
            }
            Task::Finish(count, any) => {
                let start = results.len().checked_sub(count).ok_or_else(invalid)?;
                let children: Vec<_> = results.drain(start..).flatten().collect();
                results.push(if children.is_empty() {
                    None
                } else if any {
                    Some(Condition::Any(children))
                } else {
                    Some(Condition::All(children))
                });
            }
        }
    }
    results.pop().ok_or_else(invalid)
}

/// A `has` condition on the relation field `relation` of `model_type`.
pub(crate) fn has(
    shared: &Shared,
    model_type: &str,
    relation: &str,
    condition: Option<&Json>,
    operator: Operator,
    amount: i64,
) -> Result<Condition> {
    let found: &Relation = shared
        .relation(model_type, relation)
        .ok_or_else(|| Error::client(format!("The relation {relation} does not exist on {model_type}.")))?;

    let mut related = QuerySpec::table(found.related.table.clone());
    apply_global_scopes(&shared.lighthouse, &found.related, &mut related, None, &[]);
    if let Some(condition) = condition.filter(|condition| !condition.is_null()) {
        related.filter(build(shared, &found.related_type, condition)?);
    }
    if let Some((column, value)) = &found.morph {
        related.filter(Condition::eq(column.clone(), value.clone()));
    }

    let (foreign, pivot) = match &found.pivot {
        None => (found.foreign.clone(), None),
        Some(pivot) => {
            let mut query = QuerySpec::table(pivot.table.clone());
            if let Some((column, value)) = &pivot.morph {
                query.filter(Condition::eq(column.clone(), value.clone()));
            }
            (
                pivot.foreign_pivot_key.clone(),
                Some(HasPivot {
                    query,
                    foreign_pivot_key: pivot.foreign_pivot_key.clone(),
                    related_pivot_key: pivot.related_pivot_key.clone(),
                    related_key: found.foreign.clone(),
                }),
            )
        }
    };

    Ok(Condition::Has(Box::new(HasCondition {
        column: found.parent_key.clone(),
        related,
        foreign,
        pivot,
        operator,
        amount,
    })))
}
