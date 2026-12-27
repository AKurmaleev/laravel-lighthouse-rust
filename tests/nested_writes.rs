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
    upsertPosts(inputs: [PostUpsert!]!): [Post!]! @upsertMany
    upsertTitled(inputs: [PostUpsert!]!): [Post!]! @upsertMany(model: "Post", identifyingColumns: ["title"])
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
input PostUpsert {
    id: ID
    title: String!
    user_id: ID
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

#[laravel::test]
async fn upsert_many_runs_the_nested_operations_of_each_item() {
    let app = app().await;

    app.graphql(
        r#"mutation { upsertPosts(inputs: [
            { id: 1, title: "Changed", user: { connect: 2 }, comments: { delete: [1], create: [{ body: "new" }] } }
            { title: "Fresh", user: { create: { name: "Nina", email: "nina@example.com", password: "p" } } }
            { id: 2, title: "Kept", comments: { create: [{ body: "other" }] } }
        ]) { id user { id } comments { body } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.upsertPosts",
        json!([
            { "id": "1", "user": { "id": "2" }, "comments": [{ "body": "new" }] },
            { "id": "5", "user": { "id": "4" }, "comments": [] },
            { "id": "2", "user": { "id": "1" }, "comments": [{ "body": "other" }] }
        ]),
    );
}

#[laravel::test]
async fn upsert_many_by_identifying_columns_runs_nested_operations() {
    let app = app().await;

    app.graphql(
        r#"mutation { upsertTitled(inputs: [
            { title: "Twice", user: { connect: 1 }, comments: { create: [{ body: "first" }] } }
            { title: "Twice", comments: { create: [{ body: "second" }] } }
        ]) { id user { id } comments { body } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.upsertTitled.1",
        json!({ "id": "5", "user": { "id": "1" }, "comments": [{ "body": "first" }, { "body": "second" }] }),
    );
    app.assert_database_count("posts", 5).await;
}

