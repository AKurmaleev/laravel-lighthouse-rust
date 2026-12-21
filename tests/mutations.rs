//! Mutation directives: @create, @createMany, @update, @updateMany, @upsert, @delete with @spread, @rename, @hash,
//! @drop, @inject and @rules, all in transactions.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::db::{self, col};
use laravel::testing::prelude::*;
use laravel_lighthouse::{AssertsGraphQL, Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde_json::Value;

async fn password_of(app: &Application, email: &str) -> String {
    app.scope(async || {
        Ok::<_, laravel::Error>(
            db::table("users")
                .filter(col("email").eq(email))
                .value::<String>("password")
                .await?
                .unwrap_or_default(),
        )
    })
    .await
    .unwrap()
}

#[laravel::test]
async fn create_spreads_input_hashes_passwords_and_sets_timestamps() {
    let app = common::app().await;

    let response = app
        .graphql(
            r#"mutation { createUser(input: { name: "  Jess  ", email: "jess@example.com", password: "secret" }) {
                id name email created_at
            } }"#,
        )
        .await;
    response
        .assert_graphql_ok()
        .assert_json_path("data.createUser.id", "4")
        .assert_json_path("data.createUser.name", "Jess");
    assert!(response.json()["data"]["createUser"]["created_at"].is_string());

    let hash = password_of(&app, "jess@example.com").await;
    assert!(hash.starts_with("$2"), "the password should be hashed, got {hash}");

    app.assert_database_has("users", json!({ "email": "jess@example.com", "name": "Jess" }))
        .await;
}

#[laravel::test]
async fn validation_errors_use_paths_attributes_and_custom_messages() {
    let app = common::app().await;

    let response = app
        .graphql(
            r#"mutation { createUser(input: { name: "A name that is far too long", email: "nope", password: "x" }) { id } }"#,
        )
        .await;
    response
        .assert_ok()
        .assert_graphql_error_message("Validation failed for the field [createUser].")
        .assert_graphql_validation_keys(&["input.name", "input.email"])
        .assert_graphql_validation_error("input.email", "Give us a real email.");

    let name_message = response.json()["errors"][0]["extensions"]["validation"]["input.name"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(name_message.contains("full name"), "{name_message}");
    assert_eq!(response.json()["data"]["createUser"], Value::Null);

    app.assert_database_missing("users", json!({ "email": "nope" })).await;
}

#[laravel::test]
async fn create_many_update_many_and_rename() {
    let app = common::app().await;

    app.graphql(
        r#"mutation { createUsers(inputs: [
            { name: "One", email: "one@example.com", password: "a" },
            { name: "Two", email: "two@example.com", password: "b" }
        ]) { id name } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.createUsers",
        json!([{ "id": "4", "name": "One" }, { "id": "5", "name": "Two" }]),
    );

    app.graphql(r#"mutation { updateUser(id: 1, displayName: "Otwell") { id name } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.updateUser", json!({ "id": "1", "name": "Otwell" }));

    app.graphql(r#"mutation { updateUser(id: 42, displayName: "Nobody") { id } }"#)
        .await
        .assert_graphql_error_message("No query results for model [User] 42");

    app.graphql(r#"mutation { updateUsers(inputs: [{ id: 2, name: "Abby" }, { id: 3, name: "Root" }]) { name } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.updateUsers", json!([{ "name": "Abby" }, { "name": "Root" }]));
}

#[laravel::test]
async fn failed_batches_roll_back() {
    let app = common::app().await;

    // The second row reuses a unique email, so the whole mutation rolls back.
    app.graphql(
        r#"mutation { createUsers(inputs: [
            { name: "Kept", email: "kept@example.com", password: "a" },
            { name: "Dup", email: "taylor@example.com", password: "b" }
        ]) { id } }"#,
    )
    .await
    .assert_graphql_error_message("Internal server error");

    app.assert_database_missing("users", json!({ "email": "kept@example.com" }))
        .await;
}

