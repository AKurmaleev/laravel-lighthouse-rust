//! Tables of cases and the comparison of a response with the expected one.

use std::sync::Arc;

use laravel_lighthouse::{Context, Request, Variables};
use serde_json::{Value, json};

use crate::fixture::{Events, NoData, graphql};

pub struct Case {
    name: &'static str,
    request: Request,
    expected: Value,
    resolved: Option<Vec<&'static str>>,
    events: Option<Vec<&'static str>>,
    without_data: bool,
    known_failure: Option<&'static str>,
}

/// A request and its whole expected response.
///
/// `expected` is a response body, compared by [`difference`]. Use [`request_error`] for a request that must fail
/// before execution. Pass `Value::Null` for no variables.
pub fn case(name: &'static str, query: &str, variables: Value, operation_name: Option<&str>, expected: Value) -> Case {
    let mut request = Request::new(query).variables(Variables::from_json(variables));
    request.operation_name = operation_name.map(str::to_owned);
    Case {
        name,
        request,
        expected,
        resolved: None,
        events: None,
        without_data: false,
        known_failure: None,
    }
}

/// A case without variables and operation name, for a request that returns data and no errors.
pub fn data(name: &'static str, query: &str, data: Value) -> Case {
    case(name, query, Value::Null, None, json!({ "data": data }))
}

/// The expected response of a request that fails before execution: no data, and errors without a path.
pub fn request_error() -> Value {
    json!({ "errors": [{}] })
}

impl Case {
    /// The fields whose resolver runs, in any order. A field is listed once per call.
    pub fn resolves(mut self, fields: &[&'static str]) -> Self {
        self.resolved = Some(fields.to_vec());
        self
    }

    /// The exact order in which resolvers start and end.
    pub fn runs(mut self, events: &[&'static str]) -> Self {
        self.events = Some(events.to_vec());
        self
    }

    /// The response has no `data` entry at all. Without this, a rejected request may also answer `null`.
    pub fn without_data(mut self) -> Self {
        self.without_data = true;
        self
    }

    /// The current engine does not pass this case. The expectation stays what the specification asks for, and the
    /// test fails as soon as the case passes, so that the mark gets removed.
    pub fn known_failure(mut self, reason: &'static str) -> Self {
        self.known_failure = Some(reason);
        self
    }

    async fn check(&self) -> Result<(), String> {
        let events = Events::default();
        let response = graphql(&events)
            .execute_json(self.request.clone(), Context::new(Arc::new(NoData)))
            .await;

        difference(&self.expected, &response).map_err(|reason| format!("{reason}\n    response: {response}"))?;

        if self.without_data && response.get("data").is_some() {
            return Err(format!("the response has a data entry\n    response: {response}"));
        }
        let mut started = events.started();
        if self.expected.get("data").is_none() && !started.is_empty() {
            return Err(format!("a rejected request ran {started:?}"));
        }
        if let Some(resolved) = &self.resolved {
            let mut resolved = resolved.clone();
            resolved.sort_unstable();
            started.sort_unstable();
            if started != resolved {
                return Err(format!("resolved {started:?} instead of {resolved:?}"));
            }
        }
        if let Some(expected) = &self.events
            && events.all() != *expected
        {
            return Err(format!("ran {:?} instead of {expected:?}", events.all()));
        }
        Ok(())
    }
}

/// Run every case and report all that do not behave as expected.
pub async fn run(cases: impl IntoIterator<Item = Case>) {
    let mut problems = Vec::new();
    for case in cases {
        match (case.check().await, case.known_failure) {
            (Ok(()), None) => {}
            (Err(problem), None) => problems.push(format!("{}: {problem}", case.name)),
            (Ok(()), Some(reason)) => problems.push(format!(
                "{}: passes now, remove its known_failure mark ({reason})",
                case.name
            )),
            // Shown with `--nocapture`.
            (Err(problem), Some(reason)) => println!("known failure, {reason}\n  {}: {problem}", case.name),
        }
    }
    assert!(problems.is_empty(), "\n{}\n", problems.join("\n"));
}

/// Why a response differs from the expected one.
///
/// - `data` must be equal, including the order of the response keys. `1` and `1.0` are the same number.
/// - `errors` must hold the same paths in any order, because the specification gives errors no order. A path comes
///   with `locations`. The specification leaves the wording of messages open, so `message` must only be present. An
///   expected error may name `message`, `locations` or `extensions` when the resolver or the query fixes them.
/// - Without expected `data` the request must fail before execution: at least one error, none with a path. `data` may
///   be `null` here, and [`Case::without_data`] checks that it is absent.
/// - `extensions` must be equal when expected and are ignored otherwise.
fn difference(expected: &Value, actual: &Value) -> Result<(), String> {
    let response = actual.as_object().ok_or("the response is not a map")?;
    // 7.1: the response has no other entries.
    if let Some(key) = response
        .keys()
        .find(|key| !["data", "errors", "extensions"].contains(&key.as_str()))
    {
        return Err(format!("unexpected entry {key}"));
    }
    if let Some(extensions) = expected.get("extensions")
        && response.get("extensions") != Some(extensions)
    {
        return Err(format!("expected the extensions {extensions}"));
    }

    let errors = match response.get("errors") {
        None => Vec::new(),
        // 7.1.2: `errors` is left out when there are none.
        Some(Value::Array(errors)) if !errors.is_empty() => errors.iter().collect(),
        Some(_) => return Err("errors is not a non-empty list".into()),
    };
    if errors
        .iter()
        .any(|error| error["message"].as_str().is_none_or(str::is_empty))
    {
        return Err("an error has no message".into());
    }

    let Some(data) = expected.get("data") else {
        if response.get("data").is_some_and(|data| !data.is_null()) {
            return Err("expected no data".into());
        }
        if errors.is_empty() || errors.iter().any(|error| error.get("path").is_some()) {
            return Err("expected errors without a path".into());
        }
        return Ok(());
    };
    if !response.get("data").is_some_and(|actual| same(data, actual)) {
        return Err(format!("expected the data {data}"));
    }
    same_errors(expected["errors"].as_array().map_or(&[], Vec::as_slice), errors)
}

fn same_errors(expected: &[Value], mut actual: Vec<&Value>) -> Result<(), String> {
    for error in expected {
        let members = error.as_object().expect("an expected error is a map");
        let position = actual
            .iter()
            .position(|actual| members.iter().all(|(name, value)| actual.get(name) == Some(value)))
            .ok_or_else(|| format!("expected the error {error}"))?;
        let found = actual.remove(position);
        // 7.1.2: lines and columns are positive.
        let located = found["locations"].as_array().is_some_and(|locations| {
            !locations.is_empty()
                && locations
                    .iter()
                    .all(|at| at["line"].as_u64() > Some(0) && at["column"].as_u64() > Some(0))
        });
        if !located {
            return Err(format!("the error {found} has no locations"));
        }
    }
    match actual.first() {
        Some(error) => Err(format!("unexpected error {error}")),
        None => Ok(()),
    }
}

/// Equality that respects the order of keys, which `serde_json` ignores.
fn same(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            expected.len() == actual.len()
                && expected
                    .iter()
                    .zip(actual)
                    .all(|((name, value), (actual_name, actual))| name == actual_name && same(value, actual))
        }
        (Value::Array(expected), Value::Array(actual)) => {
            expected.len() == actual.len() && expected.iter().zip(actual).all(|(value, actual)| same(value, actual))
        }
        (Value::Number(expected), Value::Number(actual)) => expected == actual || expected.as_f64() == actual.as_f64(),
        _ => expected == actual,
    }
}

