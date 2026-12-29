//! Null propagation for failed fields.
//!
//! When a field fails, async-graphql records the error and leaves the field out of its parent object, and it adds no
//! path to an error that a resolver returned. The GraphQL specification asks for `null` at the nearest nullable
//! position instead. This extension sees every field and list item with its path and type, so it can do that.
//!
//! When that position is `data` itself, a mutation also has to stop: the engine would still run its later root fields
//! and keep what they write.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::empty::Completion;
use super::resolve::Shared;
use crate::engine::extensions::{Extension, ExtensionContext, ExtensionFactory, NextExecute, NextResolve, ResolveInfo};
use crate::engine::parser::types::ExecutableDocument;
use crate::engine::{PathSegment, QueryPathNode, QueryPathSegment, Response, ServerError, ServerResult, Value};
use crate::registry::ScalarCodec;

/// Creates the per-request [`NullPropagation`].
pub(super) struct NullPropagationFactory(pub(super) Arc<Shared>);

impl ExtensionFactory for NullPropagationFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(NullPropagation {
            shared: Arc::clone(&self.0),
            failed: AtomicBool::default(),
            state: Mutex::default(),
        })
    }
}

struct NullPropagation {
    shared: Arc<Shared>,
    /// Whether any field failed. Requests without failures never build a path.
    failed: AtomicBool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    errors: Vec<ServerError>,
    /// The path and message of each of `errors`. Every occurrence of a repeated field fails alike, and the response
    /// reports it once.
    reported: HashSet<(String, String)>,
    /// The response positions that must be null. The empty path is `data` itself.
    nulls: HashSet<Vec<String>>,
    /// The response keys of the root mutation fields that have started.
    mutations: HashSet<String>,
    /// Whether a required root mutation field failed. No other root field starts then.
    stopped: bool,
}

impl NullPropagation {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_null(&self, node: &QueryPathNode<'_>) -> bool {
        self.failed.load(Ordering::Acquire) && self.state().nulls.contains(&node.to_string_vec())
    }
}

/// Validate an already-coerced built-in `Int` result.
fn serialize_int(domain: Value) -> crate::Result<Value> {
    match domain {
        Value::Number(number) if number.as_i64().is_some_and(|value| i32::try_from(value).is_ok()) => {
            Ok(Value::Number(number))
        }
        Value::Null => Ok(Value::Null),
        _ => Err(crate::Error::internal("Int result is not a valid 32-bit integer.")),
    }
}

/// Serialize a completed custom scalar leaf. `null` never reaches the codec.
fn serialize(codec: &ScalarCodec, domain: Value, non_null: bool) -> crate::Result<Value> {
    if domain == Value::Null {
        return Ok(domain);
    }
    let value = crate::engine::value((codec.serialize)(&super::value::to_json(domain))?);
    if non_null && value == Value::Null {
        return Err(crate::Error::internal(
            "Scalar serializer returned null for a non-null field.",
        ));
    }
    Ok(value)
}

enum LeafSerializer<'a> {
    Codec(&'a ScalarCodec),
    Int,
}

