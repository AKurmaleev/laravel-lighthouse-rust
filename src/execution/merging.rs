//! The "Field Selection Merging" validation rule of the GraphQL specification.
//!
//! The engine compares the fields of one selection set, but neither a field with one inside a fragment on the same
//! type, nor the sub-selections of two fields that are merged. This check covers the whole rule. It runs after the
//! engine's validation, so every name in the document is known and no fragment spreads itself.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::analysis::{Selected, operation, root_type, try_fields};
use crate::engine::parser::types::ExecutableDocument;
use crate::engine::{Pos, ServerError, Variables};
use crate::schema::{Document, Kind, Ty};

type Checked<T> = Result<T, Box<ServerError>>;

/// The field visits left for one document, shared by the checks of all its operations. Nested fragments can expand
/// a small document exponentially, and the complexity limit only measures the selected operation.
pub(super) struct Budget(Cell<Option<usize>>);

impl Budget {
    pub(super) fn new(visits: usize) -> Self {
        Self(Cell::new(Some(visits)))
    }

    fn spend(&self, visits: usize) -> Checked<()> {
        self.0.set(self.0.get().and_then(|left| left.checked_sub(visits)));
        if self.exceeded() {
            return Err(Box::new(ServerError::new(
                "Field merging validation limit exceeded.",
                None,
            )));
        }
        Ok(())
    }

    pub(super) fn exceeded(&self) -> bool {
        self.0.get().is_none()
    }
}

type Groups<'a> = IndexMap<&'a str, Vec<Selected<'a>>>;

/// One set of response-key groups per source selection set. An omitted or skipped field
/// still participates in validation. Runtime filtering only changes which occurrences run.
#[derive(Default)]
struct Grouped<'a> {
    groups: Groups<'a>,
    conditions: Vec<Option<Vec<&'a str>>>,
}

pub(super) struct CheckedFields<'a> {
    sets: HashMap<Pos, Grouped<'a>>,
    /// Named fragments and abstract returns can reuse the same source selection along several paths.
    pub(super) shares_subtrees: bool,
}

impl<'a> CheckedFields<'a> {
    /// A group's first active occurrence determines its position, including in a mutation.
    pub(super) fn active(&self, schema: &Document, pos: Pos, concrete: &str) -> Vec<Vec<Selected<'a>>> {
        let set = &self.sets[&pos];
        let mut seen = HashSet::new();
        let mut groups = Vec::new();
        for group in set.groups.values() {
            let active: Vec<_> = group
                .iter()
                .copied()
                .filter(|field| {
                    set.conditions[field.order].as_ref().is_some_and(|conditions| {
                        conditions
                            .iter()
                            .all(|condition| schema.type_condition_applies(condition, concrete))
                    }) && seen.insert(field.field.pos)
                })
                .collect();
            if !active.is_empty() {
                groups.push(active);
            }
        }
        groups.sort_by_key(|group| group[0].order);
        groups
    }
}

/// Merged fields by response key and parent type. Only an object type is a parent type of its own: fields on two
/// different objects are never merged, and a field on an interface can be merged with any other.
type Merged<'a> = IndexMap<&'a str, IndexMap<Option<&'a str>, Node<'a>>>;

/// Fields that were found equal, represented by the first one.
struct Node<'a> {
    field: Selected<'a>,
    children: Merged<'a>,
}

struct Rule<'a, 'b> {
    schema: &'a Document,
    checked: &'b CheckedFields<'a>,
    budget: &'b Budget,
    typename: Ty,
}

/// Check the original operation. Only the selected operation needs conditions for later execution.
pub(super) fn check<'a>(
    schema: &'a Document,
    document: &'a ExecutableDocument,
    operation_name: Option<&str>,
    variables: Option<&Variables>,
    budget: &Budget,
) -> Checked<CheckedFields<'a>> {
    let Some(operation) = operation(document, operation_name) else {
        return Err(Box::new(ServerError::new("Operation not found.", None)));
    };
    let root = &operation.selection_set;
    let mut pending = vec![(root, root_type(operation.ty))];
    let mut checked = CheckedFields {
        sets: HashMap::new(),
        shares_subtrees: !document.fragments.is_empty(),
    };
    while let Some((set, parent)) = pending.pop() {
        if checked.sets.contains_key(&set.pos) {
            continue;
        }
        checked.shares_subtrees |= matches!(
            schema.get(parent).map(|ty| &ty.kind),
            Some(Kind::Interface { .. } | Kind::Union { .. })
        );
        let mut grouped = Grouped::default();
        try_fields(&set.node, parent, &document.fragments, variables, |item, conditions| {
            budget.spend(1)?;
            let field = &item.field.node;
            grouped
                .groups
                .entry(field.response_key().node.as_str())
                .or_default()
                .push(item);
            if variables.is_some() {
                grouped.conditions.push(conditions.map(<[_]>::to_vec));
            }
            if !field.selection_set.node.items.is_empty() {
                let ty = schema
                    .get(item.parent)
                    .and_then(|ty| ty.field(&field.name.node))
                    .map_or("", |field| field.ty.base());
                pending.push((&field.selection_set, ty));
            }
            Checked::Ok(())
        })?;
        checked.sets.insert(set.pos, grouped);
    }
    let rule = Rule {
        schema,
        checked: &checked,
        budget,
        typename: Ty::named_nn("String"),
    };
    let groups = &checked.sets[&root.pos].groups;
    rule.merge(groups)?;
    rule.check_shapes(groups)?;
    Ok(checked)
}

