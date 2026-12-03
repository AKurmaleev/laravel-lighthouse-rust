//! Test helpers, the counterpart of Lighthouse's `MakesGraphQLRequests` trait.

use ::laravel::foundation::Application;
use ::laravel::testing::{MakesHttpRequests, TestRequest, TestResponse};
use serde_json::{Value, json};

use super::config::LighthouseConfig;

/// Send GraphQL requests to the application in tests.
///
/// ```ignore
/// use laravel_lighthouse::MakesGraphQLRequests;
///
/// app.graphql("{ users { id name } }")
///     .await
///     .assert_ok()
///     .assert_json_path("data.users.0.name", "Taylor");
/// ```
///
/// The request is a `POST` to the configured endpoint, and you can chain anything a test request has, such as
/// `.acting_as(&user)` or `.header(..)`, before awaiting it.
pub trait MakesGraphQLRequests {
    /// A request for a query or mutation.
    fn graphql(&self, query: &str) -> TestRequest;

    /// A request with variables.
    fn graphql_with(&self, query: &str, variables: Value) -> TestRequest;

    /// The configured endpoint, such as `/graphql`.
    fn graphql_endpoint(&self) -> String;
}

impl MakesGraphQLRequests for Application {
    fn graphql(&self, query: &str) -> TestRequest {
        self.post(self.graphql_endpoint()).json(json!({ "query": query }))
    }

    fn graphql_with(&self, query: &str, variables: Value) -> TestRequest {
        self.post(self.graphql_endpoint())
            .json(json!({ "query": query, "variables": variables }))
    }

    fn graphql_endpoint(&self) -> String {
        self.config().section::<LighthouseConfig>().endpoint()
    }
}

/// GraphQL assertions on a test response, like Lighthouse's `assertGraphQL*` helpers.
pub trait AssertsGraphQL {
    /// Assert that the response has no `errors`.
    fn assert_graphql_ok(&self) -> &Self;

    /// Assert that an error has exactly this message.
    fn assert_graphql_error_message(&self, message: &str) -> &Self;

    /// Assert the keys of `extensions.validation` of the first error, in any order.
    fn assert_graphql_validation_keys(&self, keys: &[&str]) -> &Self;

    /// Assert that the validation messages for `key` include `message`.
    fn assert_graphql_validation_error(&self, key: &str, message: &str) -> &Self;
}

fn errors(response: &TestResponse) -> Vec<Value> {
    response.json()["errors"].as_array().cloned().unwrap_or_default()
}

impl AssertsGraphQL for TestResponse {
    #[track_caller]
    fn assert_graphql_ok(&self) -> &Self {
        let errors = errors(self);
        assert!(errors.is_empty(), "expected no GraphQL errors, got {errors:#?}");
        self
    }

    #[track_caller]
    fn assert_graphql_error_message(&self, message: &str) -> &Self {
        let errors = errors(self);
        assert!(
            errors.iter().any(|error| error["message"] == message),
            "expected a GraphQL error with the message [{message}], got {errors:#?}"
        );
        self
    }

    #[track_caller]
    fn assert_graphql_validation_keys(&self, keys: &[&str]) -> &Self {
        let errors = errors(self);
        let validation = errors
            .iter()
            .find_map(|error| error["extensions"]["validation"].as_object().cloned())
            .unwrap_or_default();

        let mut actual: Vec<&str> = validation.keys().map(String::as_str).collect();
        let mut expected = keys.to_vec();
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(actual, expected, "unexpected validation keys in {errors:#?}");
        self
    }

    #[track_caller]
    fn assert_graphql_validation_error(&self, key: &str, message: &str) -> &Self {
        let errors = errors(self);
        let found = errors.iter().any(|error| {
            error["extensions"]["validation"][key]
                .as_array()
                .is_some_and(|messages| messages.iter().any(|candidate| candidate == message))
        });
        assert!(
            found,
            "expected the validation message [{message}] for [{key}], got {errors:#?}"
        );
        self
    }
}