/// The comparison itself must notice what the cases rely on.
#[test]
fn the_comparison_sees_order_paths_and_rejections() {
    let failed = json!({ "message": "x", "path": ["a"], "locations": [{ "line": 1, "column": 1 }] });
    for (expected, actual, equal) in [
        (
            json!({ "data": { "a": 1, "b": 2 } }),
            json!({ "data": { "a": 1.0, "b": 2 } }),
            true,
        ),
        (
            json!({ "data": { "a": 1, "b": 2 } }),
            json!({ "data": { "b": 2, "a": 1 } }),
            false,
        ),
        (
            json!({ "data": { "a": null } }),
            json!({ "data": { "a": null }, "errors": [failed] }),
            false,
        ),
        (
            json!({ "data": null, "errors": [{ "path": ["a"] }] }),
            json!({ "data": null, "errors": [failed] }),
            true,
        ),
        (
            json!({ "data": null, "errors": [{ "path": ["b"] }] }),
            json!({ "data": null, "errors": [failed] }),
            false,
        ),
        (json!({ "data": null }), json!({ "data": null, "errors": [] }), false),
        (
            request_error(),
            json!({ "data": null, "errors": [{ "message": "x" }] }),
            true,
        ),
        (request_error(), json!({ "data": null, "errors": [failed] }), false),
        (
            request_error(),
            json!({ "data": {}, "errors": [{ "message": "x" }] }),
            false,
        ),
    ] {
        assert_eq!(difference(&expected, &actual).is_ok(), equal, "{expected} {actual}");
    }
}

#[tokio::test]
#[should_panic(expected = "passes now")]
async fn a_known_failure_that_passes_is_reported() {
    run([data("one", "{ one }", json!({ "one": 1 })).known_failure("none")]).await;
}
