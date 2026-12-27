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

use crate::engine::QueryPathNode;
use crate::engine::parser::types::{ExecutableDocument, OperationDefinition, Selection};
use crate::error::Result;

/// The resolved fields of one request, by response path. `merging` has checked that all occurrences of a path are the
/// same field with the same arguments.
///
/// The cells need no Tokio runtime. If the occurrence that fills one is cancelled, a waiting one takes over.
#[derive(Default)]
pub(super) struct Resolutions(Mutex<HashMap<String, Arc<OnceCell<Result<Json>>>>>);

impl Resolutions {
    /// The result of the field at `path`, from `resolve` unless another occurrence already runs or ran it.
    pub(super) async fn once(
        &self,
        path: &QueryPathNode<'_>,
        resolve: impl Future<Output = Result<Json>>,
    ) -> Result<Json> {
        let resolution = Arc::clone(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(path.to_string())
                .or_default(),
        );
        resolution.get_or_init(|| resolve).await.clone()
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
