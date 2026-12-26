//! Null propagation for failed fields.
//!
//! When a field fails, async-graphql records the error and leaves the field out of its parent object, and it adds no
//! path to an error that a resolver returned. The GraphQL specification asks for `null` at the nearest nullable
//! position instead. This extension sees every field and list item with its path and type, so it can do that.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_graphql::extensions::{Extension, ExtensionContext, ExtensionFactory, NextExecute, NextResolve, ResolveInfo};
use async_graphql::{PathSegment, QueryPathNode, QueryPathSegment, Response, ServerError, ServerResult, Value};

/// Creates the per-request [`NullPropagation`].
pub(super) struct NullPropagationFactory(pub(super) Arc<super::resolve::Shared>);

impl ExtensionFactory for NullPropagationFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(NullPropagation {
            shared: Arc::clone(&self.0),
            failed: AtomicBool::new(false),
            state: Mutex::new(State::default()),
        })
    }
}

struct NullPropagation {
    shared: Arc<super::resolve::Shared>,
    /// Whether any field failed. Requests without failures never build a path.
    failed: AtomicBool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    errors: Vec<ServerError>,
    /// The response positions that must be null. The empty path is `data` itself.
    nulls: HashSet<Vec<String>>,
}

impl NullPropagation {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn error_path(node: &QueryPathNode<'_>) -> Vec<PathSegment> {
    let mut path: Vec<_> = std::iter::once(node)
        .chain(node.parents())
        .map(|node| match node.segment {
            QueryPathSegment::Name(name) => PathSegment::Field(name.to_owned()),
            QueryPathSegment::Index(index) => PathSegment::Index(index),
        })
        .collect();
    path.reverse();
    path
}

fn set_null(data: &mut Value, path: &[String]) {
    let Some((segment, rest)) = path.split_first() else {
        *data = Value::Null;
        return;
    };
    let child = match data {
        Value::Object(fields) => fields.get_mut(segment.as_str()),
        Value::List(items) => segment.parse::<usize>().ok().and_then(|index| items.get_mut(index)),
        // An ancestor is already null.
        _ => None,
    };
    if let Some(child) = child {
        set_null(child, rest);
    }
}

#[async_graphql::async_trait::async_trait]
impl Extension for NullPropagation {
    async fn execute(
        &self,
        ctx: &ExtensionContext<'_>,
        operation_name: Option<&str>,
        next: NextExecute<'_>,
    ) -> Response {
        let mut response = next.run(ctx, operation_name).await;
        let State { errors, nulls } = std::mem::take(&mut *self.state());

        response.errors.extend(errors);
        // Applied to the finished response because the engine merges the results of a field that is selected twice,
        // and that merge would drop a null from one of them.
        for path in &nulls {
            set_null(&mut response.data, path);
        }

        response
    }

    async fn resolve(
        &self,
        ctx: &ExtensionContext<'_>,
        info: ResolveInfo<'_>,
        next: NextResolve<'_>,
    ) -> ServerResult<Option<Value>> {
        let node = info.path_node;
        let non_null = info.return_type.ends_with('!');
        let name = info.return_type.strip_suffix('!').unwrap_or(info.return_type);
        let codec = self.shared.lighthouse.codec_for(&self.shared.document, name);
        let position = info.field.alias.as_ref().map_or(info.field.name.pos, |alias| alias.pos);
        let mut codec_failure = false;
        let outcome = match next.run(ctx, info).await {
            Ok(value) => {
                let converted = match (codec, value) {
                    (Some(codec), Some(domain)) if domain != Value::Null => {
                        (codec.serialize)(&super::value::to_json(domain)).map(Some)
                    }
                    (_, value) => Ok(value),
                };
                let converted = converted.and_then(|value| {
                    if codec.is_some() && non_null && value.as_ref().is_none_or(|value| value == &Value::Null) {
                        Err(crate::Error::internal(
                            "Scalar serializer returned null for a non-null field.",
                        ))
                    } else {
                        Ok(value)
                    }
                });
                converted.map_err(|error| {
                    codec_failure = true;
                    super::graphql_error(&self.shared, error, Some(*node)).into_server_error(position)
                })
            }
            Err(error) => Err(error),
        };

        let value = match outcome {
            Ok(value) => {
                if !self.failed.load(Ordering::Acquire) || !self.state().nulls.contains(&node.to_string_vec()) {
                    return Ok(value);
                }
                value
            }
            Err(mut error) => {
                if error.path.is_empty() {
                    error.path = error_path(node);
                }
                // The engine stops a list at the first item error and hands that error to the list.
                // Codec failures complete as ordinary null at this real leaf. Keep
                // the existing error/null owner so try_join_all can visit all leaves.
                if non_null && matches!(node.segment, QueryPathSegment::Index(_)) && !codec_failure {
                    return Err(error);
                }
                let mut state = self.state();
                state.errors.push(error);
                state.nulls.insert(node.to_string_vec());
                self.failed.store(true, Ordering::Release);
                None
            }
        };

        // This position is null. A non-null type passes the null on to its parent, which completes after it.
        if non_null {
            let mut parent = node.to_string_vec();
            parent.pop();
            self.state().nulls.insert(parent);
        }

        Ok(value)
    }
}