#[laravel::test]
async fn a_failing_nested_operation_rolls_back_every_item_of_upsert_many() {
    let app = app().await;

    app.graphql(r#"mutation { upsertPosts(inputs: [{ title: "Kept", user_id: 1 }, { title: "Bad", user: { connect: 99 } }]) { id } }"#)
        .await
        .assert_graphql_error_message("No query results for model [User] 99");
    app.assert_database_count("posts", 4).await;
}

const RELATIONS: &str = r#"
type Query { users: [User!]! @all }
type Mutation { editUser(input: UserEdit! @spread): User! @update }
type User {
    id: ID!
    country: Country @belongsTo
    comments: [Comment!]! @morphMany(morphName: "commentable") @orderBy(column: "id")
    posts: [Post!]! @hasMany @orderBy(column: "id")
    roles: [Role!]! @belongsToMany @orderBy(column: "id")
}
type Post { id: ID! }
type Role { id: ID! }
type Comment { id: ID! }
type Country { id: ID! }
input UserEdit { id: ID!, country: UserCountry, comments: UserComments, posts: UserPosts, roles: UserRoles }
input UserCountry { connect: ID, disconnect: Boolean }
input UserComments { connect: [ID!], disconnect: [ID!] }
input UserPosts { update: [PostChange!], delete: [ID!] }
input PostChange { id: ID!, title: String! }
input UserRoles { sync: [ID!], create: [RoleCreate!], connect: [ID!], disconnect: [ID!] }
input RoleCreate { name: String! }
"#;

async fn relations() -> Application {
    let schema = Lighthouse::new().schema_sdl(RELATIONS);
    common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await
}

#[laravel::test]
async fn many_to_many_operations_run_in_a_fixed_order() {
    let app = relations().await;

    // Sync runs first, so it does not detach the row that `create` adds.
    app.graphql(
        r#"mutation { editUser(input: { id: 1, roles: { create: [{ name: "new" }], sync: [2] } }) { roles { id } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.editUser.roles", json!([{ "id": "2" }, { "id": "3" }]));

    // Connect runs before disconnect.
    app.graphql(
        r#"mutation { editUser(input: { id: 1, roles: { disconnect: [1], connect: [1] } }) { roles { id } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.editUser.roles", json!([{ "id": "2" }, { "id": "3" }]));
}

#[laravel::test]
async fn has_many_operations_run_in_a_fixed_order() {
    let app = relations().await;

    // Connect runs before disconnect.
    app.graphql(
        r#"mutation { editUser(input: { id: 2, comments: { disconnect: [2], connect: [2] } }) { comments { id } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.editUser.comments", json!([]));

    // Update runs before delete, so it still finds the row.
    app.graphql(r#"mutation { editUser(input: { id: 1, posts: { delete: [2], update: [{ id: 2, title: "Gone" }] } }) { posts { id } } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.editUser.posts", json!([{ "id": "1" }]));
}

#[laravel::test]
async fn belongs_to_disconnect_runs_after_connect() {
    let app = relations().await;

    app.graphql(
        r#"mutation { editUser(input: { id: 1, country: { disconnect: true, connect: 1 } }) { country { id } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.editUser.country", json!(null));
}

#[laravel::test]
async fn a_null_operation_changes_nothing() {
    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { users: [User!]! @all }
        type Mutation { editUser(input: UserEdit! @spread): User! @update }
        type User {
            id: ID!
            country: Country @belongsTo
            posts: [Post!]! @hasMany
            roles: [Role!]! @belongsToMany @orderBy(column: "id")
        }
        type Post { id: ID! }
        type Role { id: ID! }
        type Country { id: ID! }
        input UserEdit { id: ID!, country: UserCountry, posts: UserPosts, roles: UserRoles }
        input UserCountry {
            create: CountryValues
            connect: ID
            update: CountryValues
            upsert: CountryValues
            disconnect: Boolean
            delete: Boolean
        }
        input CountryValues { id: ID, name: String }
        input UserPosts {
            create: [PostValues!]
            update: [PostValues!]
            upsert: [PostValues!]
            connect: [ID!]
            disconnect: [ID!]
            delete: [ID!]
        }
        input PostValues { id: ID, title: String }
        input UserRoles {
            sync: [ID!]
            syncWithoutDetaching: [ID!]
            create: [RoleValues!]
            update: [RoleValues!]
            upsert: [RoleValues!]
            delete: [ID!]
            connect: [ID!]
            disconnect: [ID!]
        }
        input RoleValues { id: ID, name: String }
        "#,
    );
    let app = common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await;
    app.graphql(r#"mutation { editUser(input: { id: 1, country: { connect: 1 } }) { id } }"#)
        .await
        .assert_graphql_ok();

    app.graphql(
        r#"mutation { editUser(input: {
            id: 1
            country: { create: null, connect: null, update: null, upsert: null, disconnect: null, delete: null }
            posts: { create: null, update: null, upsert: null, connect: null, disconnect: null, delete: null }
            roles: {
                sync: null, syncWithoutDetaching: null, create: null, update: null
                upsert: null, delete: null, connect: null, disconnect: null
            }
        }) { country { id } posts { id } roles { id } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.editUser",
        json!({ "country": { "id": "1" }, "posts": [{ "id": "1" }, { "id": "2" }], "roles": [{ "id": "1" }, { "id": "2" }] }),
    );
}

#[laravel::test]
async fn a_null_sync_keeps_the_attached_rows() {
    let app = relations().await;

    app.graphql(r#"mutation { editUser(input: { id: 1, roles: { sync: null } }) { roles { id } } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.editUser.roles", json!([{ "id": "1" }, { "id": "2" }]));
    app.assert_database_count("role_user", 3).await;
}

#[laravel::test]
async fn a_null_belongs_to_connect_keeps_the_foreign_key() {
    let app = relations().await;
    app.graphql(r#"mutation { editUser(input: { id: 1, country: { connect: 1 } }) { id } }"#)
        .await
        .assert_graphql_ok();

    app.graphql(r#"mutation { editUser(input: { id: 1, country: { connect: null } }) { country { id } } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.editUser.country.id", "1");
}

#[laravel::test]
async fn sync_operations_write_pivot_values_to_attached_rows() {
    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { users: [User!]! @all }
        type Mutation { editUser(id: ID!, roles: UserRoles): User! @update }
        type User { id: ID!, roles: [Role!]! @belongsToMany }
        type Role { id: ID! }
        input UserRoles {
            connect: [Membership!]
            sync: [Membership!]
            syncWithoutDetaching: [Membership!]
        }
        input Membership { id: ID!, label: String }
        "#,
    );
    let app = common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await;
    app.scope(async || {
        let db = laravel::db::default_connection().unwrap();
        db.query("ALTER TABLE role_user ADD COLUMN label TEXT DEFAULT 'original'")
            .statement()
            .await
            .unwrap();
    })
    .await;

    // `connect` leaves an attached row alone.
    app.graphql(r#"mutation { editUser(id: 1, roles: { connect: [{ id: 1, label: "connected" }] }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_has("role_user", json!({ "user_id": 1, "role_id": 1, "label": "original" }))
        .await;

    app.graphql(r#"mutation { editUser(id: 1, roles: { syncWithoutDetaching: [{ id: 1, label: "added" }] }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_has("role_user", json!({ "user_id": 1, "role_id": 1, "label": "added" }))
        .await;
    app.assert_database_has("role_user", json!({ "user_id": 1, "role_id": 2, "label": "original" }))
        .await;

    app.graphql(r#"mutation { editUser(id: 1, roles: { sync: [{ id: 2, label: "synced" }] }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_has("role_user", json!({ "user_id": 1, "role_id": 2, "label": "synced" }))
        .await;
    // Another user's row of the same role keeps its value.
    app.assert_database_has("role_user", json!({ "user_id": 2, "role_id": 2, "label": "original" }))
        .await;
    app.assert_database_count("role_user", 2).await;
}

const ONE_TO_ONE: &str = r#"
type Query { users: [User!]! @all }
type Mutation { editUser(input: UserEdit! @spread): User! @update }
type User {
    id: ID!
    draft: Post @hasOne
    avatar: Image @morphOne(morphName: "imageable")
}
type Post { id: ID!, title: String! }
type Image { id: ID!, url: String! }
input UserEdit { id: ID!, draft: DraftInput, avatar: AvatarInput }
input DraftInput { create: DraftValues, upsert: DraftUpsert }
input DraftValues { title: String! }
input DraftUpsert { id: ID, title: String! }
input AvatarInput { create: AvatarValues, upsert: AvatarValues }
input AvatarValues { url: String! }
"#;

async fn one_to_one() -> Application {
    let schema = Lighthouse::new().schema_sdl(ONE_TO_ONE);
    common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await
}

#[laravel::test]
async fn a_one_to_one_create_refuses_a_second_related_row() {
    let app = one_to_one().await;

    app.graphql(r#"mutation { editUser(input: { id: 1, draft: { create: { title: "Second" } } }) { id } }"#)
        .await
        .assert_graphql_error_message(
            "Cannot create a related model: a Post already exists for this User. Use upsert to modify the existing model.",
        );
    app.assert_database_count("posts", 4).await;

    // The seeded image belongs to the post with the same key, so the user has none yet.
    let create = r#"mutation { editUser(input: { id: 1, avatar: { create: { url: "me.png" } } }) { avatar { url } } }"#;
    app.graphql(create)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.editUser.avatar.url", "me.png");
    app.graphql(create).await.assert_graphql_error_message(
        "Cannot create a related model: a Image already exists for this User. Use upsert to modify the existing model.",
    );
    app.assert_database_count("images", 2).await;
}

#[laravel::test]
async fn a_one_to_one_upsert_without_an_id_updates_the_related_row() {
    let app = one_to_one().await;

    for url in ["first.png", "second.png"] {
        app.graphql(&format!(
            r#"mutation {{ editUser(input: {{ id: 2, avatar: {{ upsert: {{ url: "{url}" }} }} }}) {{ id }} }}"#
        ))
        .await
        .assert_graphql_ok();
    }
    app.assert_database_count("images", 2).await;
    app.assert_database_has(
        "images",
        json!({ "imageable_id": 2, "imageable_type": "user", "url": "second.png" }),
    )
    .await;
}

#[laravel::test]
async fn a_one_to_one_upsert_refuses_the_id_of_another_row() {
    let app = one_to_one().await;

    app.graphql(r#"mutation { editUser(input: { id: 1, draft: { upsert: { id: 3, title: "Taken" } } }) { id } }"#)
        .await
        .assert_graphql_error_message(
            "Cannot upsert a related model: the Post of this User has a different ID than 3. To modify the Post, omit \
             the ID or use its own. To replace it, delete it in a separate mutation first, then create the new one.",
        );
    // A parent without a related row cannot take over another parent's row either.
    app.graphql(r#"mutation { editUser(input: { id: 3, draft: { upsert: { id: 3, title: "Taken" } } }) { id } }"#)
        .await
        .assert_graphql_error_message(
            "The Post 3 belongs to another parent and cannot be upserted through this relation.",
        );
    app.assert_database_has("posts", json!({ "id": 3, "user_id": 2, "title": "GraphQL 101" }))
        .await;
    app.assert_database_count("posts", 4).await;
}

async fn morph_to() -> Application {
    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { users: [User!]! @all }
        type Mutation {
            createComment(body: String!, commentable: CommentableInput): Comment! @create
            updateComment(id: ID!, commentable: CommentableInput): Comment! @update
        }
        type User { id: ID! }
        type Post { id: ID! }
        type Role { id: ID! }
        union Commentable = Post | User
        type Comment { id: ID!, commentable: Commentable @morphTo }
        input CommentableInput {
            connect: CommentableKey
            create: CommentableValues
            update: CommentableValues
            upsert: CommentableValues
        }
        input CommentableValues { id: ID, title: String }
        input CommentableKey { type: String!, id: ID }
        "#,
    );
    common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await
}

#[laravel::test]
async fn a_morph_to_connect_needs_a_known_alias_and_an_existing_row() {
    let app = morph_to().await;

    for (key, message) in [
        (
            r#"{ type: "Post", id: 1 }"#,
            "The morph type Post does not resolve to a model class.",
        ),
        // A model that the relation does not return.
        (
            r#"{ type: "role", id: 1 }"#,
            "The morph type role does not resolve to a model class.",
        ),
        (r#"{ type: "post", id: 99 }"#, "Cannot connect non-existing Post 99."),
        (r#"{ type: "post" }"#, "Cannot connect non-existing Post null."),
    ] {
        app.graphql(&format!(
            r#"mutation {{ createComment(body: "no", commentable: {{ connect: {key} }}) {{ id }} }}"#
        ))
        .await
        .assert_graphql_error_message(message);
    }
    app.assert_database_count("comments", 2).await;

    app.graphql(r#"mutation { updateComment(id: 1, commentable: { connect: null }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_has(
        "comments",
        json!({ "id": 1, "commentable_id": 1, "commentable_type": "post" }),
    )
    .await;

    app.graphql(r#"mutation { updateComment(id: 1, commentable: { connect: { type: "user", id: 2 } }) { id } }"#)
        .await
        .assert_graphql_ok();
    app.assert_database_has(
        "comments",
        json!({ "id": 1, "commentable_id": 2, "commentable_type": "user" }),
    )
    .await;
}

#[laravel::test]
async fn a_morph_to_ignores_create_update_and_upsert() {
    let app = morph_to().await;

    app.graphql(
        r#"mutation { updateComment(id: 1, commentable: {
            create: { title: "New" }, update: { id: 1, title: "Edited" }, upsert: { id: 2, title: "Upserted" }
        }) { id } }"#,
    )
    .await
    .assert_graphql_ok();
    app.assert_database_has(
        "comments",
        json!({ "id": 1, "commentable_id": 1, "commentable_type": "post" }),
    )
    .await;
    app.assert_database_count("posts", 4).await;
    app.assert_database_missing("posts", json!({ "title": "Edited" })).await;
    app.assert_database_missing("posts", json!({ "title": "Upserted" }))
        .await;
}
