use std::sync::Arc;

use ::laravel::container::Inject;
use ::laravel::http::{HeaderValue, Json, Request, Response, header};
use futures_util::future::BoxFuture;
use serde_json::Value;

use super::http::HttpOperations;
use super::source::LaravelSource;
use crate::datasource::{AuthUser, Context, DataSource, InjectionValues};
use crate::execution::GraphQL;

/// Reads the signed-in user of a request.
pub(crate) type UserResolver = for<'a> fn(&'a mut Request) -> BoxFuture<'a, ::laravel::Result<Option<AuthUser>>>;

/// The built schema and its data source, as a container singleton. Resolve it with `Inject<LighthouseServer>`.
#[derive(Clone)]
pub struct LighthouseServer {
    pub(crate) graphql: GraphQL,
    pub(crate) source: Arc<dyn DataSource>,
    pub(crate) user: Option<UserResolver>,
    prepared: Arc<std::sync::atomic::AtomicBool>,
}

impl std::fmt::Debug for LighthouseServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LighthouseServer").finish_non_exhaustive()
    }
}

impl LighthouseServer {
    pub(crate) fn new(graphql: GraphQL, source: LaravelSource, user: Option<UserResolver>) -> Self {
        Self {
            graphql,
            source: Arc::new(source),
            user,
            prepared: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// The executable schema.
    #[must_use]
    pub fn schema(&self) -> &GraphQL {
        &self.graphql
    }

    /// The request context: the data source, signed-in user, IP and frozen injection values.
    ///
    /// Trusted middleware or authentication may insert [`InjectionValues`] into the request extensions.
    /// They are captured after authentication, once for the HTTP request, including every operation in a batch.
    /// Client JSON extensions are not a source of trusted values.
    ///
    /// # Errors
    ///
    /// When reading the user fails.
    pub async fn context(&self, request: &mut Request) -> ::laravel::Result<Context> {
        // Learn the tables (timestamps, soft deletes) once, before any mutation opens a transaction.
        if !self.prepared.load(std::sync::atomic::Ordering::Acquire) {
            self.source
                .prepare(self.graphql.tables())
                .await
                .map_err(|error| ::laravel::Error::msg(error.to_string()))?;
            self.prepared.store(true, std::sync::atomic::Ordering::Release);
        }

        let user = match self.user {
            Some(resolve) => resolve(request).await?,
            None => None,
        };

        let mut context = Context::new(Arc::clone(&self.source))
            .with_spawner(Arc::new(|future| {
                ::laravel::task::spawn(future);
            }))
            .with_user(user)
            .with_ip(request.ip().to_string());
        // A transaction belongs to its current task. Check at execution time, since the
        // caller can open one after constructing the context.
        context.can_spawn = || matches!(::laravel::db::in_transaction(), Ok(false));
        // The context is new, so nothing is attached yet and `with_injection_values` could not fail here.
        context.injection_values = request.extension::<InjectionValues>().cloned();
        Ok(context)
    }

    /// Run a GraphQL request in the application's context.
    pub async fn execute(&self, request: impl Into<crate::Request>, context: Context) -> Value {
        self.graphql.execute_json(request, context).await
    }

    /// Resolve the endpoint's `Cache-Control` header before [`Self::execute`] takes the operation.
    ///
    /// This uses the original operation name, including an empty name. Batches and request
    /// errors have no cache header. Call this after editing an [`HttpOperation`](super::http::HttpOperation).
    /// For an edited executable request, use [`Self::cache_control_for_request`].
    #[must_use]
    pub fn cache_control(&self, operations: &HttpOperations) -> Option<HeaderValue> {
        let HttpOperations::Single(Ok(operation)) = operations else {
            return None;
        };

        self.cache_control_for_query(&operation.query, operation.operation_name.as_deref())
    }

    /// Resolve `Cache-Control` from the request that will actually be executed.
    /// Call this after changing its query or operation name and before passing it to [`Self::execute`].
    /// Converting [`HttpOperation`](super::http::HttpOperation) to [`crate::Request`] normalizes an
    /// explicitly empty operation name to `None`. To preserve the original HTTP cache policy for
    /// an unchanged operation, use [`Self::cache_control`] before converting it.
    #[must_use]
    pub fn cache_control_for_request(&self, request: &crate::Request) -> Option<HeaderValue> {
        self.cache_control_for_query(&request.query, request.operation_name.as_deref())
    }

    fn cache_control_for_query(&self, query: &str, operation_name: Option<&str>) -> Option<HeaderValue> {
        if !self.graphql.uses_cache_control() {
            return None;
        }

        let value = self.graphql.cache_control(query, operation_name)?;

        HeaderValue::try_from(value).ok()
    }

    /// Build a JSON response using a computed cache header or `None` to omit it.
    /// Omit the header when response changes add personalized data not covered by the query's policy.
    pub fn respond(&self, body: Value, cache_control: Option<HeaderValue>) -> Response {
        let mut response = Response::new(Json(body));

        if let Some(value) = cache_control {
            response.headers_mut().insert(header::CACHE_CONTROL, value);
        }

        response
    }
}

/// The GraphQL endpoint: `POST` with a JSON body (one operation or a batch array) or a multipart body with
/// uploads, or `GET` with `query`, `variables` and `operationName` in the query string.
///
/// The provider registers it at `LIGHTHOUSE_ROUTE_URI`. To mount it yourself, set `LIGHTHOUSE_ROUTE_ENABLED=false`
/// and add it to your routes, such as `route.post("/graphql", laravel_lighthouse::graphql)`.
///
/// # Errors
///
/// When the body cannot be read or the user cannot be loaded. GraphQL errors are part of a `200` response, as in
/// Lighthouse.
pub async fn graphql(server: Inject<LighthouseServer>, mut request: Request) -> ::laravel::Result<Response> {
    let context = server.context(&mut request).await?;
    let parsed = server.parse_request(&mut request).await?;
    let (context, operations) = parsed.into_parts(context);
    let cache_control = server.cache_control(&operations);

    let body = match operations {
        HttpOperations::Single(Ok(operation)) => server.execute(operation, context).await,
        HttpOperations::Single(Err(error)) => error,
        HttpOperations::Batch(operations) => {
            let mut responses = Vec::with_capacity(operations.len());

            for operation in operations {
                responses.push(match operation {
                    Ok(operation) => server.execute(operation, context.clone()).await,
                    Err(error) => error,
                });
            }

            Value::Array(responses)
        }
    };

    Ok(server.respond(body, cache_control))
}
