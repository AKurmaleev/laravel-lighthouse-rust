//! The HTTP transport shared by the default endpoint and application routes.

use std::any::Any;
use std::sync::Arc;

use ::laravel::http::{Method, Request, UploadedFile};
use serde::Deserialize;
use serde_json::Value;

use super::LighthouseServer;
use crate::Context;

const INVALID_BODY: &str = "The request body must be a JSON GraphQL operation.";

/// The operations and files from one HTTP request. Created by [`LighthouseServer::parse_request`].
pub struct ParsedHttpRequest {
    operations: HttpOperations,
    uploads: Option<Vec<Arc<dyn Any + Send + Sync>>>,
}

impl ParsedHttpRequest {
    fn single(operation: Result<HttpOperation, Value>) -> Self {
        Self {
            operations: HttpOperations::Single(operation),
            uploads: None,
        }
    }

    /// Bind multipart files to this request's context before wrapping its data source.
    ///
    /// Multipart replaces the upload list once the form and its `operations` JSON have been read.
    /// GET, JSON bodies and failures to decode the multipart form or `operations` leave the context unchanged.
    #[must_use]
    pub fn into_parts(self, context: Context) -> (Context, HttpOperations) {
        let context = match self.uploads {
            Some(files) => context.with_uploads(files),
            None => context,
        };

        (context, self.operations)
    }
}

/// A GraphQL request retains its HTTP shape even for an empty or one-element batch.
/// Each `Err` is a request error body that can be returned without running a resolver.
#[derive(Debug)]
pub enum HttpOperations {
    /// A single operation or a failure to decode the request.
    Single(Result<HttpOperation, Value>),
    /// Batch members in client order, including any malformed entries.
    Batch(HttpBatch),
}

/// Decode operations from their JSON values in client order as the batch is iterated.
/// The remaining length includes malformed entries.
#[derive(Debug)]
pub struct HttpBatch(std::vec::IntoIter<Value>);

impl Iterator for HttpBatch {
    type Item = Result<HttpOperation, Value>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|item| {
            serde_json::from_value(item).map_err(|_| error_body("The batched operation is not a GraphQL operation."))
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl ExactSizeIterator for HttpBatch {}

impl HttpOperations {
    fn from_payload(payload: Value) -> Self {
        match payload {
            Value::Array(items) => Self::Batch(HttpBatch(items.into_iter())),
            item => Self::Single(serde_json::from_value(item).map_err(|_| error_body(INVALID_BODY))),
        }
    }
}

/// One parsed GraphQL operation. Pass it directly to [`LighthouseServer::execute`] or convert it
/// to a [`crate::Request`] to edit the executable request.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpOperation {
    /// The GraphQL query text.
    #[serde(default)]
    pub query: String,
    /// Raw variables. Only an object contributes values to the executable request.
    #[serde(default)]
    pub variables: Option<Value>,
    /// The optional operation name, kept as provided.
    #[serde(default)]
    pub operation_name: Option<String>,
    #[serde(default, rename = "extensions")]
    _extensions: Option<serde::de::IgnoredAny>,
}

impl HttpOperation {
    fn from_query(query: &str) -> Result<Self, Value> {
        let params: QueryParams =
            serde_urlencoded::from_str(query).map_err(|_| error_body("The query string could not be read."))?;
        let variables = params
            .variables
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| error_body("The variables are not valid JSON."))?;

        Ok(Self {
            query: params.query,
            variables,
            operation_name: params.operation_name,
            _extensions: None,
        })
    }
}

