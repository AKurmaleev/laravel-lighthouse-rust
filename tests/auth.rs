//! @auth, @guard, @can with gates and typed policies, and @throttle through the framework's rate limiter.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::testing::prelude::*;
use laravel_lighthouse::{AssertsGraphQL, MakesGraphQLRequests};
use serde_json::Value;

#[laravel::test]
async fn auth_returns_the_signed_in_user_without_hidden_fields() {
    let app = common::app().await;

    app.graphql("{ me { id name } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.me", Value::Null);

    let user = common::user(&app, 1).await;
    app.graphql("{ me { id name posts { id } } }")
        .acting_as(&user)
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.me",
            json!({ "id": "1", "name": "Taylor", "posts": [{ "id": "1" }, { "id": "2" }] }),
        );
}

#[laravel::test]
async fn guard_rejects_guests_per_field() {
    let app = common::app().await;

    // A guest still gets the other fields, like Lighthouse's per-field guards.
    let response = app.graphql(r#"{ secret hello(name: "guest") }"#).await;
    response
        .assert_ok()
        .assert_graphql_error_message("Unauthenticated.")
        .assert_json_path("data.hello", "Hello, guest!")
        .assert_json_path("errors.0.path", json!(["secret"]))
        .assert_json_path("data.secret", Value::Null);

    let user = common::user(&app, 2).await;
    app.graphql("{ secret }")
        .acting_as(&user)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.secret", "s3cret");
}

#[laravel::test]
async fn can_checks_gates_without_a_model() {
    let app = common::app().await;

    app.graphql("{ adminOnly }")
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    let taylor = common::user(&app, 1).await;
    app.graphql("{ adminOnly }")
        .acting_as(&taylor)
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    let admin = common::user(&app, 3).await;
    app.graphql("{ adminOnly }")
        .acting_as(&admin)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.adminOnly", "pong");
}

#[laravel::test]
async fn can_with_find_loads_typed_models_for_policies() {
    let app = common::app().await;

    app.graphql("{ viewPost(id: 1) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.viewPost.id", "1");
    app.graphql("{ viewPost(id: 2) { id } }")
        .await
        .assert_graphql_error_message("This action is unauthorized.");
    app.graphql("{ viewPost(id: 99) { id } }")
        .await
        .assert_graphql_error_message("No query results for model [Post] 99");

    let abigail = common::user(&app, 2).await;
    app.graphql(r#"mutation { updatePost(id: 1, title: "Mine now") { id } }"#)
        .acting_as(&abigail)
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    let taylor = common::user(&app, 1).await;
    app.graphql(r#"mutation { updatePost(id: 1, title: "Edited") { id title } }"#)
        .acting_as(&taylor)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.updatePost", json!({ "id": "1", "title": "Edited" }));

    app.graphql("mutation { publishPost(id: 2) { id } }")
        .acting_as(&taylor)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.publishPost.id", "2");
}

#[laravel::test]
async fn throttle_limits_attempts_per_client() {
    let app = common::app().await;

    for _ in 0..2 {
        app.graphql("{ limited }")
            .await
            .assert_graphql_ok()
            .assert_json_path("data.limited", "pong");
    }

    app.graphql("{ limited }")
        .await
        .assert_graphql_error_message("Rate limit for Query.limited exceeded. Try again later.");
}

#[laravel::test]
async fn can_with_resolved_query_and_root_checks() {
    let app = common::app().await;

    app.graphql("{ resolvedPost(id: 3) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.resolvedPost.id", "3");
    app.graphql("{ resolvedPost(id: 4) { id } }")
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    app.graphql("{ queriedPosts(status: PUBLISHED) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.queriedPosts", json!([{ "id": "1" }, { "id": "3" }]));
    app.graphql("{ queriedPosts { id } }")
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    let taylor = common::user(&app, 1).await;
    let response = app
        .graphql("{ allUsers(ids: [1, 2]) { posts { id draftTitle } } }")
        .acting_as(&taylor)
        .await;
    response
        .assert_ok()
        .assert_json_path("data.allUsers.1.posts.0.draftTitle", "Rust tips")
        .assert_json_path("data.allUsers.0.posts.0.draftTitle", Value::Null)
        .assert_graphql_error_message("This action is unauthorized.");
}

#[laravel::test]
async fn can_family_directives_and_actions() {
    let app = common::app().await;

    app.graphql("{ findPost(id: 1) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.findPost.id", "1");
    // EXCEPTION_NOT_AUTHORIZED hides that the post does not exist.
    app.graphql("{ findPost(id: 99) { id } }")
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    app.graphql("{ canQueryPosts(status: PUBLISHED) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.canQueryPosts", json!([{ "id": "1" }, { "id": "3" }]));
    app.graphql("{ canResolvedPost(id: 2) { id } }")
        .await
        .assert_graphql_error_message("This action is unauthorized.");

    let admin = common::user(&app, 3).await;
    app.graphql("{ canModelOnly }")
        .acting_as(&admin)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.canModelOnly", "pong");

    // RETURN_VALUE replaces the field for users who may not see it, without an error.
    let taylor = common::user(&app, 1).await;
    app.graphql("{ allUsers(ids: [1, 2]) { posts { ownerTitle } } }")
        .acting_as(&taylor)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.allUsers.0.posts.0.ownerTitle", "hidden")
        .assert_json_path("data.allUsers.1.posts.0.ownerTitle", "Rust tips");
}

#[laravel::test]
async fn request_guard_can_attach_credentials_to_the_original_request() {
    use laravel::http::Request;
    use laravel_lighthouse::LighthouseServer;

    struct TokenGuard;

    impl laravel::auth::RequestGuard for TokenGuard {
        type User = common::User;

        async fn user(&self, request: &mut Request) -> laravel::Result<Option<Self::User>> {
            let user = common::User::find(1).await?.unwrap();
            request.extensions_mut().insert(user.id);
            Ok(Some(user))
        }
    }

    let builder = common::configure_with(common::provider().auth_via::<TokenGuard>()).with_services(|services| {
        services.instance(TokenGuard);
    });
    let app = common::app_from(builder).await;

    app.scope(async || {
        let server = laravel::resolve::<LighthouseServer>().await?;
        let mut request = Request::from_http(laravel::axum::http::Request::new(laravel::axum::body::Body::empty()));
        let context = server.context(&mut request).await?;

        assert_eq!(request.extension::<i64>(), Some(&1));
        assert_eq!(server.execute("{ me { id } }", context).await["data"]["me"]["id"], "1");
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}

#[laravel::test]
async fn request_injection_values_are_captured_after_authentication_and_outlive_request_changes() {
    use laravel::http::Request;
    use laravel_lighthouse::{InjectionValues, LighthouseServer, LighthouseServiceProvider};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct ProjectionGuard(Arc<AtomicUsize>);

    impl laravel::auth::RequestGuard for ProjectionGuard {
        type User = common::User;

        async fn user(&self, request: &mut Request) -> laravel::Result<Option<Self::User>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            let user = common::User::find(1).await?.unwrap();
            let values =
                InjectionValues::try_new(json!({ "client": { "id": "after-auth" } }).as_object().unwrap().clone())
                    .unwrap();
            request.extensions_mut().insert(values);
            Ok(Some(user))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query {
            value(scope_id: String): String @field(resolver: "Injected")
                @inject(context: "client.id", name: "scope_id")
        }"#,
        )
        .resolver("Injected", |info| async move { Ok(info.args["scope_id"].clone()) });
    let provider = LighthouseServiceProvider::new(lighthouse).auth_via::<ProjectionGuard>();
    let app = common::app_from(common::configure_with(provider).with_services(move |services| {
        services.instance(ProjectionGuard(observed));
    }))
    .await;

    app.scope(async || {
        let server = laravel::resolve::<LighthouseServer>().await?;
        let mut request = Request::from_http(laravel::axum::http::Request::new(laravel::axum::body::Body::empty()));
        request.extensions_mut().insert(
            InjectionValues::try_new(
                json!({ "client": { "id": "before-auth" } })
                    .as_object()
                    .unwrap()
                    .clone(),
            )
            .unwrap(),
        );
        let context = server.context(&mut request).await?;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(context.user().unwrap().attributes()["id"], 1);
        request.extensions_mut().insert(
            InjectionValues::try_new(
                json!({ "client": { "id": "later-replacement" } })
                    .as_object()
                    .unwrap()
                    .clone(),
            )
            .unwrap(),
        );
        drop(request);

        for captured in [context.clone(), context] {
            let response = server.execute(r#"{ value(scope_id: "caller-spoof") }"#, captured).await;
            assert_eq!(response, json!({ "data": { "value": "after-auth" } }));
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "execution must not recapture request context"
        );
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}

#[laravel::test]
async fn request_injection_values_are_shared_only_within_one_authenticated_http_batch() {
    use laravel::http::Request;
    use laravel_lighthouse::{InjectionValues, LighthouseServiceProvider};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct ProjectionGuard(Arc<AtomicUsize>);

    impl laravel::auth::RequestGuard for ProjectionGuard {
        type User = common::User;

        async fn user(&self, request: &mut Request) -> laravel::Result<Option<Self::User>> {
            // This test-local sequencer supplies independently trusted values for successive requests.
            let projection = match self.0.fetch_add(1, Ordering::SeqCst) {
                0 => Some(json!({ "client": { "id": "server-a" } })),
                1 => Some(json!({ "client": { "id": "server-b" } })),
                2 => None,
                3 => Some(json!({ "other": {} })),
                4 => Some(json!({ "client": {} })),
                5 => Some(json!({ "client": { "id": null } })),
                _ => panic!("unexpected extra authentication or request-context capture"),
            };
            let user = common::User::find(1).await?.unwrap();
            if let Some(projection) = projection {
                request
                    .extensions_mut()
                    .insert(InjectionValues::try_new(projection.as_object().unwrap().clone()).unwrap());
            }
            Ok(Some(user))
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query {
            value(scope_id: String): String @field(resolver: "Injected")
                @inject(context: "client.id", name: "scope_id")
            user: ID @field(resolver: "UserId")
        }"#,
        )
        .resolver("Injected", |info| async move { Ok(info.args["scope_id"].clone()) })
        .resolver("UserId", |info| async move {
            Ok(info.context.user().unwrap().attributes()["id"].clone())
        });
    let provider = LighthouseServiceProvider::new(lighthouse).auth_via::<ProjectionGuard>();
    let app = common::app_from(common::configure_with(provider).with_services(move |services| {
        services.instance(ProjectionGuard(observed));
    }))
    .await;
    let query = r#"{ user first: value(scope_id: "caller-a") second: value(scope_id: "caller-b") }"#;

    for (index, expected) in [
        json!("server-a"),
        json!("server-b"),
        Value::Null,
        Value::Null,
        Value::Null,
        Value::Null,
    ]
    .into_iter()
    .enumerate()
    {
        let response = app
            .post("/graphql")
            .header("x-client-id", "untrusted-header")
            .json(json!([
                { "query": query, "extensions": { "client": { "id": "untrusted-json-a" } } },
                { "query": query, "extensions": { "client": { "id": "untrusted-json-b" } } }
            ]))
            .await;
        response
            .assert_ok()
            .assert_json_path("0.data", json!({ "user": "1", "first": expected, "second": expected }))
            .assert_json_path("1.data", json!({ "user": "1", "first": expected, "second": expected }));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            index + 1,
            "capture/authentication is once per HTTP request"
        );
        let body = response.json();
        assert!(body[0].get("errors").is_none(), "{body}");
        assert!(body[1].get("errors").is_none(), "{body}");
    }
}

#[laravel::test]
async fn can_find_checks_the_soft_deleted_rows_that_a_read_can_return() {
    use laravel_lighthouse::LighthouseServiceProvider;

    let schema = common::lighthouse().schema_sdl(
        r#"
        type Query {
            denied(id: ID @whereKey, mode: Trashed = ONLY @trashed): Post
                @find @canFind(ability: "deny", find: "id", findOrFail: false)
            allowed(id: ID @whereKey, mode: Trashed = ONLY @trashed): Post
                @find @canFind(ability: "allow", find: "id", findOrFail: false)
            strict(id: ID @whereKey, mode: Trashed = ONLY @trashed): Post
                @find @canFind(ability: "deny", find: "id")
            active(id: ID @whereKey): Post @find @canFind(ability: "allow", find: "id", findOrFail: false)
            activeStrict(id: ID @whereKey): Post @find @canFind(ability: "allow", find: "id")
        }
        type Post { id: ID! }
        "#,
    );
    let provider = LighthouseServiceProvider::new(schema)
        .auth::<common::User>()
        .model::<common::Post>()
        .policy::<common::User, common::Post>("deny", |_, _| false)
        .policy::<common::User, common::Post>("allow", |_, post| post.is_some());
    let app = common::app_from(common::configure_with(provider)).await;
    app.scope(async || {
        laravel::db::default_connection()?
            .query("UPDATE posts SET deleted_at = '2026-03-01 00:00:00' WHERE id = 2")
            .statement()
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    let unauthorized = "This action is unauthorized.";
    for field in ["denied", "strict", "allowed"] {
        for (case, query) in [
            ("absent argument", format!("{{ post: {field}(id: 2) {{ id }} }}")),
            (
                "omitted variable",
                format!("query ($mode: Trashed) {{ post: {field}(id: 2, mode: $mode) {{ id }} }}"),
            ),
            (
                "explicit ONLY",
                format!("{{ post: {field}(id: 2, mode: ONLY) {{ id }} }}"),
            ),
        ] {
            let result = app.graphql(&query).await.json();
            if field == "allowed" {
                assert_eq!(result, json!({ "data": { "post": { "id": "2" } } }), "{field}, {case}");
            } else {
                assert_eq!(result["data"]["post"], Value::Null, "{field}, {case}: {result}");
                assert_eq!(
                    result["errors"][0]["message"], unauthorized,
                    "{field}, {case}: {result}"
                );
            }
        }
    }

    // The policy still applies to a row that is not deleted.
    app.graphql("{ denied(id: 1, mode: WITH) { id } }")
        .await
        .assert_json_path("data.denied", Value::Null)
        .assert_graphql_error_message(unauthorized);

    // Without @trashed, neither the policy lookup nor the read sees the deleted row.
    app.graphql("{ active(id: 2) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.active", Value::Null);
    app.graphql("{ activeStrict(id: 2) { id } }")
        .await
        .assert_json_path("data.activeStrict", Value::Null)
        .assert_graphql_error_message("No query results for model [Post] 2");
}
