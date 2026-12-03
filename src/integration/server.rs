use std::sync::Arc;

use ::laravel::container::Inject;
use ::laravel::http::{Json, Method, Request};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::Value;

use super::source::LaravelSource;
use crate::datasource::{AuthUser, Context, DataSource};
use crate::execution::GraphQL;

/// Reads the signed-in user of a request.
pub(crate) type UserResolver = for<'a> fn(&'a Request) -> BoxFuture<'a, ::laravel::Result<Option<AuthUser>>>;

/// The built schema and its data source, as a container singleton. Resolve it with `Inject<LighthouseServer>`.
#[derive(Clone)]
pub struct LighthouseServer {
    pub(crate) graphql: GraphQL,
    pub(crate) source: Arc<dyn DataSource>,
    pub(crate) user: Option<UserResolver>,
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
        }
    }

    /// The executable schema.
    #[must_use]
    pub fn schema(&self) -> &GraphQL {
        &self.graphql
    }

    /// The request context for a request: the data source, the signed-in user and the client IP address.
    ///
    /// # Errors
    ///
    /// When reading the user fails.
    pub async fn context(&self, request: &Request) -> ::laravel::Result<Context> {
        let user = match self.user {
            Some(resolve) => resolve(request).await?,
            None => None,
        };

        Ok(Context::new(Arc::clone(&self.source))
            .with_spawner(Arc::new(|future| {
                ::laravel::task::spawn(future);
            }))
            .with_user(user)
            .with_ip(request.ip().to_string()))
    }

    /// Run a GraphQL request in the application's context, outside HTTP, such as from a job or a command.
    pub async fn execute(&self, request: impl Into<async_graphql::Request>, context: Context) -> Value {
        self.graphql.execute_json(request, context).await
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Operation {
    #[serde(default)]
    query: String,
    #[serde(default)]
    variables: Option<Value>,
    #[serde(default)]
    operation_name: Option<String>,
    #[serde(default)]
    extensions: Option<Value>,
}

impl Operation {
    fn into_request(self) -> async_graphql::Request {
        let mut request = async_graphql::Request::new(self.query);

        if let Some(Value::Object(variables)) = self.variables {
            request = request.variables(async_graphql::Variables::from_json(Value::Object(variables)));
        }
        if let Some(name) = self.operation_name.filter(|name| !name.is_empty()) {
            request = request.operation_name(name);
        }
        let _ = self.extensions;

        request
    }
}

#[derive(Debug, Deserialize)]
struct QueryParams {
    #[serde(default)]
    query: String,
    #[serde(default)]
    variables: Option<String>,
    #[serde(default, rename = "operationName")]
    operation_name: Option<String>,
}

fn error_body(message: &str) -> Value {
    serde_json::json!({ "errors": [{ "message": message, "extensions": { "category": "request" } }] })
}

/// The GraphQL endpoint: `POST` with a JSON body (one operation or a batch array), or `GET` with `query`,
/// `variables` and `operationName` in the query string.
///
/// The provider registers it at `LIGHTHOUSE_ROUTE_URI`. To mount it yourself, set `LIGHTHOUSE_ROUTE_ENABLED=false`
/// and add it to your routes, such as `route.post("/graphql", laravel_lighthouse::graphql)`.
///
/// # Errors
///
/// When the body cannot be read or the user cannot be loaded. GraphQL errors are part of a `200` response, as in
/// Lighthouse.
pub async fn graphql(server: Inject<LighthouseServer>, mut request: Request) -> ::laravel::Result<Json<Value>> {
    let context = server.context(&request).await?;

    if *request.method() == Method::GET {
        let query = request.uri().query().unwrap_or_default();
        let params: QueryParams = match serde_urlencoded::from_str(query) {
            Ok(params) => params,
            Err(_) => return Ok(Json(error_body("The query string could not be read."))),
        };
        let variables = match params.variables.as_deref().map(serde_json::from_str::<Value>) {
            Some(Ok(variables)) => Some(variables),
            Some(Err(_)) => return Ok(Json(error_body("The variables are not valid JSON."))),
            None => None,
        };
        let operation = Operation {
            query: params.query,
            variables,
            operation_name: params.operation_name,
            extensions: None,
        };

        return Ok(Json(server.execute(operation.into_request(), context).await));
    }

    request.load_input().await?;
    let body = request.content().map(|bytes| bytes.to_vec()).unwrap_or_default();

    let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
        return Ok(Json(error_body("The request body must be a JSON GraphQL operation.")));
    };

    match payload {
        Value::Array(operations) => {
            let mut responses = Vec::with_capacity(operations.len());
            for operation in operations {
                responses.push(match serde_json::from_value::<Operation>(operation) {
                    Ok(operation) => server.execute(operation.into_request(), context.clone()).await,
                    Err(_) => error_body("The batched operation is not a GraphQL operation."),
                });
            }
            Ok(Json(Value::Array(responses)))
        }
        other => match serde_json::from_value::<Operation>(other) {
            Ok(operation) => Ok(Json(server.execute(operation.into_request(), context).await)),
            Err(_) => Ok(Json(error_body("The request body must be a JSON GraphQL operation."))),
        },
    }
}
