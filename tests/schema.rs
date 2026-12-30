//! The provider, config section, route options, security limits, error formatting and the two console commands.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::testing::prelude::*;
use laravel_lighthouse::{
    AssertsGraphQL, Lighthouse, LighthouseConfig, LighthouseServiceProvider, MakesGraphQLRequests,
};
use serde_json::json;

#[laravel::test]
async fn the_config_section_has_lighthouse_defaults() {
    let app = common::configure().create();
    let config = app.config().section::<LighthouseConfig>().clone();

    assert_eq!(config.route_uri, "/graphql");
    assert_eq!(config.route_group, "none");
    assert!(config.route_enabled);
    assert!(config.transactional_mutations);
    assert!(config.batchload_relations);
    assert!(!config.disable_introspection);
    assert_eq!(config.endpoint(), "/graphql");

    let settings = config.settings(false, "testing");
    assert_eq!(settings.max_query_depth, None);
    assert_eq!(settings.pagination_default_count, None);
    assert!(settings.trim_strings);
}

#[laravel::test]
async fn print_schema_prints_the_client_schema_with_generated_types() {
    let app = common::app().await;

    let result = app.command("lighthouse:print-schema").await;
    result
        .assert_successful()
        .assert_output_contains("type UserPaginator")
        .assert_output_contains("type PaginatorInfo")
        .assert_output_contains("type UserConnection")
        .assert_output_contains("input QueryUsersOrderByOrderByClause")
        .assert_output_contains("enum QueryUsersOrderByColumn")
        .assert_output_contains("enum SortOrder")
        .assert_output_missing("@paginate");

    app.command("lighthouse:print-schema --sort").await.assert_successful();
    app.command("lighthouse:print-schema --json")
        .await
        .assert_successful()
        .assert_output_contains("\"__schema\"");
}

#[laravel::test]
async fn validate_schema_reports_valid_and_invalid_schemas() {
    let app = common::app().await;
    app.command("lighthouse:validate-schema")
        .await
        .assert_successful()
        .assert_error_output_contains("The defined schema is valid.");

    let broken = common::configure_with(LighthouseServiceProvider::new(
        Lighthouse::new().schema_sdl("type Query { users: [User!]! @all @async }"),
    ))
    .create();
    broken
        .command("lighthouse:validate-schema")
        .await
        .assert_failed()
        .assert_error_output_contains("@async");
}

#[laravel::test]
async fn validate_on_boot_stops_an_invalid_schema() {
    let app = common::configure_with(LighthouseServiceProvider::new(
        Lighthouse::new().schema_sdl("type Query { hello: String @field(resolver: \"Missing\") }"),
    ))
    .with_env("LIGHTHOUSE_VALIDATE_ON_BOOT", "true")
    .create();

    assert!(app.boot().await.is_err());
}

#[laravel::test]
async fn introspection_depth_and_complexity_limits() {
    let app = common::app_from(
        common::configure()
            .with_env("LIGHTHOUSE_SECURITY_DISABLE_INTROSPECTION", "true")
            .with_env("LIGHTHOUSE_SECURITY_MAX_QUERY_DEPTH", "3"),
    )
    .await;

    let response = app.graphql("{ __schema { queryType { name } } }").await;
    assert!(response.json()["data"]["__schema"].is_null(), "{}", response.json());

    app.graphql("{ user(id: 1) { posts { author { name } } } }")
        .await
        .assert_graphql_error_message("Query is nested too deep.");

    let app = common::app_from(common::configure().with_env("LIGHTHOUSE_SECURITY_MAX_QUERY_COMPLEXITY", "2")).await;
    app.graphql("{ user(id: 1) { id name email } }")
        .await
        .assert_graphql_error_message("Max query complexity should be 2 but got 4.");
}

#[laravel::test]
async fn route_uri_and_api_group_are_configurable() {
    let app = common::app_from(
        common::configure()
            .with_env("LIGHTHOUSE_ROUTE_URI", "/gql")
            .with_env("LIGHTHOUSE_ROUTE_GROUP", "api"),
    )
    .await;

    assert_eq!(app.graphql_endpoint(), "/api/gql");
    app.graphql("{ user(id: 1) { name } }")
        .await
        .assert_ok()
        .assert_json_path("data.user.name", "Taylor");
    app.post("/graphql")
        .json(json!({ "query": "{ __typename }" }))
        .await
        .assert_not_found();
}

#[laravel::test]
async fn internal_errors_are_hidden_unless_debug_is_on() {
    let provider = || {
        common::provider().configure(|lighthouse| {
            lighthouse.resolver("Ping", |_| async {
                Ok(laravel::db::default_connection()?
                    .transaction(async |_| Err(laravel::Error::msg("database exploded")))
                    .await?)
            })
        })
    };

    let app = common::app_from(common::configure_with(provider()).with_env("LIGHTHOUSE_DEBUG", "false")).await;
    let response = app.graphql("{ limited }").await;
    response.assert_graphql_error_message("Internal server error");
    assert!(response.json()["errors"][0]["extensions"]["debugMessage"].is_null());

    let app = common::app_from(common::configure_with(provider()).with_env("LIGHTHOUSE_DEBUG", "true")).await;
    app.graphql("{ limited }")
        .await
        .assert_graphql_error_message("Internal server error")
        .assert_json_path("errors.0.extensions.debugMessage", "database exploded");
}

#[laravel::test]
async fn client_errors_keep_their_message() {
    let app = common::app_from(common::configure_with(common::provider().configure(|lighthouse| {
        lighthouse.resolver("Ping", |_| async {
            Err(laravel_lighthouse::Error::client("Try again tomorrow."))
        })
    })))
    .await;

    app.graphql("{ limited }")
        .await
        .assert_graphql_error_message("Try again tomorrow.");
}
