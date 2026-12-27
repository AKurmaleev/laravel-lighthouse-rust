//! Objects without a selected field.
//!
//! The engine completes an object to `null` when its selection set adds no field, because every field is skipped or
//! belongs to a fragment on another type. The GraphQL specification asks for `{}`. The engine returns the same `null`
//! when it drops the only field of an object for a missing variable, or for a `null` list item. So the resolver of a
//! field notes the objects that are really empty, and `NullPropagation` completes those.

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use super::analysis::Fragments;
use crate::engine::parser::types::{Selection, SelectionSet};
use crate::engine::{Context, QueryPathNode};
use crate::schema::{Document, Kind};

/// The response paths of the empty objects of one request.
#[derive(Default)]
pub(super) struct EmptyObjects(Mutex<HashSet<Vec<String>>>);

impl EmptyObjects {
    pub(super) fn contains(&self, path: &QueryPathNode<'_>) -> bool {
        let paths = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        !paths.is_empty() && paths.contains(&path.to_string_vec())
    }
}

/// Finds the empty objects in the result of one field.
pub(super) struct Finder<'a> {
    schema: &'a Document,
    fragments: &'a Fragments,
    set: &'a SelectionSet,
    found: &'a EmptyObjects,
    path: Vec<String>,
}

impl<'a> Finder<'a> {
    /// `None` if the selection set has a field for every type, as nearly all have.
    pub(super) fn new(schema: &'a Document, ctx: &Context<'a>) -> Option<Self> {
        let set = &ctx.item.node.selection_set.node;
        if set.items.iter().any(|item| matches!(item.node, Selection::Field(_))) {
            return None;
        }
        Some(Self {
            schema,
            fragments: &ctx.query_env.fragments,
            set,
            found: ctx.data_opt()?,
            path: ctx.path_node.as_ref()?.to_string_vec(),
        })
    }

    pub(super) fn enter(&mut self, index: usize) {
        self.path.push(index.to_string());
    }

    pub(super) fn leave(&mut self) {
        self.path.pop();
    }

    /// Note the object at the current path if nothing is selected for its type.
    pub(super) fn object(&self, name: &str) {
        if !self.selects_a_field(self.set, name) {
            let mut paths = self.found.0.lock().unwrap_or_else(PoisonError::into_inner);
            paths.insert(self.path.clone());
        }
    }

    /// The engine has already removed skipped selections, and validation has ruled out fragment cycles.
    fn selects_a_field(&self, set: &SelectionSet, name: &str) -> bool {
        set.items.iter().any(|item| {
            let (condition, set) = match &item.node {
                Selection::Field(_) => return true,
                Selection::InlineFragment(fragment) => {
                    (fragment.node.type_condition.as_ref(), &fragment.node.selection_set)
                }
                Selection::FragmentSpread(spread) => match self.fragments.get(&spread.node.fragment_name.node) {
                    Some(fragment) => (Some(&fragment.node.type_condition), &fragment.node.selection_set),
                    None => return false,
                },
            };
            condition.is_none_or(|condition| self.applies(condition.node.on.node.as_str(), name))
                && self.selects_a_field(&set.node, name)
        })
    }

    fn applies(&self, condition: &str, name: &str) -> bool {
        condition == name || match self.schema.get(condition).map(|ty| &ty.kind) {
            Some(Kind::Union { members }) => members.iter().any(|member| member == name),
            Some(Kind::Interface { .. }) => self.schema.get(name).is_some_and(
                |ty| matches!(&ty.kind, Kind::Object { implements, .. } if implements.iter().any(|of| of == condition)),
            ),
            _ => false,
        }
    }
}