#[laravel::test]
async fn upsert_by_key_and_by_identifying_columns() {
    let app = common::app().await;

    app.graphql(
        r#"mutation { upsertUser(id: 2, name: "Abigail O", email: "abigail@example.com", password: "p") { id name } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.upsertUser", json!({ "id": "2", "name": "Abigail O" }));

    app.graphql(r#"mutation { upsertUser(name: "New", email: "new@example.com", password: "p") { id } }"#)
        .await
        .assert_json_path("data.upsertUser.id", "4");

    app.graphql(
        r#"mutation { upsertByEmail(name: "Admin 2", email: "admin@example.com", password: "p") { id name } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.upsertByEmail", json!({ "id": "3", "name": "Admin 2" }));
}

async fn post_upsert_app() -> Application {
    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { posts: [Post!]! @all }
        type User { id: ID!, posts: [Post!]! @hasMany }
        type Post { id: ID!, title: String!, votes: Int!, user: User! @belongsTo }
        input UserLink { connect: ID! }
        input PostInput { id: ID, user_id: ID, title: String!, text: String @rename(attribute: "body"), votes: Int! }
        type Mutation {
            save(input: PostInput! @spread): Post! @upsert(identifyingColumns: ["title", "body"])
            batch(inputs: [PostInput!]!): [Post!]! @upsertMany(identifyingColumns: ["title", "body"])
            edit(id: ID!, name: String!, posts: [PostInput!]! @upsert(identifyingColumns: ["title", "body"])): User! @update
            editByUser(id: ID!, posts: [PostInput!]! @upsert(identifyingColumns: ["user_id", "title"])): User! @update
            saveByUser(user_id: ID, title: String!, votes: Int!, user: UserLink!): Post! @upsert(identifyingColumns: ["user_id", "title"])
        }
        "#,
    );
    common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await
}

#[laravel::test]
async fn upsert_requires_every_configured_column_after_argument_preparation() {
    let app = post_upsert_app().await;

    for mutation in [
        r#"mutation { save(input: {user_id: 1, title: "Draft", votes: 1}) { id } }"#,
        r#"mutation { save(input: {id: 1, user_id: 1, title: "Draft", text: null, votes: 1}) { id } }"#,
        r#"mutation { saveByUser(user: {connect: 1}, title: "Rust tips", votes: 42) { id } }"#,
        r#"mutation { batch(inputs: [
            {user_id: 1, title: "Rust tips", text: "Borrow wisely", votes: 42}
            {user_id: 1, title: "Draft", votes: 1}
        ]) { id } }"#,
        r#"mutation { edit(id: 1, name: "Changed", posts: [
            {title: "Rust tips", text: "Borrow wisely", votes: 42}
            {title: "Draft", text: null, votes: 1}
        ]) { id } }"#,
    ] {
        app.graphql(mutation).await.assert_graphql_error_message(
            "All configured identifying columns must be present and non-null for upsert.",
        );
        app.assert_database_count("posts", 4).await;
        app.assert_database_has("posts", json!({"id": 1, "votes": 10})).await;
        app.assert_database_has("users", json!({"id": 1, "name": "Taylor"}))
            .await;
    }

    app.graphql(
        r#"mutation { save(input: {user_id: 1, title: "Rust tips", text: "Borrow wisely", votes: 0}) { id votes } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.save", json!({"id": "1", "votes": 0}));
}

