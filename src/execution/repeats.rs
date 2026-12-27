//! Resolving a repeated field once.
//!
//! The GraphQL specification merges the fields of a selection set that share a response key and executes them once.
//! The engine resolves every occurrence and only merges the results. For a request that repeats a field, this module
//! keeps the result of each response path: the first occurrence runs the resolver and the others wait for its result.
//! Each occurrence still completes its own sub-selection, and the engine merges those.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value as Json;
use tokio::sync::OnceCell;

use crate::engine::parser::types::{ExecutableDocument, Field, OperationDefinition, Selection};
use crate::engine::{Name, Positioned, QueryPathNode, QueryValue};
use crate::error::{Error, Result};

/// The resolved fields of one request, by response path.
#[derive(Default)]
pub(super) struct Resolutions(Mutex<HashMap<String, Arc<Resolution>>>);

struct Resolution {
    name: Name,
    arguments: Vec<(Positioned<Name>, Positioned<QueryValue>)>,
    /// Needs no Tokio runtime. If the occurrence that fills it is cancelled, a waiting one takes over.
    result: OnceCell<Result<Json>>,
}

impl Resolution {
    fn matches(&self, field: &Field) -> bool {
        self.name == field.name.node
            && self.arguments.len() == field.arguments.len()
            && self
                .arguments
                .iter()
                .all(|(name, value)| field.get_argument(&name.node) == Some(value))
    }
}

impl Resolutions {
    /// The result of the field at `path`, from `resolve` unless another occurrence already runs or ran it.
    pub(super) async fn once(
        &self,
        path: &QueryPathNode<'_>,
        field: &Field,
        resolve: impl Future<Output = Result<Json>>,
    ) -> Result<Json> {
        let resolution = Arc::clone(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(path.to_string())
                .or_insert_with(|| {
                    Arc::new(Resolution {
                        name: field.name.node.clone(),
                        arguments: field.arguments.clone(),
                        result: OnceCell::new(),
                    })
                }),
        );

        // The engine's validation compares neither a field with one inside a fragment on the same type, nor the
        // sub-selections of two occurrences. Such a conflict only shows up here.
        if !resolution.matches(field) {
            return Err(Error::client(format!(
                "Fields \"{}\" conflict because they are different fields or have differing arguments. Use different \
                 aliases on the fields to fetch both if this was intentional.",
                field.response_key().node
            )));
        }

        resolution.result.get_or_init(|| resolve).await.clone()
    }
}

/// Whether a selection set of the operation can hold the same response key twice. Without one, every response path
/// is resolved once anyway.
///
/// Type conditions, `@skip` and `@include` are ignored, so the answer can be a needless `true` but never a wrong
/// `false`.
pub(super) fn repeats_a_field(document: &ExecutableDocument, operation: &OperationDefinition) -> bool {
    // Fragments are checked on their own, so the fields that a spread adds only count towards the current set. This
    // also ends the walk for fragments that spread themselves.
    let mut sets: Vec<_> = document
        .fragments
        .values()
        .map(|fragment| &fragment.node.selection_set.node)
        .chain([&operation.selection_set.node])
        .collect();

    while let Some(set) = sets.pop() {
        let mut keys = HashSet::new();
        let mut spreads = HashSet::new();
        let mut parts = vec![(set, false)];
        while let Some((part, spread)) = parts.pop() {
            for item in &part.items {
                match &item.node {
                    Selection::Field(field) => {
                        if !keys.insert(&field.node.response_key().node) {
                            return true;
                        }
                        let children = &field.node.selection_set.node;
                        if !spread && !children.items.is_empty() {
                            sets.push(children);
                        }
                    }
                    Selection::InlineFragment(fragment) => parts.push((&fragment.node.selection_set.node, spread)),
                    Selection::FragmentSpread(fragment) => {
                        let name = &fragment.node.fragment_name.node;
                        if !spreads.insert(name) {
                            return true;
                        }
                        if let Some(fragment) = document.fragments.get(name) {
                            parts.push((&fragment.node.selection_set.node, true));
                        }
                    }
                }
            }
        }
    }

    false
}
