//! HTTP transport contracts shared by the default endpoint and custom routes.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::http::client::Attachment;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel_lighthouse::MakesGraphQLRequests;

#[laravel::test]
async fn cache_control_preserves_an_empty_operation_name() {
    let app = common::app().await;
    let query = "{ publicPosts { id title } }";

    let unnamed = app.graphql(query).await;
    let empty = app
        .post("/graphql")
        .json(json!({"query": query, "operationName": ""}))
        .await;

    assert!(unnamed.json()["data"]["publicPosts"].is_array());
    assert_eq!(empty.json(), unnamed.json());
    assert_eq!(unnamed.header("cache-control"), Some("max-age=60, public"));
    assert_eq!(empty.header("cache-control"), Some("no-cache, public"));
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
        disk.assert_exists(&path).await;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}
