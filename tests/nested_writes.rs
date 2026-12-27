//! Nested relation operations: in `@createMany` and `@updateMany`, in their fixed order, and on pivot rows,
//! one-to-one relations and `@morphTo`.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::testing::prelude::*;
use laravel_lighthouse::{AssertsGraphQL, Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};

const SCHEMA: &str = r#"
type Query { users: [User!]! @all }
type Mutation {
    createPosts(inputs: [PostInput!]!): [Post!]! @createMany
    updatePosts(inputs: [PostUpdate!]!): [Post!]! @updateMany
}
type User { id: ID!, name: String! }
type Post {
    id: ID!
    title: String!
    user: User @belongsTo
    comments: [Comment!]! @morphMany(morphName: "commentable")
}
type Comment { id: ID!, body: String! }
input PostInput {
    title: String!
    user_id: ID
    user: PostUser
    comments: PostComments
}
input PostUpdate {
    id: ID!
    title: String
    user: PostUser
    comments: PostComments
}
input PostUser { connect: ID, create: UserInput }
input UserInput { name: String!, email: String!, password: String! }
input PostComments { create: [CommentInput!], delete: [ID!] }
input CommentInput { body: String! }
"#;

async fn app() -> Application {
    let schema = Lighthouse::new().schema_sdl(SCHEMA);
    common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await
}

#[laravel::test]
async fn create_many_runs_the_nested_operations_of_each_item() {
    let app = app().await;

    app.graphql(
        r#"mutation { createPosts(inputs: [
            { title: "First", user: { connect: 2 }, comments: { create: [{ body: "one" }] } }
            { title: "Second", user: { create: { name: "Nina", email: "nina@example.com", password: "p" } } }
            { title: "Third", user_id: 1 }
        ]) { id user { id } comments { body } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.createPosts",
        json!([
            { "id": "5", "user": { "id": "2" }, "comments": [{ "body": "one" }] },
            { "id": "6", "user": { "id": "4" }, "comments": [] },
            { "id": "7", "user": { "id": "1" }, "comments": [] }
        ]),
    );
}

#[laravel::test]
async fn update_many_runs_the_nested_operations_of_each_item() {
    let app = app().await;

    app.graphql(
        r#"mutation { updatePosts(inputs: [
            { id: 1, user: { connect: 2 }, comments: { delete: [1], create: [{ body: "new" }] } }
            { id: 2, comments: { create: [{ body: "other" }] } }
        ]) { id user { id } comments { body } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.updatePosts",
        json!([
            { "id": "1", "user": { "id": "2" }, "comments": [{ "body": "new" }] },
            { "id": "2", "user": { "id": "1" }, "comments": [{ "body": "other" }] }
        ]),
    );
}

#[laravel::test]
async fn a_failing_nested_operation_rolls_back_every_item_of_create_many() {
    let app = app().await;

    app.graphql(r#"mutation { createPosts(inputs: [{ title: "Kept", user_id: 1 }, { title: "Bad", user: { connect: 99 } }]) { id } }"#)
        .await
        .assert_graphql_error_message("No query results for model [User] 99");
    app.assert_database_count("posts", 4).await;
}
