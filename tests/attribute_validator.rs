//! Attribute-field validator controls through HTTP, including Laravel without the search feature.
#![cfg(feature = "laravel")]

use std::sync::{Arc, Mutex};

use laravel::config::database::ConnectionConfig;
use laravel::testing::prelude::*;
use laravel_lighthouse::{AssertsGraphQL, Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde_json::json;

#[laravel::test]
async fn attribute_validator_enforces_rules_and_preserves_plain_fields_over_http() {
    let visits = Arc::new(Mutex::new(Vec::new()));
    let validator_visits = Arc::clone(&visits);
    let provider = LighthouseServiceProvider::new(
        Lighthouse::new()
            .schema_sdl(
                r#"type Query { item: Item! @field(resolver: "Item") }
                type Item {
                    value(email: String = "default@example.com"): String @validator(class: "ValueRules")
                    plain: String!
                }"#,
            )
            .validator("ValueRules", move |input| {
                validator_visits.lock().unwrap().push(input["email"].clone());
                vec![("email".to_owned(), vec!["required".to_owned(), "email".to_owned()])]
            })
            .resolver("Item", |_| async {
                Ok(json!({"value": "stored", "plain": "unchanged"}))
            }),
    );
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_DEBUG", "false"),
            ("CACHE_STORE", "memory"),
            ("SESSION_DRIVER", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("BROADCAST_CONNECTION", "discard"),
            ("WORKFLOW_STORE", "memory"),
            ("FEATURE_STORE", "memory"),
            ("OTEL_SDK_DISABLED", "true"),
        ])
        .with_config(|config, _| {
            config.database.default = "attribute_validator".into();
            let mut connection = ConnectionConfig::new("sqlite::memory:");
            connection.max_connections = 1;
            config.database.add_connection("attribute_validator", connection);
        })
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .create();

    app.graphql(r#"{ item { alias: value(email: "valid@example.com") plain } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.item", json!({"alias": "stored", "plain": "unchanged"}));
    app.graphql("{ item { value plain } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.item", json!({"value": "stored", "plain": "unchanged"}));

    for query in [
        r#"{ item { alias: value(email: "invalid") plain } }"#,
        "{ item { alias: value(email: null) plain } }",
    ] {
        let response = app.graphql(query).await;
        response
            .assert_graphql_validation_keys(&["email"])
            .assert_json_path("data.item", json!({"alias": null, "plain": "unchanged"}));
        assert_eq!(response.json()["errors"][0]["path"], json!(["item", "alias"]));
    }

    assert_eq!(
        *visits.lock().unwrap(),
        vec![
            json!("valid@example.com"),
            json!("default@example.com"),
            json!("invalid"),
            json!(null)
        ]
    );
}