#[laravel::test]
async fn relation_links_cannot_change_an_explicit_upsert_key() {
    let app = post_upsert_app().await;
    for mutation in [
        r#"mutation { editByUser(id: 1, posts: [{user_id: 2, title: "Rust tips", votes: 42}]) { id } }"#,
        r#"mutation { saveByUser(user_id: 2, user: {connect: 1}, title: "Rust tips", votes: 42) { id } }"#,
    ] {
        app.graphql(mutation)
            .await
            .assert_graphql_error_message("The relation conflicts with upsert identifying column user_id.");
        app.assert_database_count("posts", 4).await;
        app.assert_database_has("posts", json!({"id": 1, "user_id": 1, "votes": 10}))
            .await;
    }

    app.graphql(r#"mutation { editByUser(id: 1, posts: [{user_id: 1, title: "Rust tips", votes: 42}]) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_has("posts", json!({"id": 1, "user_id": 1, "votes": 42}))
        .await;
}

#[laravel::test]
async fn nested_upsert_takes_identifying_parent_key_from_the_parent() {
    let app = post_upsert_app().await;

    app.graphql(r#"mutation { editByUser(id: 1, posts: [{ title: "Rust tips", votes: 42 }]) { id } }"#)
        .await
        .assert_graphql_ok();
    app.graphql(r#"mutation { editByUser(id: 2, posts: [{ title: "Rust tips", votes: 7 }]) { id } }"#)
        .await
        .assert_graphql_ok();

    app.assert_database_count("posts", 5).await;
    app.assert_database_has(
        "posts",
        json!({ "id": 1, "user_id": 1, "title": "Rust tips", "votes": 42 }),
    )
    .await;
    app.assert_database_has(
        "posts",
        json!({ "id": 5, "user_id": 2, "title": "Rust tips", "votes": 7 }),
    )
    .await;
}

async fn parent_upsert_app() -> Application {
    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { users: [User!]! @all }
        type Mutation { editUser(input: UserInput! @spread): User! @update }
        input UserInput {
            id: ID!
            posts: [PostInput!] @upsert(identifyingColumns: ["title"])
            comments: [CommentInput!] @upsert(identifyingColumns: ["body"])
        }
        input PostInput { id: ID, title: String!, body: String! }
        input CommentInput { body: String! }
        type User {
            id: ID!
            posts: [Post!]! @hasMany
            comments: [Comment!]! @morphMany(morphName: "commentable")
        }
        type Post { id: ID! }
        type Comment { id: ID! }
        "#,
    );
    common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await
}

#[laravel::test]
async fn nested_upsert_only_matches_the_parents_rows() {
    let app = parent_upsert_app().await;

    app.graphql(r#"mutation { editUser(input: { id: 2, posts: [{ title: "Rust tips", body: "Hijacked" }] }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_count("posts", 5).await;
    app.assert_database_has(
        "posts",
        json!({ "id": 1, "user_id": 1, "title": "Rust tips", "body": "Borrow wisely" }),
    )
    .await;
    app.assert_database_has(
        "posts",
        json!({ "id": 5, "user_id": 2, "title": "Rust tips", "body": "Hijacked" }),
    )
    .await;

    app.graphql(r#"mutation { editUser(input: { id: 1, posts: [{ title: "Rust tips", body: "Updated" }] }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_count("posts", 5).await;
    app.assert_database_has("posts", json!({ "id": 1, "user_id": 1, "body": "Updated" }))
        .await;
    app.assert_database_has("posts", json!({ "id": 5, "user_id": 2, "body": "Hijacked" }))
        .await;
}

#[laravel::test]
async fn nested_upsert_rejects_another_parents_primary_key() {
    let app = parent_upsert_app().await;

    app.graphql(
        r#"mutation { editUser(input: { id: 2, posts: [{ id: 1, title: "Taken", body: "Hijacked" }] }) { id } }"#,
    )
    .await
    .assert_graphql_error_message("The Post 1 belongs to another parent and cannot be upserted through this relation.");
    app.assert_database_count("posts", 4).await;
    app.assert_database_has(
        "posts",
        json!({ "id": 1, "user_id": 1, "title": "Rust tips", "body": "Borrow wisely" }),
    )
    .await;

    app.graphql(
        r#"mutation { editUser(input: { id: 2, posts: [{ id: 3, title: "Retitled", body: "Own" }] }) { id } }"#,
    )
    .await
    .assert_graphql_ok();
    app.assert_database_count("posts", 4).await;
    app.assert_database_has(
        "posts",
        json!({ "id": 3, "user_id": 2, "title": "Retitled", "body": "Own" }),
    )
    .await;
}

#[laravel::test]
async fn nested_morph_many_upsert_matches_the_morph_type() {
    let app = parent_upsert_app().await;

    // Comment 1 belongs to post 1, which shares its key with user 1.
    app.graphql(r#"mutation { editUser(input: { id: 1, comments: [{ body: "Nice post" }] }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_count("comments", 3).await;
    app.assert_database_has(
        "comments",
        json!({ "id": 1, "body": "Nice post", "commentable_id": 1, "commentable_type": "post" }),
    )
    .await;
    app.assert_database_has(
        "comments",
        json!({ "id": 3, "body": "Nice post", "commentable_id": 1, "commentable_type": "user" }),
    )
    .await;
}

#[laravel::test]
async fn delete_by_where_key_and_by_id_list() {
    let app = common::app().await;

    app.graphql("mutation { deleteUser(id: 3) { id name } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.deleteUser", json!({ "id": "3", "name": "Admin" }));
    app.assert_database_missing("users", json!({ "id": 3 })).await;

    app.graphql("mutation { deleteUser(id: 3) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.deleteUser", Value::Null);

    app.graphql("mutation { deletePosts(ids: [1, 2]) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.deletePosts", json!([{ "id": "1" }, { "id": "2" }]));
    // Posts soft delete: the rows stay, and queries no longer see them.
    app.assert_database_count("posts", 4).await;
    app.graphql("{ postsByKey(ids: [1, 2, 3, 4]) { id } }")
        .await
        .assert_json_path("data.postsByKey", json!([{ "id": "3" }, { "id": "4" }]));
}

#[laravel::test]
async fn guarded_create_injects_the_user_and_drops_arguments() {
    let app = common::app().await;

    app.graphql(r#"mutation { createPost(title: "Hello") { id } }"#)
        .await
        .assert_graphql_error_message("Unauthenticated.")
        .assert_json_path("errors.0.extensions.guards", json!([]));

    let user = common::user(&app, 2).await;
    app.graphql(r#"mutation { createPost(title: "Hello", ignored: "not a column") { id title author { name } } }"#)
        .acting_as(&user)
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.createPost",
            json!({ "id": "5", "title": "Hello", "author": { "name": "Abigail" } }),
        );

    app.graphql(r#"mutation { createPost(title: "Hi") { id } }"#)
        .acting_as(&user)
        .await
        .assert_graphql_validation_keys(&["title"]);
}

#[laravel::test]
async fn upsert_many_updates_and_creates_in_one_transaction() {
    let app = common::app().await;

    app.graphql(
        r#"mutation { upsertUsers(inputs: [
            { id: 1, name: "Taylor O", email: "taylor@example.com", password: "a" },
            { name: "Fresh", email: "fresh@example.com", password: "b" }
        ]) { id name } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.upsertUsers",
        json!([{ "id": "1", "name": "Taylor O" }, { "id": "4", "name": "Fresh" }]),
    );
}

#[laravel::test]
async fn upsert_only_falls_back_to_the_primary_key_when_identifying_columns_miss() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let app = post_upsert_app().await;

    app.graphql(
        r#"mutation { save(input: { id: 1, title: "GraphQL 101", text: "Schemas", votes: 42 }) { id votes } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.save", json!({ "id": "3", "votes": 42 }));

    let reads = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&reads);
    app.scope(async || {
        db::listen(move |query| {
            if query.read {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        });
    })
    .await;

    app.graphql(r#"mutation { save(input: { id: 1, title: "Retitled", text: "Root", votes: 11 }) { id title } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.save", json!({ "id": "1", "title": "Retitled" }));
    // One identifying lookup, one primary-key lookup and one read of the saved row.
    assert_eq!(reads.load(Ordering::Relaxed), 3);

    app.graphql(
        r#"mutation { batch(inputs: [
            { id: 1, title: "Renamed", text: "Batch", votes: 12 }
            { id: 99, user_id: 1, title: "New post", text: "Created", votes: 0 }
        ]) { id title } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.batch",
        json!([{ "id": "1", "title": "Renamed" }, { "id": "99", "title": "New post" }]),
    );

    app.assert_database_count("posts", 5).await;
    app.assert_database_has("posts", json!({ "id": 1, "title": "Renamed", "votes": 12 }))
        .await;
    app.assert_database_has("posts", json!({ "id": 3, "votes": 42 })).await;
}
