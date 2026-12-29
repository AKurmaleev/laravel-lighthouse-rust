//! A single-use request that has passed GraphQL validation and Lighthouse field collection.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::{Preparation, collection, merging};
use crate::engine::extensions::{ExtensionContext, NextValidation};
use crate::engine::parser::types::ExecutableDocument;
use crate::engine::{ServerError, ServerResult, ValidationResult};
use crate::{Context, GraphQL, Request, ResponseError};

/// Only the first engine call carries this marker. It stops before resolving any field.
struct Capture(Arc<OnceLock<ValidationResult>>);

/// The engine owns its document during execution. Hand the checked document back to it exactly once,
/// together with the original validation result. Neither value can be supplied by an application.
struct Validated {
    document: Mutex<Option<ExecutableDocument>>,
    result: ValidationResult,
}

/// Parsing, recursive depth and directive limits already ran on the original document. Generated
/// fragments implement collection and must not count towards those limits.
pub(super) fn take_document(context: &ExtensionContext<'_>) -> Option<ServerResult<ExecutableDocument>> {
    let checked = context.data_opt::<Validated>()?;
    let document = checked.document.lock().unwrap_or_else(PoisonError::into_inner).take();
    Some(document.ok_or_else(|| ServerError::new("Prepared request already consumed.", None)))
}

pub(super) async fn validation(
    context: &ExtensionContext<'_>,
    next: NextValidation<'_>,
) -> Result<ValidationResult, Vec<ServerError>> {
    if let Some(checked) = context.data_opt::<Validated>() {
        return Ok(checked.result);
    }
    let result = next.run(context).await?;
    if let Some(Capture(captured)) = context.data_opt::<Capture>() {
        captured.set(result).map_err(|_| {
            vec![ServerError::new(
                "Prepared request validation was captured more than once.",
                None,
            )]
        })?;
    }
    Ok(result)
}

pub(super) fn stop_execution(context: &ExtensionContext<'_>) -> bool {
    context.data_opt::<Capture>().is_some()
}

/// A request that is ready to execute once.
///
/// The request and context are private and consumed by [`Self::execute`], so the cached validation result cannot be
/// paired with another request or executed twice.
///
/// ```compile_fail,E0382
/// async fn twice(prepared: laravel_lighthouse::PreparedRequest<'_>) {
///     let _first = prepared.execute().await;
///     let _second = prepared.execute().await;
/// }
/// ```
#[must_use = "preparation alone does not execute the request"]
pub struct PreparedRequest<'a> {
    graphql: &'a GraphQL,
    /// Only lifecycle callbacks need a copy of the public, unmodified request.
    original: Option<Request>,
    operation: crate::engine::Request,
    context: Context,
}

impl GraphQL {
    /// Validate and prepare a request without running its resolvers or execution lifecycle hooks.
    ///
    /// A successful value can be executed once with [`PreparedRequest::execute`]. Dropping it runs no lifecycle
    /// callbacks. Custom scalar validators and complexity functions can run during preparation.
    ///
    /// # Errors
    ///
    /// Returns request errors before execution starts. Field authorization, input rules and resolvers
    /// run during execution and can still fail.
    pub async fn prepare(
        &self,
        request: impl Into<Request>,
        context: Context,
    ) -> Result<PreparedRequest<'_>, Vec<ResponseError>> {
        let request = request.into();
        let original = (!self.shared.lighthouse.lifecycle.is_empty()).then(|| request.clone());
        let operation = self.prepare_request(crate::engine::request(request)).await?;

        Ok(PreparedRequest {
            graphql: self,
            original,
            operation,
            context,
        })
    }
}

impl PreparedRequest<'_> {
    /// Execute this validated request. The value is consumed, so it cannot be run twice.
    pub async fn execute(self) -> crate::request::Response {
        if let Some(original) = self.original {
            Box::pin(self.graphql.execute_with_hooks(original, self.operation, self.context)).await
        } else {
            crate::engine::response(Box::pin(self.graphql.run_request(self.operation, self.context)).await)
        }
    }
}

impl GraphQL {
    pub(super) async fn prepare_request(
        &self,
        mut request: crate::engine::Request,
    ) -> Result<crate::engine::Request, Vec<ResponseError>> {
        let result = match self.preflight(&mut request) {
            Ok(preparation) => self.prepare_operation(request, preparation).await,
            Err(errors) => Err(errors),
        };
        result.map_err(|errors| errors.into_iter().map(crate::engine::response_error).collect())
    }

    /// Validate the request without running resolvers, then collect its active field selection.
    pub(super) async fn prepare_operation(
        &self,
        mut request: crate::engine::Request,
        mut preparation: Preparation,
    ) -> Result<crate::engine::Request, Vec<ServerError>> {
        let captured = Arc::new(OnceLock::new());
        let mut document = request.parsed_query().map_err(|error| vec![error])?.clone();
        let variables = if preparation.scoped_variables {
            // Variable arguments were checked in their operation's scope. Keep their values
            // for execution only, so document validation cannot leak them into other fragments.
            std::mem::take(&mut request.variables)
        } else {
            request.variables.clone()
        };
        let mut execution = crate::engine::Request::new(request.query.clone()).variables(variables);
        execution.operation_name = request.operation_name.clone();
        execution.extensions = request.extensions.clone();
        execution.introspection_mode = request.introspection_mode;
        execution.data = std::mem::take(&mut request.data);
        execution.uploads = std::mem::take(&mut request.uploads);
        let mut response = Box::pin(self.schema.execute(request.data(Capture(Arc::clone(&captured))))).await;
        if !response.errors.is_empty() {
            // Merging requires known fields and acyclic fragments. Variable positions are independent.
            response.errors.extend(preparation.errors);
            return Err(response.errors);
        }
        let validation = captured.get().copied().ok_or_else(|| {
            vec![ServerError::new(
                "Prepared request validation did not produce a result.",
                None,
            )]
        })?;

        let budget = merging::Budget::new(collection::MAX_COLLECTION_WORK);
        let check = |name: Option<&str>| merging::check(&self.shared.document, &document, name, None, &budget);
        for name in preparation.check_only {
            if let Err(error) = check(name.as_deref()) {
                if budget.exceeded() {
                    return Err(vec![*error]);
                }
                preparation.errors.push(*error);
            }
        }
        if !preparation.errors.is_empty() || !preparation.variable_errors.is_empty() {
            // Collection normally checks the selected operation. We won't build a plan on this path.
            if preparation.collect
                && let Err(error) = check(execution.operation_name.as_deref())
            {
                if budget.exceeded() {
                    return Err(vec![*error]);
                }
                preparation.errors.push(*error);
            }
            // A conflict in a shared fragment can be reached from several operations.
            preparation.errors.sort_by(|a, b| a.locations.cmp(&b.locations));
            preparation.errors.dedup();
            return Err(if preparation.errors.is_empty() {
                preparation.variable_errors
            } else {
                preparation.errors
            });
        }
        if preparation.collect {
            let plan = collection::Collected::new(
                &self.shared.document,
                &mut document,
                execution.operation_name.as_deref(),
                &execution.variables,
                &budget,
            )
            .map_err(|error| vec![*error])?;
            execution.data.insert(plan);
        }
        Ok(execution.data(Validated {
            document: Mutex::new(Some(document)),
            result: validation,
        }))
    }
}

pub(super) fn is_prepared(request: &crate::engine::Request) -> bool {
    request.data.contains_key(&std::any::TypeId::of::<Validated>())
}
