//! The "Field Selection Merging" validation rule of the GraphQL specification.
//!
//! The engine compares the fields of one selection set, but neither a field with one inside a fragment on the same
//! type, nor the sub-selections of two fields that are merged. This check covers the whole rule. It runs after the
//! engine's validation, so every name in the document is known and no fragment spreads itself.

use std::collections::HashSet;

use indexmap::IndexMap;

use super::analysis::{Fragments, Selected, fields, operation, root_type};
use crate::engine::ServerError;
use crate::engine::parser::types::ExecutableDocument;
use crate::schema::{Document, Kind, Ty};

type Checked<T> = Result<T, Box<ServerError>>;

/// Fields by response key.
type Groups<'a> = IndexMap<&'a str, Vec<Selected<'a>>>;

/// Merged fields by response key and parent type. Only an object type is a parent type of its own: fields on two
/// different objects are never merged, and a field on an interface can be merged with any other.
type Merged<'a> = IndexMap<&'a str, IndexMap<Option<&'a str>, Node<'a>>>;

/// Fields that were found equal, represented by the first one.
struct Node<'a> {
    field: Selected<'a>,
    children: Merged<'a>,
}

struct Rule<'a> {
    schema: &'a Document,
    fragments: &'a Fragments,
    typename: Ty,
}

/// The first conflict between two fields of the operation that share a response key.
pub(super) fn check(schema: &Document, document: &ExecutableDocument, operation_name: Option<&str>) -> Checked<()> {
    let Some(operation) = operation(document, operation_name) else {
        return Ok(());
    };
    let rule = Rule {
        schema,
        fragments: &document.fragments,
        typename: Ty::named_nn("String"),
    };
    let mut selected = Vec::new();
    let set = &operation.selection_set.node;
    fields(
        set,
        root_type(operation.ty),
        rule.fragments,
        &mut HashSet::new(),
        &mut selected,
    );

    let groups = group(selected);
    rule.merge(&groups)?;
    rule.check_shapes(&groups)
}

fn group(selected: Vec<Selected<'_>>) -> Groups<'_> {
    let mut groups = Groups::new();
    for field in selected {
        groups
            .entry(field.field.node.response_key().node.as_str())
            .or_default()
            .push(field);
    }
    groups
}

impl<'a> Rule<'a> {
    /// The type of a field. Introspection types are not part of the schema document.
    fn ty(&self, selected: &Selected<'_>) -> Option<&Ty> {
        let name = selected.field.node.name.node.as_str();
        if name == "__typename" {
            return Some(&self.typename);
        }
        Some(&self.schema.get(selected.parent)?.field(name)?.ty)
    }

    /// The merged selection sets of fields.
    fn children(&self, parents: &[Selected<'a>]) -> Groups<'a> {
        let mut selected = Vec::new();
        for parent in parents {
            let ty = self
                .schema
                .get(parent.parent)
                .and_then(|ty| ty.field(&parent.field.node.name.node))
                .map_or("", |field| field.ty.base());
            let set = &parent.field.node.selection_set.node;
            fields(set, ty, self.fragments, &mut HashSet::new(), &mut selected);
        }
        group(selected)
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
                let children = self.merge(&self.children(&selected))?;
                nodes.insert(parent, Node { field: first, children });
            }
            if let Some(any) = nodes.get(&None) {
                for (_, node) in nodes.iter().filter(|(parent, _)| parent.is_some()) {
                    overlap(node, any)?;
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
            self.check_shapes(&self.children(selected))?;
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

/// Compare two merged fields and everything below them.
fn overlap(left: &Node<'_>, right: &Node<'_>) -> Checked<()> {
    same_field(&left.field, &right.field)?;
    for (key, nodes) in &left.children {
        let Some(others) = right.children.get(key) else {
            continue;
        };
        for (parent, node) in nodes {
            for (other_parent, other) in others {
                if parent.is_none() || other_parent.is_none() || parent == other_parent {
                    overlap(node, other)?;
                }
            }
        }
    }
    Ok(())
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