impl From<HttpOperation> for crate::Request {
    fn from(operation: HttpOperation) -> Self {
        let mut request = Self::new(operation.query);

        if let Some(Value::Object(variables)) = operation.variables {
            request = request.variables(variables.into());
        }
        if let Some(name) = operation.operation_name.filter(|name| !name.is_empty()) {
            request = request.operation_name(name);
        }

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

/// The multipart form fields and up to ten files numbered 0 through 9.
#[::laravel::input]
#[validate(anyone)]
struct Multipart {
    operations: String,
    map: Option<String>,
    #[serde(rename = "0")]
    f0: Option<UploadedFile>,
    #[serde(rename = "1")]
    f1: Option<UploadedFile>,
    #[serde(rename = "2")]
    f2: Option<UploadedFile>,
    #[serde(rename = "3")]
    f3: Option<UploadedFile>,
    #[serde(rename = "4")]
    f4: Option<UploadedFile>,
    #[serde(rename = "5")]
    f5: Option<UploadedFile>,
    #[serde(rename = "6")]
    f6: Option<UploadedFile>,
    #[serde(rename = "7")]
    f7: Option<UploadedFile>,
    #[serde(rename = "8")]
    f8: Option<UploadedFile>,
    #[serde(rename = "9")]
    f9: Option<UploadedFile>,
}

impl Multipart {
    fn parse(self) -> ParsedHttpRequest {
        let Ok(mut payload) = serde_json::from_str(&self.operations) else {
            return ParsedHttpRequest::single(Err(error_body("The operations field must be JSON.")));
        };
        let map: serde_json::Map<String, Value> = self
            .map
            .as_deref()
            .and_then(|map| serde_json::from_str(map).ok())
            .unwrap_or_default();
        let fields = [
            self.f0, self.f1, self.f2, self.f3, self.f4, self.f5, self.f6, self.f7, self.f8, self.f9,
        ];
        let mut uploads = Vec::new();

        for (number, file) in fields.into_iter().enumerate() {
            let Some(file) = file else { continue };
            // A part number selects a map entry. Its position among present files selects the upload.
            let index = uploads.len();
            uploads.push(Arc::new(file) as Arc<dyn Any + Send + Sync>);

            let Some(paths) = map.get(&number.to_string()).and_then(Value::as_array) else {
                continue;
            };
            for path in paths.iter().filter_map(Value::as_str) {
                if let Some(target) = path_mut(&mut payload, path) {
                    *target = serde_json::json!({ crate::execution_upload_key(): index });
                }
            }
        }

        ParsedHttpRequest {
            operations: HttpOperations::from_payload(payload),
            uploads: Some(uploads),
        }
    }
}

/// Follow a multipart path through objects and lists, for example `1.variables.files.0`.
fn path_mut<'a>(value: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(value, |current, segment| match current {
        Value::Object(object) => object.get_mut(segment),
        Value::Array(items) => segment
            .parse::<usize>()
            .ok()
            .and_then(|position| items.get_mut(position)),
        _ => None,
    })
}

impl LighthouseServer {
    /// Read GET parameters or a JSON or multipart body without resolving a user or executing GraphQL.
    ///
    /// The result owns its data. A custom route may call [`Self::context`] before or after this step.
    /// Apply any checks that should precede reading the body before calling this method.
    /// Use [`ParsedHttpRequest::into_parts`] to attach files and inspect the operations.
    ///
    /// # Errors
    ///
    /// Returns a Laravel error if reading the body fails. Malformed input is represented in
    /// [`HttpOperations`] so a bad batch entry does not prevent other entries from running.
    pub async fn parse_request(&self, request: &mut Request) -> ::laravel::Result<ParsedHttpRequest> {
        if *request.method() == Method::GET {
            let query = request.uri().query().unwrap_or_default();
            return Ok(ParsedHttpRequest::single(HttpOperation::from_query(query)));
        }

        request.load_input().await?;

        if let Some(bytes) = request.content() {
            return Ok(match serde_json::from_slice(bytes) {
                Ok(payload) => ParsedHttpRequest {
                    operations: HttpOperations::from_payload(payload),
                    uploads: None,
                },
                Err(_) => ParsedHttpRequest::single(Err(error_body(INVALID_BODY))),
            });
        }

        Ok(match request.validate::<Multipart>().await {
            Ok(multipart) => multipart.parse(),
            Err(_) => ParsedHttpRequest::single(Err(error_body("The multipart request could not be read."))),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::HttpOperations;
    use serde_json::json;

    #[test]
    fn batch_length_counts_the_remaining_entries_including_errors() {
        let payload = json!([{"query": "{ first }"}, "invalid", {"query": "{ last }"}]);
        let HttpOperations::Batch(mut batch) = HttpOperations::from_payload(payload) else {
            panic!("expected a batch");
        };

        assert_eq!(batch.len(), 3);
        assert_eq!(batch.next().unwrap().unwrap().query, "{ first }");
        assert_eq!(batch.len(), 2);
        assert_eq!(
            batch.next().unwrap().unwrap_err()["errors"][0]["extensions"]["category"],
            "request"
        );
        assert_eq!(batch.len(), 1);
        assert_eq!(batch.next().unwrap().unwrap().query, "{ last }");
        assert_eq!(batch.len(), 0);
        assert!(batch.next().is_none());
    }
}
