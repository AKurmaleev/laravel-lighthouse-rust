//! HTTP transport contracts shared by the default endpoint and custom routes.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::container::Inject;
use laravel::http::client::Attachment;
use laravel::http::{Method, Request, Response, StatusCode, UploadedFile};
use laravel::storage;
use laravel::testing::prelude::*;
use laravel_lighthouse::{HttpOperations, LighthouseServer};
use serde_json::json;

#[laravel::test]
async fn cache_control_treats_an_empty_operation_name_as_absent() {
    let app = custom_app().await;
    let query = "{ publicPosts { id title } }";

    for route in ["/graphql", "/custom"] {
        let unnamed = app.post(route).json(json!({"query": query})).await;
        let empty = app.post(route).json(json!({"query": query, "operationName": ""})).await;

        assert!(unnamed.json()["data"]["publicPosts"].is_array());
        assert_eq!(empty.json(), unnamed.json());
        assert_eq!(unnamed.header("cache-control"), Some("max-age=60, public"));
        assert_eq!(empty.header("cache-control"), unnamed.header("cache-control"));
    }
}

#[laravel::test]
async fn one_item_and_empty_batches_keep_batch_response_shape() {
    let app = common::app().await;

    let response = app
        .post("/graphql")
        .json(json!([{"query": "{ publicPosts { id title } }"}]))
        .await;
    response.assert_ok();
    assert_eq!(response.json().as_array().unwrap().len(), 1);
    assert!(response.json()[0]["data"]["publicPosts"].is_array());
    assert_eq!(response.header("cache-control"), None);

    let response = app.post("/graphql").json(json!([])).await;
    response.assert_ok();
    assert_eq!(response.json(), json!([]));
    assert_eq!(response.header("cache-control"), None);
}

#[laravel::test]
async fn get_rejects_invalid_json_variables_as_a_request_error() {
    let app = common::app().await;
    let response = app.get("/graphql?variables=%7B").await;

    response.assert_ok();
    assert_eq!(
        response.json(),
        json!({"errors": [{"message": "The variables are not valid JSON.", "extensions": {"category": "request"}}]})
    );
    assert_eq!(response.header("cache-control"), None);
}