impl<'a> Rule<'a, '_> {
    /// The type of a field. Introspection types are not part of the schema document.
    fn ty(&self, selected: &Selected<'_>) -> Option<&Ty> {
        let name = selected.field.node.name.node.as_str();
        if name == "__typename" {
            return Some(&self.typename);
        }
        Some(&self.schema.get(selected.parent)?.field(name)?.ty)
    }

    /// The merged selection sets of fields.
    fn children(&self, parents: &[Selected<'a>]) -> Checked<Groups<'a>> {
        let mut groups = Groups::new();
        for parent in parents {
            let set = &parent.field.node.selection_set;
            if !set.node.items.is_empty() {
                for (key, fields) in &self.checked.sets[&set.pos].groups {
                    self.budget.spend(fields.len())?;
                    groups.entry(*key).or_default().extend_from_slice(fields);
                }
            }
        }
        Ok(groups)
    }

    /// Fields that can apply to the same object must be the same field with the same arguments.
    ///
    /// Fields with one parent type are compared with the first of them, which keeps long selections cheap. The
    /// results are kept so that [`overlap`] can compare them with the fields of an interface.
    fn merge(&self, groups: &Groups<'a>) -> Checked<Merged<'a>> {
        let mut merged = Merged::new();
        for (key, selected) in groups {
            let mut parents: IndexMap<Option<&str>, Vec<Selected<'_>>> = IndexMap::new();
            for field in selected {
                let object = self
                    .schema
                    .get(field.parent)
                    .is_some_and(|ty| matches!(ty.kind, Kind::Object { .. }));
                parents.entry(object.then_some(field.parent)).or_default().push(*field);
            }

            let mut nodes = IndexMap::new();
            for (parent, selected) in parents {
                let first = selected[0];
                for other in &selected[1..] {
                    same_field(&first, other)?;
                }
                let children = self.merge(&self.children(&selected)?)?;
                nodes.insert(parent, Node { field: first, children });
            }
            if let Some(any) = nodes.get(&None) {
                for (_, node) in nodes.iter().filter(|(parent, _)| parent.is_some()) {
                    self.overlap(node, any)?;
                }
            }
            merged.insert(*key, nodes);
        }
        Ok(merged)
    }

    /// Fields with one response key must have the same shape, even on objects that never overlap.
    fn check_shapes(&self, groups: &Groups<'a>) -> Checked<()> {
        for selected in groups.values() {
            let first = &selected[0];
            for other in &selected[1..] {
                if let (Some(left), Some(right)) = (self.ty(first), self.ty(other))
                    && !self.same_shape(left, right)
                {
                    return Err(conflict(
                        first,
                        other,
                        &format!("they return conflicting types \"{left}\" and \"{right}\""),
                    ));
                }
            }
            self.check_shapes(&self.children(selected)?)?;
        }
        Ok(())
    }

    /// Compare two merged fields and everything below them.
    fn overlap(&self, left: &Node<'_>, right: &Node<'_>) -> Checked<()> {
        self.budget.spend(1)?;
        same_field(&left.field, &right.field)?;
        for (key, nodes) in &left.children {
            let Some(others) = right.children.get(key) else {
                continue;
            };
            for (parent, node) in nodes {
                for (other_parent, other) in others {
                    if parent.is_none() || other_parent.is_none() || parent == other_parent {
                        self.overlap(node, other)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn same_shape(&self, left: &Ty, right: &Ty) -> bool {
        match (left, right) {
            (Ty::NonNull(left), Ty::NonNull(right)) | (Ty::List(left), Ty::List(right)) => self.same_shape(left, right),
            (Ty::Named(left), Ty::Named(right)) => {
                left == right || (self.schema.is_composite(left) && self.schema.is_composite(right))
            }
            _ => false,
        }
    }
}

fn same_field(left: &Selected<'_>, right: &Selected<'_>) -> Checked<()> {
    let (a, b) = (&left.field.node, &right.field.node);
    if a.name.node != b.name.node {
        return Err(conflict(
            left,
            right,
            &format!("\"{}\" and \"{}\" are different fields", a.name.node, b.name.node),
        ));
    }
    let same_arguments = a.arguments.len() == b.arguments.len()
        && a.arguments
            .iter()
            .all(|(name, value)| b.get_argument(&name.node) == Some(value));
    if !same_arguments {
        return Err(conflict(left, right, "they have differing arguments"));
    }
    Ok(())
}

/// The error in the engine's words.
fn conflict(left: &Selected<'_>, right: &Selected<'_>, reason: &str) -> Box<ServerError> {
    let key = &left.field.node.response_key().node;
    let mut error = ServerError::new(
        format!(
            "Fields \"{key}\" conflict because {reason}. Use different aliases on the fields to fetch both if this \
             was intentional."
        ),
        None,
    );
    error.locations = vec![left.field.pos, right.field.pos];
    Box::new(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausting_the_budget_inside_a_fragment_stops_the_whole_walk() {
        let document = crate::engine::parser::parse_query(
            "{ ...F after } fragment F on Query { first ... { second third } fourth }",
        )
        .unwrap();
        let root = &operation(&document, None).unwrap().selection_set.node;
        let budget = Budget::new(1);
        let mut visited = Vec::new();
        let error = try_fields(root, "Query", &document.fragments, None, |item, _| {
            visited.push(item.field.node.name.node.as_str());
            budget.spend(1)
        })
        .unwrap_err();

        assert_eq!(error.message, "Field merging validation limit exceeded.");
        assert_eq!(visited, ["first", "second"]);
    }
}