impl LeafSerializer<'_> {
    fn serialize(&self, domain: Value, non_null: bool) -> crate::Result<Value> {
        match self {
            Self::Codec(codec) => serialize(codec, domain, non_null),
            Self::Int => serialize_int(domain),
        }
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

fn path_key(path: &[PathSegment]) -> String {
    let segments: Vec<_> = path
        .iter()
        .map(|segment| match segment {
            PathSegment::Field(name) => name.clone(),
            PathSegment::Index(index) => index.to_string(),
        })
        .collect();
    segments.join(".")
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

#[crate::engine::async_trait]
impl Extension for NullPropagation {
    async fn execute(
        &self,
        ctx: &ExtensionContext<'_>,
        operation_name: Option<&str>,
        next: NextExecute<'_>,
    ) -> Response {
        // The last step before the first resolver. Only a request that can repeat a field carries its document.
        if let Some(document) = ctx.data_opt::<ExecutableDocument>()
            && let Err(conflict) = super::merging::check(&self.shared.document, document, operation_name)
        {
            return Response::from_errors(vec![*conflict]);
        }

        let mut response = next.run(ctx, operation_name).await;
        // Without an error, the engine only leaves `data` out when no root field is selected.
        if response.data == Value::Null && response.errors.is_empty() {
            response.data = Value::Object(Default::default());
        }
        let State { errors, nulls, .. } = std::mem::take(&mut *self.state());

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

        // Only list items can have a marker. Stop before completion: it could report a spurious scalar error or run
        // child resolvers for a null object.
        if matches!(node.segment, QueryPathSegment::Index(_))
            && ctx
                .data_opt::<Completion>()
                .is_some_and(|completion| completion.contains_null_item(node))
        {
            if !info.return_type.ends_with('!') || node.parent.is_some_and(|parent| self.is_null(parent)) {
                return Ok(None);
            }
            let position = info.field.alias.as_ref().map_or(info.field.name.pos, |alias| alias.pos);
            let mut error = super::graphql_error(
                &self.shared,
                crate::Error::internal("non-null types require a return value"),
                Some(*node),
            )
            .into_server_error(position);
            error.path = error_path(node);
            return Err(error);
        }

        let non_null = info.return_type.ends_with('!');
        let return_type = info.return_type.trim_end_matches('!');
        let int_scalar = !info.is_for_introspection && return_type == "Int";
        // The engine runs these one after another, in the order of the operation.
        let root_mutation = node.parent.is_none() && info.parent_type == "Mutation";
        if root_mutation {
            let key = node.to_string();
            let mut state = self.state();
            if !state.stopped {
                state.mutations.insert(key);
            } else if !state.mutations.contains(&key) {
                // A later occurrence of a started key is the same field, which still completes its own selection.
                return Ok(None);
            }
        }

        let codec = self
            .shared
            .lighthouse
            .codec_for(&self.shared.document, return_type)
            .map(LeafSerializer::Codec)
            .or_else(|| int_scalar.then_some(LeafSerializer::Int))
            .map(|serializer| {
                (
                    serializer,
                    info.field.alias.as_ref().map_or(info.field.name.pos, |alias| alias.pos),
                )
            });

        let mut outcome = next.run(ctx, info).await;
        if let Ok(Some(value)) = &mut outcome
            && *value == Value::Null
            && ctx
                .data_opt::<Completion>()
                .is_some_and(|completion| completion.contains_empty_object(node))
        {
            *value = Value::Object(Default::default());
        }
        let mut codec_failed = false;
        if let Some((serializer, position)) = codec
            && let Ok(Some(domain)) = &mut outcome
        {
            match serializer.serialize(std::mem::take(domain), non_null) {
                Ok(serialized) => *domain = serialized,
                Err(error) => {
                    codec_failed = matches!(serializer, LeafSerializer::Codec(_));
                    let error = super::graphql_error(&self.shared, error, Some(*node));
                    outcome = Err(error.into_server_error(position));
                }
            }
        }

        let value = match outcome {
            Ok(value) => {
                if !self.is_null(node) {
                    return Ok(value);
                }
                value
            }
            Err(mut error) => {
                if error.path.is_empty() {
                    error.path = error_path(node);
                }
                // The engine stops a list at the first item error and hands that error to the list.
                // Record custom codec failures here instead so the remaining items still complete.
                if non_null && matches!(node.segment, QueryPathSegment::Index(_)) && !codec_failed {
                    return Err(error);
                }
                let mut state = self.state();
                if state.reported.insert((path_key(&error.path), error.message.clone())) {
                    state.errors.push(error);
                }
                state.nulls.insert(node.to_string_vec());
                self.failed.store(true, Ordering::Release);
                None
            }
        };

        // This position is null. A non-null type passes the null on to its parent, which completes after it.
        if non_null {
            let mut parent = node.to_string_vec();
            parent.pop();
            let mut state = self.state();
            // A required root field has just made `data` null.
            state.stopped |= root_mutation;
            state.nulls.insert(parent);
        }

        Ok(value)
    }
}