#[laravel::test]
async fn multipart_file_maps_to_second_batch_operation() {
    let app = common::app().await;
    let disk = app
        .scope(async || storage::fake("local"))
        .await
        .expect("the local disk should be faked");

    let response = app
        .post("/graphql")
        .attach("1", Attachment::from_data(b"second avatar".to_vec(), "avatar.txt"))
        .form([
            (
                "operations",
                r#"[
                    {"query":"{ publicPosts { id } }"},
                    {"query":"mutation ($file: Upload!) { uploadAvatar(file: $file) }","variables":{"file":null}}
                ]"#,
            ),
            ("map", r#"{"1":["1.variables.file"]}"#),
        ])
        .await;
    response.assert_ok();
    let body = response.json();
    assert!(body[0]["data"]["publicPosts"].is_array());
    let path = body[1]["data"]["uploadAvatar"]
        .as_str()
        .expect("the second batch operation should receive its upload")
        .to_owned();
    assert!(path.starts_with("avatars/"), "{path}");
    app.scope(async || {
        disk.assert_contents(&path, b"second avatar").await;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}

// A route with its own single-operation policy, error status and response headers.
async fn custom_graphql(server: Inject<LighthouseServer>, mut request: Request) -> laravel::Result<Response> {
    let parsed = server.parse_request(&mut request).await?;
    let context = server.context(&mut request).await?;
    let (context, operations) = parsed.into_parts(context);
    let cache_control = server.cache_control(&operations);
    let operation = match operations {
        HttpOperations::Single(Ok(operation)) => operation,
        HttpOperations::Single(Err(error)) => {
            return Ok(server
                .respond(error, cache_control)
                .with_status(StatusCode::BAD_REQUEST));
        }
        HttpOperations::Batch(_) => return Ok(Response::new("One operation only").with_status(StatusCode::BAD_REQUEST)),
    };

    let size = context
        .upload(0)
        .and_then(|file| file.downcast_ref::<UploadedFile>())
        .map(UploadedFile::size);
    let mut body = server.execute(operation, context).await;
    if let Some(size) = size {
        body["extensions"] = json!({"uploadedBytes": size});
    }

    Ok(server
        .respond(body, cache_control)
        .with_header("x-custom-route", "handled"))
}

// Rewriting a query must compute its cache policy from the executable request.
async fn rewritten_graphql(server: Inject<LighthouseServer>, mut request: Request) -> laravel::Result<Response> {
    let context = server.context(&mut request).await?;
    let parsed = server.parse_request(&mut request).await?;
    let (context, operations) = parsed.into_parts(context);
    let HttpOperations::Single(Ok(operation)) = operations else {
        return Ok(Response::new("One valid operation only").with_status(StatusCode::BAD_REQUEST));
    };

    let mut executable: laravel_lighthouse::Request = operation.into();
    executable.query = "{ privateMe { id } }".to_owned();
    let cache_control = server.cache_control_for_request(&executable);
    let body = server.execute(executable, context).await;

    Ok(server.respond(body, cache_control))
}

async fn custom_app() -> laravel::Application {
    common::app_from(common::configure().with_routing(|routing, _| {
        routing.routes(|route| {
            route.on(&[Method::GET, Method::POST], "/custom", custom_graphql);
            route.on(&[Method::POST], "/rewritten", rewritten_graphql);
        });
    }))
    .await
}

#[laravel::test]
async fn rewritten_query_uses_the_executable_requests_private_cache_policy() {
    let app = custom_app().await;
    let user = common::user(&app, 1).await;
    let response = app
        .post("/rewritten")
        .json(json!({"query": "{ publicPosts { id } }"}))
        .acting_as(&user)
        .await;

    response.assert_ok();
    assert!(response.json()["data"]["privateMe"]["id"].is_string());
    assert_eq!(response.header("cache-control"), Some("max-age=30, private"));
}

#[laravel::test]
async fn custom_route_keeps_the_selected_operation_and_its_cache_policy() {
    let app = custom_app().await;
    let params = serde_urlencoded::to_string([
        (
            "query",
            "query Private { privateMe { id } } query Posts { publicPosts { id } }",
        ),
        ("operationName", "Posts"),
    ])
    .unwrap();

    let default = app.get(format!("/graphql?{params}")).await;
    let custom = app.get(format!("/custom?{params}")).await;

    custom.assert_ok();
    assert_eq!(custom.json(), default.json());
    assert!(custom.json()["data"]["publicPosts"].is_array());
    assert_eq!(custom.header("cache-control"), Some("max-age=60, public"));
    assert_eq!(custom.header("cache-control"), default.header("cache-control"));
    assert_eq!(custom.header("x-custom-route"), Some("handled"));
}

#[laravel::test]
async fn custom_route_controls_its_error_status_and_batch_policy() {
    let app = custom_app().await;
    let invalid = json!({"query": 42});
    let default = app.post("/graphql").json(invalid.clone()).await;
    let custom = app.post("/custom").json(invalid).await;

    default.assert_ok();
    custom.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(custom.json(), default.json());
    assert_eq!(custom.header("cache-control"), None);
    app.post("/custom")
        .json(json!([{"query": "{ __typename }"}]))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
}

#[laravel::test]
async fn custom_route_can_inspect_uploads_before_execution_and_edit_the_result() {
    let app = custom_app().await;
    let _disk = app.scope(async || storage::fake("local")).await.unwrap();
    let response = app
        .post("/custom")
        .attach("1", Attachment::from_data(b"image".to_vec(), "avatar.txt"))
        .form([
            (
                "operations",
                r#"{"query":"mutation ($file: Upload!) { uploadAvatar(file: $file) }","variables":{"file":null}}"#,
            ),
            ("map", r#"{"1":["variables.file"]}"#),
        ])
        .await;

    response.assert_ok().assert_json_path("extensions.uploadedBytes", 5);
    assert!(
        response.json()["data"]["uploadAvatar"]
            .as_str()
            .unwrap()
            .starts_with("avatars/")
    );
}
