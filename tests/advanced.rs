//! The 0.2 directives end to end on in-memory SQLite: soft deletes, global scopes, through and polymorphic
//! relations, eager loading, condition trees, nested mutations, Relay nodes, abstract types, events, builders,
//! validators, namespaces, complexity, caching, cache control and uploads.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use laravel::http::client::Attachment;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel_lighthouse::{AssertsGraphQL, MakesGraphQLRequests};

fn ids(response: &laravel::testing::TestResponse, path: &str) -> Vec<String> {
    let mut value = response.json();
    for segment in path.split('.') {
        value = value[segment].clone();
    }
    value
        .as_array()
        .unwrap_or_else(|| panic!("{path} should be a list in {}", response.json()))
        .iter()
        .map(|item| item["id"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[laravel::test]
async fn scoped_with_filters_related_rows_before_method() {
    use std::sync::{Arc, Mutex};

    let scopes = Arc::new(Mutex::new(Vec::new()));
    let rows = Arc::new(Mutex::new(Vec::new()));
    let scope_calls = Arc::clone(&scopes);
    let method_rows = Arc::clone(&rows);
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query { user(id: ID! @eq): User @find }
            type User {
                id: ID!
                posts: [Post!]! @hasMany
                loaded: [Post!]! @with(relation: "posts", scopes: ["publishedOnly"]) @method(name: "loadedPosts")
            }
            type Post { id: ID! }"#,
        )
        .scope("Post", "publishedOnly", move |query, value| {
            scope_calls.lock().unwrap().push(value.clone());
            query.where_eq("published", true);
        })
        .method("User", "loadedPosts", move |row, _| {
            let posts = row["posts"]
                .as_array()
                .expect("related rows must be loaded before the method");
            let mut ids: Vec<_> = posts.iter().map(|post| post["id"].as_i64().unwrap()).collect();
            ids.sort_unstable();
            method_rows.lock().unwrap().push(ids);
            Ok(row["posts"].clone())
        });
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
            .model::<common::User>()
            .model::<common::Post>(),
    ))
    .await;

    let response = app.graphql("{ user(id: 1) { loaded { id } } }").await;
    response.assert_ok().assert_graphql_ok();
    assert_eq!(*scopes.lock().unwrap(), [serde_json::Value::Null]);
    assert_eq!(*rows.lock().unwrap(), [vec![1]]);
    response.assert_json_path("data.user.loaded", json!([{"id": "1"}]));
}

#[laravel::test]
async fn scoped_with_admits_scalar_method() {
    use std::sync::{Arc, Mutex};

    let observed = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::clone(&observed);
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query { user(id: ID! @eq): User @find }
            type User {
                posts: [Post!]! @hasMany
                loaded: [ID!]! @with(relation: "posts", scopes: ["publishedOnly"]) @method(name: "loadedIds")
            }
            type Post { id: ID! }"#,
        )
        .scope("Post", "publishedOnly", |query, _| {
            query.where_eq("published", true);
        })
        .method("User", "loadedIds", move |row, _| {
            let ids: Vec<_> = row["posts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|post| post["id"].clone())
                .collect();
            calls.lock().unwrap().push(json!(ids));
            Ok(json!(ids))
        });
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
            .model::<common::User>()
            .model::<common::Post>(),
    ))
    .await;

    app.graphql("{ user(id: 1) { loaded } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.user.loaded", json!(["1"]));
    assert_eq!(*observed.lock().unwrap(), [json!([1])]);
}

#[laravel::test]
async fn scoped_with_count_admits_scalar_method_and_filters_count() {
    use std::sync::{Arc, Mutex};

    let observed = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::clone(&observed);
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query { user(id: ID! @eq): User @find }
            type User {
                posts: [Post!]! @hasMany
                loadedCount: Int! @withCount(relation: "posts", scopes: ["publishedOnly"]) @method(name: "loadedCount")
            }
            type Post { id: ID! }"#,
        )
        .scope("Post", "publishedOnly", |query, _| {
            query.where_eq("published", true);
        })
        .method("User", "loadedCount", move |row, _| {
            calls.lock().unwrap().push(row["posts_count"].clone());
            Ok(row["posts_count"].clone())
        });
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
            .model::<common::User>()
            .model::<common::Post>(),
    ))
    .await;

    app.graphql("{ user(id: 1) { loadedCount } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.user.loadedCount", 1);
    assert_eq!(*observed.lock().unwrap(), [json!(1)]);
}

#[laravel::test]
async fn eager_scopes_keep_entry_order_and_parent_request_isolation() {
    use laravel_lighthouse::query::{Condition, Operator};
    use std::sync::{Arc, Mutex};

    for reverse in [false, true] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::new(Mutex::new(Vec::new()));
        let method_calls = Arc::clone(&observed);
        let row_entry = r#"@with(relation: "posts", scopes: ["stamp", "publishedOnly", "stamp"])"#;
        let count_entry = r#"@withCount(relation: "posts", scopes: ["draftOnly"])"#;
        let entries = if reverse {
            format!("{count_entry} {row_entry}")
        } else {
            format!("{row_entry} {count_entry}")
        };
        let duplicates = if reverse {
            r#"@with(relation: "posts", scopes: ["draftOnly"]) @with(relation: "posts", scopes: ["publishedOnly"])"#
        } else {
            r#"@with(relation: "posts", scopes: ["publishedOnly"]) @with(relation: "posts", scopes: ["draftOnly"])"#
        };
        let mut lighthouse = common::lighthouse()
            .schema_sdl(format!(
                r#"type Query {{
                    user(id: ID! @eq): User @find
                    users: [User!]! @all @orderBy(column: "id", direction: ASC)
                    publishedPosts: [Post!]! @all(scopes: ["publishedOnly"]) @orderBy(column: "id", direction: ASC)
                }}
                type User {{
                    id: ID!
                    posts: [Post!]! @hasMany
                    mixed: Summary! {entries} @method(name: "summary")
                    all: Summary! @with(relation: "posts") @withCount(relation: "posts") @method(name: "summary")
                    last: Summary! {duplicates} @withCount(relation: "posts") @method(name: "summary")
                }}
                type Summary {{ owner: ID! ids: [ID!]! total: Int! }}
                type Post {{ id: ID! }}"#,
            ))
            .global_scope("Post", "visible", |query| {
                query.filter(Condition::compare("status", Operator::Ne, "hidden"));
            })
            .method("User", "summary", move |row, _| {
                let mut ids: Vec<_> = row["posts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|post| post["id"].as_i64().unwrap())
                    .collect();
                ids.sort_unstable();
                let summary = json!({"owner": row["id"], "ids": ids, "total": row["posts_count"]});
                method_calls.lock().unwrap().push(summary.clone());
                Ok(summary)
            });
        for name in ["stamp", "publishedOnly", "draftOnly"] {
            let calls = Arc::clone(&events);
            lighthouse = lighthouse.scope("Post", name, move |query, value| {
                calls.lock().unwrap().push((name, value.clone()));
                match name {
                    "publishedOnly" => {
                        query.where_eq("published", true);
                    }
                    "draftOnly" => {
                        query.where_eq("published", false);
                    }
                    _ => {}
                }
            });
        }
        let app = common::app_from(common::configure_with(
            laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
                .model::<common::User>()
                .model::<common::Post>(),
        ))
        .await;
        app.scope(async || {
            laravel::db::table("posts").insert([
                laravel::db::values! { user_id: 1, title: "Hidden published", published: true, status: "hidden", deleted_at: None::<String> },
                laravel::db::values! { user_id: 1, title: "Hidden draft", published: false, status: "hidden", deleted_at: None::<String> },
                laravel::db::values! { user_id: 1, title: "Deleted published", published: true, status: "published", deleted_at: "2026-01-01 00:00:00" },
                laravel::db::values! { user_id: 1, title: "Deleted draft", published: false, status: "draft", deleted_at: "2026-01-01 00:00:00" },
            ]).await?;
            Ok::<_, laravel::Error>(())
        }).await.unwrap();

        app.graphql("{ user(id: 1) { mixed { owner ids total } } }")
            .await
            .assert_graphql_ok()
            .assert_json_path("data.user.mixed", json!({"owner": "1", "ids": ["1"], "total": 1}));
        let names = if reverse {
            vec!["draftOnly", "stamp", "publishedOnly", "stamp"]
        } else {
            vec!["stamp", "publishedOnly", "stamp", "draftOnly"]
        };
        assert_eq!(
            *events.lock().unwrap(),
            names
                .into_iter()
                .map(|name| (name, serde_json::Value::Null))
                .collect::<Vec<_>>()
        );
        assert_eq!(*observed.lock().unwrap(), [json!({"owner": 1, "ids": [1], "total": 1})]);

        let fields = [
            "a: all { owner ids total }",
            "s: mixed { owner ids total }",
            "b: all { owner ids total }",
            "last { owner ids total }",
        ];
        let last1 = if reverse { "1" } else { "2" };
        let last2 = if reverse { "3" } else { "4" };
        let expected = json!([
            {"id": "1", "a": {"owner": "1", "ids": ["1", "2"], "total": 2}, "s": {"owner": "1", "ids": ["1"], "total": 1}, "b": {"owner": "1", "ids": ["1", "2"], "total": 2}, "last": {"owner": "1", "ids": [last1], "total": 2}},
            {"id": "2", "a": {"owner": "2", "ids": ["3", "4"], "total": 2}, "s": {"owner": "2", "ids": ["3"], "total": 1}, "b": {"owner": "2", "ids": ["3", "4"], "total": 2}, "last": {"owner": "2", "ids": [last2], "total": 2}},
            {"id": "3", "a": {"owner": "3", "ids": [], "total": 0}, "s": {"owner": "3", "ids": [], "total": 0}, "b": {"owner": "3", "ids": [], "total": 0}, "last": {"owner": "3", "ids": [], "total": 0}}
        ]);
        for selection in [
            fields.join(" "),
            fields.iter().rev().copied().collect::<Vec<_>>().join(" "),
        ] {
            observed.lock().unwrap().clear();
            app.graphql(&format!("{{ users {{ id {selection} }} }}"))
                .await
                .assert_graphql_ok()
                .assert_json_path("data.users", expected.clone());
            assert_eq!(
                observed.lock().unwrap().len(),
                12,
                "every alias/parent must reach its own method"
            );
        }
        events.lock().unwrap().clear();
        app.graphql("{ publishedPosts { id } }")
            .await
            .assert_graphql_ok()
            .assert_json_path("data.publishedPosts", json!([{"id": "1"}, {"id": "3"}]));
        assert_eq!(*events.lock().unwrap(), [("publishedOnly", serde_json::Value::Null)]);
    }
}

#[laravel::test]
async fn eager_scopes_preserve_custom_keys_pivot_through_and_lazy_loading() {
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query {
                mapped: User @field(resolver: "Mapped")
                lazy: User @field(resolver: "Mapped") @lazyLoad(relations: ["posts"])
                country: Country @field(resolver: "Mapped")
            }
            type User {
                posts: [Post!]! @hasMany(foreignKey: "user_id", localKey: "lookup")
                roles: [Role!]! @belongsToMany(table: "role_user", foreignPivotKey: "user_id", relatedPivotKey: "role_id", parentKey: "lookup")
                loaded: [Post!]! @with(relation: "posts", scopes: ["publishedOnly"]) @method(name: "peekPosts")
                total: Int! @withCount(relation: "posts", scopes: ["publishedOnly"]) @method(name: "postsTotal")
                loadedRoles: [Role!]! @with(relation: "roles", scopes: ["second"]) @method(name: "peekRoles")
                roleCount: Int! @withCount(relation: "roles", scopes: ["second"]) @method(name: "rolesTotal")
                peek: [Post!]! @method(name: "peekPosts")
            }
            type Country {
                posts: [Post!]! @hasManyThrough(through: "User", firstKey: "country_id", secondKey: "user_id", localKey: "lookup", secondLocalKey: "id")
                loaded: [Post!]! @with(relation: "posts", scopes: ["publishedOnly"]) @method(name: "peekPosts")
            }
            type Post { id: ID! }
            type Role { id: ID! pivot: Membership! }
            type Membership { user_id: ID! role_id: ID! }"#,
        )
        .resolver("Mapped", |_| async { Ok(json!({"id": 999, "lookup": 1})) })
        .scope("Post", "publishedOnly", |query, _| { query.where_eq("published", true); })
        .scope("Role", "second", |query, _| { query.where_eq("id", 2); })
        .method("User", "peekPosts", |row, _| Ok(row["posts"].clone()))
        .method("Country", "peekPosts", |row, _| Ok(row["posts"].clone()))
        .method("User", "peekRoles", |row, _| Ok(row["roles"].clone()))
        .method("User", "rolesTotal", |row, _| Ok(row["roles_count"].clone()));
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
            .model::<common::User>()
            .model::<common::Post>(),
    ))
    .await;

    app.graphql("{ mapped { loaded { id } total loadedRoles { id pivot { user_id role_id } } roleCount } country { loaded { id } } lazy { peek { id } } }").await
        .assert_graphql_ok().assert_json_path("data", json!({
            "mapped": {"loaded": [{"id": "1"}], "total": 1, "loadedRoles": [{"id": "2", "pivot": {"user_id": "1", "role_id": "2"}}], "roleCount": 1},
            "country": {"loaded": [{"id": "1"}, {"id": "3"}]},
            "lazy": {"peek": [{"id": "1"}, {"id": "2"}]}
        }));
}

#[laravel::test]
async fn soft_deletes_trashed_force_delete_and_restore() {
    let app = common::app().await;

    app.graphql("mutation { softDeletePost(id: 2) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.softDeletePost.id", "2");
    app.assert_database_count("posts", 4).await;

    let response = app.graphql("{ trashedPosts { id } }").await;
    assert_eq!(ids(&response, "data.trashedPosts"), ["1", "3", "4"]);
    let response = app.graphql("{ trashedPosts(trashed: ONLY) { id } }").await;
    assert_eq!(ids(&response, "data.trashedPosts"), ["2"]);
    let response = app.graphql("{ trashedPosts(trashed: WITH) { id } }").await;
    assert_eq!(ids(&response, "data.trashedPosts"), ["1", "2", "3", "4"]);
    let response = app.graphql("{ unscopedPosts(all: true) { id } }").await;
    assert_eq!(ids(&response, "data.unscopedPosts"), ["1", "2", "3", "4"]);
    let response = app.graphql("{ unscopedPosts { id } }").await;
    assert_eq!(ids(&response, "data.unscopedPosts"), ["1", "3", "4"]);

    // Relations hide trashed rows too.
    app.graphql("{ user(id: 1) { posts { id } postsCount } }")
        .await
        .assert_json_path("data.user", json!({ "posts": [{ "id": "1" }], "postsCount": 1 }));

    app.graphql("mutation { restorePost(id: 2) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.restorePost.id", "2");
    let response = app.graphql("{ trashedPosts { id } }").await;
    assert_eq!(ids(&response, "data.trashedPosts"), ["1", "2", "3", "4"]);

    app.graphql("mutation { forceDeletePost(id: 4) { id } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.forceDeletePost.id", "4");
    app.assert_database_count("posts", 3).await;
}

#[laravel::test]
async fn global_scopes_and_without_global_scopes() {
    let app = common::app().await;

    let response = app.graphql("{ tagsAll { name } }").await;
    response
        .assert_graphql_ok()
        .assert_json_path("data.tagsAll", json!([{ "name": "rust" }, { "name": "graphql" }]));
    app.graphql("{ tagsAll(all: true) { name } }").await.assert_json_path(
        "data.tagsAll",
        json!([{ "name": "rust" }, { "name": "graphql" }, { "name": "hidden" }]),
    );
}

#[laravel::test]
async fn has_many_through_and_has_one_through() {
    let app = common::app().await;

    app.graphql("{ countries { name users { id } posts { id } latestPost { id } postsCount } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.countries.0",
            json!({
                "name": "Turkey",
                "users": [{ "id": "1" }, { "id": "2" }],
                "posts": [{ "id": "1" }, { "id": "2" }, { "id": "3" }, { "id": "4" }],
                "latestPost": { "id": "1" },
                "postsCount": 4
            }),
        );
}

#[laravel::test]
async fn polymorphic_relations() {
    let app = common::app().await;

    app.graphql(
        "{ comments {
            body
            commentable {
                __typename
                ... on Post { title }
                ... on User { name }
            }
        } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.comments",
        json!([
            { "body": "Nice post", "commentable": { "__typename": "Post", "title": "Rust tips" } },
            { "body": "Hello user", "commentable": { "__typename": "User", "name": "Abigail" } }
        ]),
    );

    app.graphql("{ postsByKey(ids: [1, 3]) { id comments { body } image { url } tags { name } commentsCount } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.postsByKey",
            json!([
                { "id": "1", "comments": [{ "body": "Nice post" }], "image": { "url": "cover.png" }, "tags": [{ "name": "rust" }], "commentsCount": 1 },
                { "id": "3", "comments": [], "image": null, "tags": [{ "name": "rust" }, { "name": "graphql" }], "commentsCount": 0 }
            ]),
        );

    app.graphql("{ tagsAll { name posts { id } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.tagsAll",
            json!([
                { "name": "rust", "posts": [{ "id": "1" }, { "id": "3" }] },
                { "name": "graphql", "posts": [{ "id": "3" }] }
            ]),
        );
}

#[laravel::test]
async fn with_with_count_and_lazy_load() {
    let app = common::app().await;

    app.graphql("{ user(id: 1) { postTitles postsTotal } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.user",
            json!({ "postTitles": "Rust tips, Laravel news", "postsTotal": 2 }),
        );

    app.graphql("{ lazyUsers { id posts { id } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.lazyUsers",
            json!([
                { "id": "1", "posts": [{ "id": "1" }, { "id": "2" }] },
                { "id": "2", "posts": [{ "id": "3" }, { "id": "4" }] },
                { "id": "3", "posts": [] }
            ]),
        );
}

#[laravel::test]
async fn where_conditions_and_where_has_conditions() {
    let app = common::app().await;

    let response = app
        .graphql(r#"{ usersWhere(where: { OR: [{ column: NAME, value: "Taylor" }, { column: ID, operator: GT, value: 2 }] }) { id } }"#)
        .await;
    response.assert_graphql_ok();
    assert_eq!(ids(&response, "data.usersWhere"), ["1", "3"]);

    let response = app
        .graphql(r#"{ usersWhere(where: { AND: [{ column: ID, operator: IN, value: [1, 2, 3] }, { column: NAME, operator: LIKE, value: "%i%" }] }) { id } }"#)
        .await;
    assert_eq!(ids(&response, "data.usersWhere"), ["2", "3"]);

    // HAS with a minimum amount and a nested condition on the related table.
    let response = app
        .graphql(r#"{ usersAnyWhere(where: { HAS: { relation: "posts", amount: 2, condition: { column: "votes", operator: GTE, value: 1 } } }) { id } }"#)
        .await;
    response.assert_graphql_ok();
    assert_eq!(ids(&response, "data.usersAnyWhere"), ["1", "2"]);

    // A count that zero satisfies finds users without posts.
    let response = app
        .graphql(r#"{ usersAnyWhere(where: { HAS: { relation: "posts", operator: LT, amount: 1 } }) { id } }"#)
        .await;
    assert_eq!(ids(&response, "data.usersAnyWhere"), ["3"]);

    let response = app
        .graphql("{ usersHaving(hasPost: { column: VOTES, operator: GTE, value: 20 }) { id } }")
        .await;
    response.assert_graphql_ok();
    assert_eq!(ids(&response, "data.usersHaving"), ["2"]);

    app.graphql("{ usersWhere(where: { column: NAME }) { id } }")
        .await
        .assert_graphql_error_message("Did not receive a value to match the WhereConditions for column name.");
}

#[laravel::test]
async fn has_counts_null_relation_keys_as_zero_matches() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query {
            users(where: _ @whereConditions): [User!]! @all @orderBy(column: "id")
            countries(where: _ @whereConditions): [Country!]! @all
        }
        type User { id: ID! country: Country @belongsTo }
        type Country { id: ID! users: [User!]! @hasMany }
        "#,
    );
    let provider = laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::User>();
    let app = common::app_from(common::configure_with(provider)).await;

    // User 3 has no country. Its null country_id must not exclude countries from the inverse lookup.
    let response = app
        .graphql(
            r#"{
                withoutCountry: users(where: { HAS: { relation: "country", operator: EQ, amount: 0 } }) { id }
                withCountry: users(where: { HAS: { relation: "country", operator: GT, amount: 0 } }) { id }
                countries(where: { HAS: {
                    relation: "users", operator: EQ, amount: 0, condition: { column: "id", value: 3 }
                } }) { id }
            }"#,
        )
        .await;
    response.assert_graphql_ok();
    assert_eq!(ids(&response, "data.withoutCountry"), ["3"]);
    assert_eq!(ids(&response, "data.withCountry"), ["1", "2"]);
    assert_eq!(ids(&response, "data.countries"), ["1"]);
}

#[laravel::test]
async fn has_ignores_null_pivot_keys_in_belongs_to_many_relations() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { users(where: _ @whereConditions): [User!]! @all @orderBy(column: "id") }
        type User { id: ID! roles: [Role!]! @belongsToMany(table: "memberships") }
        type Role { id: ID! }
        "#,
    );
    let provider = laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::User>();
    let app = common::app_from(common::configure_with(provider)).await;

    app.scope(async || {
        let db = laravel::db::default_connection().unwrap();
        for sql in [
            "CREATE TABLE memberships (user_id INTEGER, role_id INTEGER)",
            "INSERT INTO memberships (user_id, role_id) VALUES (1, 1), (2, NULL), (NULL, 1)",
        ] {
            db.query(sql).statement().await.unwrap();
        }
    })
    .await;

    let response = app
        .graphql(
            r#"{
                withoutRoles: users(where: { HAS: { relation: "roles", operator: EQ, amount: 0 } }) { id }
                withRoles: users(where: { HAS: { relation: "roles", operator: GT, amount: 0 } }) { id }
            }"#,
        )
        .await;
    response.assert_graphql_ok();
    assert_eq!(ids(&response, "data.withoutRoles"), ["2", "3"]);
    assert_eq!(ids(&response, "data.withRoles"), ["1"]);
}

// Partial contract port of nuwave/lighthouse 66fcd2d85abd64891ffed227ab884c2ce174ed7f,
// WhereHasConditionsDirectiveTest::testWithoutRelationName; adds nonmatching parent fixtures.
#[laravel::test]
async fn where_has_conditions_infers_relation_from_has_argument() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query {
            posts(hasCompany: _ @whereHasConditions(columns: ["name"])): [Post!]! @all @orderBy(column: "id")
        }
        type Post {
            id: ID!
            company: Company! @belongsTo(foreignKey: "user_id")
        }
        type Company @model(table: "users") { id: ID! name: String! }
        "#,
    );
    let provider = laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::Post>();
    let app = common::app_from(common::configure_with(provider)).await;

    app.graphql(r#"{ posts(hasCompany: { column: NAME, value: "Taylor" }) { id } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.posts", json!([{ "id": "1" }, { "id": "2" }]));
}

async fn where_has_naming_app(arguments: &str) -> Application {
    let lighthouse = common::lighthouse().schema_sdl(format!(
        r#"
        type Query {{ posts({arguments}): [Post!]! @all @orderBy(column: "id") }}
        type Post {{
            id: ID!
            company: Company! @belongsTo(foreignKey: "user_id")
            otherCompany: Company @belongsTo(foreignKey: "id")
            companyDetails: Company! @belongsTo(foreignKey: "user_id")
            hasCompany: Company @belongsTo(foreignKey: "id")
            cOMPANY: Company @belongsTo(foreignKey: "id")
            _Company: Company! @belongsTo(foreignKey: "user_id")
        }}
        type Company @model(table: "users") {{ id: ID! name: String! }}
        "#,
    ));
    let provider = laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::Post>();
    common::app_from(common::configure_with(provider)).await
}

#[laravel::test]
async fn where_has_conditions_explicit_relation_overrides_inference() {
    let app = where_has_naming_app(
        r#"
        hasCompany: _ @whereHasConditions(columns: ["name"])
        byCompany: _ @whereHasConditions(relation: "company", columns: ["name"])
        hasCompanyDetails: _ @whereHasConditions(relation: "otherCompany", columns: ["name"])
        verbatim: _ @whereHasConditions(relation: "hasCompany", columns: ["name"])
        "#,
    )
    .await;

    app.graphql(
        r#"{
            inferred: posts(hasCompany: { column: NAME, value: "Taylor" }) { id }
            explicit: posts(byCompany: { column: NAME, value: "Taylor" }) { id }
            overridden: posts(hasCompanyDetails: { column: NAME, value: "Taylor" }) { id }
            literal: posts(verbatim: { column: NAME, value: "Taylor" }) { id }
        }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data",
        json!({
            "inferred": [{ "id": "1" }, { "id": "2" }],
            "explicit": [{ "id": "1" }, { "id": "2" }],
            "overridden": [{ "id": "1" }],
            "literal": [{ "id": "1" }]
        }),
    );
}

#[laravel::test]
async fn where_has_conditions_uses_php_literal_after_and_ascii_first_case() {
    let app = where_has_naming_app(
        r#"
        Company: _ @whereHasConditions(columns: ["name"])
        beforehasCompany: _ @whereHasConditions(columns: ["name"])
        hasCompanyDetails: _ @whereHasConditions(columns: ["name"])
        hashasCompany: _ @whereHasConditions(columns: ["name"])
        HasCompany: _ @whereHasConditions(columns: ["name"])
        hasCOMPANY: _ @whereHasConditions(columns: ["name"])
        has_Company: _ @whereHasConditions(columns: ["name"])
        "#,
    )
    .await;

    for (argument, expected) in [
        ("Company", &["1", "2"][..]),
        ("beforehasCompany", &["1", "2"][..]),
        ("hasCompanyDetails", &["1", "2"][..]),
        ("hashasCompany", &["1"][..]),
        ("HasCompany", &["1"][..]),
        ("hasCOMPANY", &["1"][..]),
        ("has_Company", &["1", "2"][..]),
    ] {
        let response = app
            .graphql(&format!(
                r#"{{ posts({argument}: {{ column: NAME, value: "Taylor" }}) {{ id }} }}"#
            ))
            .await;
        response.assert_graphql_ok();
        assert_eq!(ids(&response, "data.posts"), expected, "argument {argument}");
    }
}

#[laravel::test]
async fn where_has_conditions_preserves_null_empty_and_missing_relations() {
    let app = where_has_naming_app(
        r#"
        hasCompany: _ @whereHasConditions(relation: null, columns: ["name"])
        empty: _ @whereHasConditions(relation: "", columns: ["name"])
        has: _ @whereHasConditions(columns: ["name"])
        hasMissingCompany: _ @whereHasConditions(columns: ["name"])
        explicitMissing: _ @whereHasConditions(relation: "missingCompany", columns: ["name"])
        "#,
    )
    .await;

    app.graphql(r#"{ posts(hasCompany: { column: NAME, value: "Taylor" }) { id } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.posts", json!([{ "id": "1" }, { "id": "2" }]));
    for query in [
        "{ posts { id } }",
        "{ posts(hasCompany: null, empty: null, has: null, hasMissingCompany: null, explicitMissing: null) { id } }",
    ] {
        let response = app.graphql(query).await;
        response.assert_graphql_ok();
        assert_eq!(ids(&response, "data.posts"), ["1", "2", "3", "4"]);
    }
    for (argument, relation) in [
        ("empty", ""),
        ("has", ""),
        ("hasMissingCompany", "missingCompany"),
        ("explicitMissing", "missingCompany"),
    ] {
        app.graphql(&format!(
            r#"{{ posts({argument}: {{ column: NAME, value: "Taylor" }}) {{ id }} }}"#
        ))
        .await
        .assert_graphql_error_message(&format!("The relation {relation} does not exist on Post."));
    }
}

#[laravel::test]
async fn where_conditions_handler_preserves_scopes_order_and_filtered_pagination() {
    use laravel::db::{self, values};
    use laravel_lighthouse::query::{Condition, Operator};
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

    let lighthouse = Lighthouse::new()
        .schema_sdl(
            r#"
            type User { id: ID! }
            type Query {
                users(exclude: ID @neq(key: "id"),
                    where: _ @whereConditions(columns: ["name"], handler: "Contains")): [User!]!
                    @paginate(defaultCount: 2, scopes: ["eligible"])
                    @where(key: "id", operator: "!=", value: 5)
                    @orderBy(column: "id", direction: DESC)
            }
            "#,
        )
        .scope("User", "eligible", |query, _| {
            query.filter(Condition::compare("id", Operator::Gt, 2));
        })
        .global_scope("User", "hideFourth", |query| {
            query.filter(Condition::compare("id", Operator::Ne, 4));
        })
        .builder_method("Contains", |query, conditions| {
            let column = conditions["column"].as_str().unwrap();
            let value = conditions["value"].as_str().unwrap();
            query.filter(Condition::compare(column, Operator::Like, format!("%{value}%")));
            query.order_by("id", false);
        });
    let provider = LighthouseServiceProvider::new(lighthouse).model::<common::User>();
    let app = common::app_from(common::configure_with(provider)).await;
    app.scope(async || {
        db::table("users")
            .insert([
                values! { name: "Abigail", email: "four@example.com", password: "x" },
                values! { name: "Abigail", email: "five@example.com", password: "x" },
                values! { name: "Abigail", email: "six@example.com", password: "x" },
                values! { name: "Abigail", email: "seven@example.com", password: "x" },
                values! { name: "Abigail", email: "eight@example.com", password: "x" },
                values! { name: "Abigail", email: "nine@example.com", password: "x" },
            ])
            .await
    })
    .await
    .unwrap();

    for (page, expected_rows) in [(1, json!([{ "id": "8" }, { "id": "7" }])), (2, json!([{ "id": "6" }]))] {
        app.graphql(&format!(
            r#"{{ users(exclude: 9, where: {{ column: NAME, value: "Abi" }}, page: {page}) {{
                paginatorInfo {{ total lastPage }} data {{ id }}
            }} }}"#,
        ))
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.users",
            json!({
                "paginatorInfo": { "total": 3, "lastPage": 2 },
                "data": expected_rows
            }),
        );
    }
}

#[laravel::test]
async fn nested_belongs_to_morph_to_many_and_morph_many_creates() {
    let app = common::app().await;

    app.graphql(
        r#"mutation { createPostNested(input: {
            title: "Nested"
            author: { connect: 2 }
            tags: { connect: [2], create: [{ name: "fresh" }] }
            comments: { create: [{ body: "First!" }] }
        }) { id author { name } tags { name } comments { body } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.createPostNested",
        json!({
            "id": "5",
            "author": { "name": "Abigail" },
            "tags": [{ "name": "graphql" }, { "name": "fresh" }],
            "comments": [{ "body": "First!" }]
        }),
    );

    app.graphql(
        r#"mutation { createPostNested(input: {
            title: "With new author"
            author: { create: { name: "Nina", email: "nina@example.com", password: "secret" } }
        }) { author { name } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.createPostNested.author.name", "Nina");

    // A failing nested operation rolls the whole mutation back.
    app.graphql(r#"mutation { createPostNested(input: { title: "Orphan", author: { connect: 99 } }) { id } }"#)
        .await
        .assert_graphql_error_message("No query results for model [User] 99");
    app.assert_database_missing("posts", json!({ "title": "Orphan" })).await;

    app.graphql(r#"mutation { commentOnPost(body: "Morphed", commentable: { connect: { type: "post", id: 3 } }) { commentable { ... on Post { id } } } }"#)
        .await
        .assert_graphql_ok()
        .assert_json_path("data.commentOnPost.commentable.id", "3");
}

#[laravel::test]
async fn nested_pivot_mutations_update_existing_links_and_skip_duplicate_inserts() {
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { user(id: ID! @eq): User @find }
        type Mutation { updateUser(id: ID!, roles: UserRolesInput): User @update }
        type User { id: ID!, roles: [Role!]! @belongsToMany }
        type Role { id: ID! }
        input UserRolesInput {
            disconnect: [ID!]
            sync: [RoleMembershipInput!]
            syncWithoutDetaching: [RoleMembershipInput!]
        }
        input RoleMembershipInput { id: ID!, label: String! }
        "#,
    );
    let app = common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await;

    app.scope(async || {
        let db = laravel::db::default_connection().unwrap();
        for sql in [
            "ALTER TABLE role_user ADD COLUMN label TEXT DEFAULT 'original'",
            "INSERT INTO roles (name) VALUES ('moderator')",
            "INSERT INTO role_user (user_id, role_id, label) VALUES (1, 3, 'first'), (1, 3, 'second')",
        ] {
            db.query(sql).statement().await.unwrap();
        }
    })
    .await;

    // Sync removes role 1, which the same mutation can link again. Disconnect runs last, whatever the order.
    app.graphql(
        r#"mutation {
            updateUser(id: 1, roles: {
                disconnect: [2]
                sync: [
                    { id: 2, label: "synced" }
                    { id: "2", label: "duplicate" }
                    { id: 3, label: "updated" }
                ]
                syncWithoutDetaching: [{ id: 1, label: "reconnected" }]
            }) { id }
        }"#,
    )
    .await
    .assert_graphql_ok();

    app.assert_database_count("role_user", 4).await;
    for (user, role, label) in [(1, 1, "reconnected"), (1, 3, "updated"), (2, 2, "original")] {
        app.assert_database_has("role_user", json!({ "user_id": user, "role_id": role, "label": label }))
            .await;
    }
}

#[laravel::test]
async fn nested_has_many_and_belongs_to_many_updates() {
    let app = common::app().await;

    app.graphql(
        r#"mutation { updateUserNested(id: 3,
            posts: { create: [{ title: "Admin post" }], connect: [4] }
            roles: { connect: [1], create: [{ name: "admin" }] }
        ) { posts { title } roles { name } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.updateUserNested",
        json!({
            "posts": [{ "title": "  Spaced  " }, { "title": "Admin post" }],
            "roles": [{ "name": "editor" }, { "name": "admin" }]
        }),
    );

    app.graphql(
        r#"mutation { updateUserNested(id: 3,
            posts: { update: [{ id: 4, title: "Renamed" }] }
            roles: { sync: [2] }
        ) { posts { title } roles { name } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.updateUserNested",
        json!({ "posts": [{ "title": "Renamed" }, { "title": "Admin post" }], "roles": [{ "name": "author" }] }),
    );

    app.graphql("mutation { updateUserNested(id: 3, posts: { delete: [4] }, roles: { disconnect: [2] }) { posts { id } roles { id } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.updateUserNested", json!({ "posts": [{ "id": "5" }], "roles": [] }));
}

#[laravel::test]
async fn nested_upsert_uses_identifying_columns_from_arguments_and_spread_fields() {
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query { user(id: ID! @eq): User @find }
        type Mutation {
            editPost(id: ID!, writer: AuthorInput! @upsert(relation: "author", identifyingColumns: ["email"])): Post! @update
            editUser(input: UserInput! @spread): User! @update
        }
        input AuthorInput { email: String!, name: String! }
        input PostInput { title: String!, votes: Int!, body: String! }
        input RoleInput { name: String! }
        input UserInput {
            id: ID!
            posts: [PostInput!]! @upsert(identifyingColumns: ["title", "votes"])
            roles: [RoleInput!]! @upsert(identifyingColumns: ["name"])
        }
        type User { id: ID!, name: String!, posts: [Post!]! @hasMany, roles: [Role!]! @belongsToMany }
        type Post { id: ID!, author: User! @belongsTo(relation: "user") }
        type Role { id: ID! }
        "#,
    );
    let app = common::app_from(common::configure_with(LighthouseServiceProvider::new(schema))).await;

    app.graphql(
        r#"mutation { editPost(id: 1, writer: { email: "taylor@example.com", name: "Updated" }) { author { id name } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.editPost.author", json!({ "id": "1", "name": "Updated" }));

    app.graphql(
        r#"mutation { editUser(input: {
            id: 2, posts: [{ title: "GraphQL 101", votes: 20, body: "Revised" }], roles: [{ name: "editor" }]
        }) { id } }"#,
    )
    .await
    .assert_graphql_ok();

    app.assert_database_count("users", 3).await;
    app.assert_database_count("posts", 4).await;
    app.assert_database_has("posts", json!({ "id": 3, "user_id": 2, "body": "Revised" }))
        .await;
    app.assert_database_count("roles", 2).await;
    app.assert_database_count("role_user", 4).await;
    app.assert_database_has("role_user", json!({ "user_id": 2, "role_id": 1 }))
        .await;
}

#[laravel::test]
async fn nest_groups_arg_resolvers() {
    let app = common::app().await;

    app.graphql(
        r#"mutation { createUserWithNest(name: "Nest", email: "nest@example.com", password: "x",
            ops: { newPosts: [{ title: "One" }, { title: "Two" }] }) { name posts { title } } }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.createUserWithNest",
        json!({ "name": "Nest", "posts": [{ "title": "One" }, { "title": "Two" }] }),
    );
}

#[laravel::test]
async fn relay_nodes_and_global_ids() {
    let app = common::app().await;

    let response = app.graphql("{ countries { id } }").await;
    let id = response.json()["data"]["countries"][0]["id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // base64("Country:1")
    assert_eq!(id, "Q291bnRyeTox");

    app.graphql_with(
        "query ($id: ID!) { node(id: $id) { id ... on Country { name } } }",
        json!({ "id": id }),
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.node.name", "Turkey");

    app.graphql_with(
        "query ($id: ID!) { countryByGlobalId(id: $id) { name } }",
        json!({ "id": id }),
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.countryByGlobalId.name", "Turkey");
}

#[laravel::test]
async fn string_model_keys_stay_text_in_id_lookups() {
    use laravel::model::model;
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

    #[model(table = "products")]
    struct Product {
        id: String,
        name: String,
    }

    let schema = Lighthouse::new().schema_sdl(
        r#"
        type Query {
            products: [Product!]! @all @orderBy(column: "name")
            direct(id: ID! @eq): Product @find
            qualified(id: ID! @eq(key: "products.id")): Product @find
            decoded(id: ID! @globalId(decode: ID) @eq): Product @find
            selected(ids: [ID!]! @in(key: "products.id")): [Product!]! @all
        }
        type Mutation {
            rename(id: ID! @globalId(decode: ID), name: String!): Product! @update
            save(id: ID! @globalId(decode: ID), name: String!): Product! @upsert(identifyingColumns: ["name"])
        }
        type Product @node { id: ID! @globalId, name: String! }
        "#,
    );
    let provider = LighthouseServiceProvider::new(schema).model::<Product>();
    let app = common::app_from(common::configure_with(provider)).await;
    app.scope(async || {
        let connection = laravel::db::default_connection().unwrap();
        // No SQLite affinity, so a numeric binding cannot silently match a text key.
        for sql in [
            "CREATE TABLE products (id PRIMARY KEY, name TEXT NOT NULL)",
            "INSERT INTO products VALUES ('007', 'Notebook'), ('7', 'Pencil')",
        ] {
            connection.query(sql).statement().await.unwrap();
        }
    })
    .await;

    let list = app.graphql("{ products { id name } }").await;
    list.assert_graphql_ok();
    let products = &list.json()["data"]["products"];
    assert_eq!(products[0]["name"], "Notebook");
    assert_eq!(products[1]["name"], "Pencil");
    assert_ne!(products[0]["id"], products[1]["id"]);
    for (index, key) in ["007", "7"].into_iter().enumerate() {
        let product = &products[index];
        app.graphql_with(
            r#"query ($key: ID!, $id: ID!) {
                direct(id: $key) { id name }
                qualified(id: $key) { id name }
                decoded(id: $id) { id name }
                node(id: $id) { id ... on Product { name } }
                selected(ids: [$key]) { id name }
            }"#,
            json!({ "key": key, "id": product["id"] }),
        )
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data",
            json!({ "direct": product, "qualified": product, "decoded": product, "node": product, "selected": [product] }),
        );
    }

    app.graphql_with(
        r#"mutation ($id: ID!) { rename(id: $id, name: "Pen") { id name } }"#,
        json!({ "id": products[1]["id"] }),
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.rename", json!({ "id": products[1]["id"], "name": "Pen" }));

    app.graphql_with(
        r#"mutation ($id: ID!) { save(id: $id, name: "Marker") { id name } }"#,
        json!({ "id": products[1]["id"] }),
    )
    .await
    .assert_graphql_ok()
    .assert_json_path("data.save", json!({ "id": products[1]["id"], "name": "Marker" }));
    app.assert_database_count("products", 2).await;
    app.assert_database_has("products", json!({ "id": "007", "name": "Notebook" }))
        .await;
}

#[laravel::test]
async fn interfaces_and_unions_with_type_resolvers() {
    let app = common::app().await;

    app.graphql("{ named { __typename name } searchAll { __typename ... on Post { title } ... on User { email } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data",
            json!({
                "named": [{ "__typename": "Country", "name": "Turkey" }, { "__typename": "Tag", "name": "rust" }],
                "searchAll": [{ "__typename": "Post", "title": "Found post" }, { "__typename": "User", "email": "f@example.com" }]
            }),
        );
}

#[laravel::test]
async fn events_builders_namespaces_and_validators() {
    let app = common::app().await;

    app.graphql(r#"mutation { createPostEvent(title: "Evented", user_id: 1) { id } }"#)
        .await
        .assert_graphql_ok();
    let seen = common::EVENTS.lock().map(|events| events.clone()).unwrap_or_default();
    assert!(seen.iter().any(|post| post["title"] == "Evented"), "{seen:?}");

    let response = app.graphql("{ postsBuilt(min: 5) { id } }").await;
    response.assert_graphql_ok();
    assert_eq!(ids(&response, "data.postsBuilt"), ["1", "2", "3"]);

    app.graphql("{ admin { userCount countries { name } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.admin",
            json!({ "userCount": 3, "countries": [{ "name": "Turkey" }] }),
        );

    app.graphql(r#"{ validated(input: { email: "nope" }) }"#)
        .await
        .assert_graphql_validation_keys(&["input.email"]);
    app.graphql(r#"{ validated(input: { email: "ok@example.com" }) }"#)
        .await
        .assert_graphql_ok();
    app.graphql("{ validatedField }")
        .await
        .assert_graphql_validation_keys(&["email"]);

    // @rules checks each item; @rulesForArray checks the list.
    app.graphql(r#"{ checkTags(tags: ["ab", "abcd", "abcde"]) }"#)
        .await
        .assert_graphql_validation_keys(&["tags", "tags.0"]);
    app.graphql(r#"{ checkTags(tags: ["abc", "abcd"]) }"#)
        .await
        .assert_graphql_ok();
}

#[laravel::test]
async fn registered_validators_enforce_supported_rules_over_http() {
    let app = common::app().await;

    app.graphql(r#"{ validated(input: { email: "nope" }) }"#)
        .await
        .assert_graphql_validation_keys(&["input.email"]);
    app.graphql(r#"{ validated(input: { email: "ok@example.com" }) }"#)
        .await
        .assert_graphql_ok();
    app.graphql("{ validatedField }")
        .await
        .assert_graphql_validation_keys(&["email"]);
    app.graphql(r#"{ validatedField(email: "ok@example.com") }"#)
        .await
        .assert_graphql_ok();
}

#[laravel::test]
async fn complexity_functions_count_toward_the_limit() {
    let app = common::app_from(common::configure().with_env("LIGHTHOUSE_SECURITY_MAX_QUERY_COMPLEXITY", "9")).await;

    app.graphql("{ expensive }")
        .await
        .assert_graphql_error_message("Max query complexity should be 9 but got 10.");
    app.graphql("{ hello(name: \"x\") }").await.assert_graphql_ok();
}

#[laravel::test]
async fn cache_and_clear_cache() {
    let app = common::app().await;
    let before = common::COUNTER.load(std::sync::atomic::Ordering::SeqCst);

    let first = app.graphql(r#"{ counter(name: "a") }"#).await.json()["data"]["counter"].clone();
    let second = app.graphql(r#"{ counter(name: "a") }"#).await.json()["data"]["counter"].clone();
    assert_eq!(first, second, "the second call should come from the cache");
    assert_eq!(common::COUNTER.load(std::sync::atomic::Ordering::SeqCst), before + 1);

    app.graphql("mutation { bumpCache }").await.assert_graphql_ok();
    let third = app.graphql(r#"{ counter(name: "a") }"#).await.json()["data"]["counter"].clone();
    assert_ne!(first, third, "@clearCache retires the cached value");

    app.graphql("{ user(id: 1) { cachedShout } }")
        .await
        .assert_json_path("data.user.cachedShout", "TAYLOR");
    app.graphql(r#"mutation { renameUser(id: 1, name: "Tay") { id } }"#)
        .await
        .assert_graphql_ok();
    app.graphql("{ user(id: 1) { cachedShout } }")
        .await
        .assert_json_path("data.user.cachedShout", "TAY");
}

#[laravel::test]
async fn cache_control_headers() {
    let app = common::app().await;

    let response = app.graphql("{ publicPosts { id title } }").await;
    assert_eq!(response.header("cache-control"), Some("max-age=60, public"));

    let user = common::user(&app, 1).await;
    let response = app.graphql("{ privateMe { id } }").acting_as(&user).await;
    assert_eq!(response.header("cache-control"), Some("max-age=30, private"));

    let response = app.graphql("{ user(id: 1) { id } }").await;
    assert_eq!(response.header("cache-control"), Some("no-cache, private"));
}

#[laravel::test]
async fn cache_control_respects_the_recursion_limit() {
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

    let schema = Lighthouse::new()
        .schema_sdl(
            r#"type Query {
                ping: Int @field(resolver: "Ping") @cacheControl(maxAge: 60)
                node: Query @field(resolver: "Node") @cacheControl(maxAge: 60)
            }"#,
        )
        .resolver("Ping", |_| async { Ok(json!(1)) })
        .resolver("Node", |_| async { Ok(json!(null)) });
    let app = common::configure_with(LighthouseServiceProvider::new(schema)).create();
    let named = |spreads: usize| {
        let mut document = "{ ...F0 }".to_owned();
        for level in 0..spreads - 1 {
            document += &format!(" fragment F{level} on Query {{ ...F{} }}", level + 1);
        }
        document + &format!(" fragment F{} on Query {{ ping }}", spreads - 1)
    };
    let nested = |item: &str, depth| format!("{{ {}ping{} }}", item.repeat(depth), " }".repeat(depth));
    for (valid, too_deep) in [
        (named(32), named(33)),
        (nested("node { ", 32), nested("node { ", 33)),
        (nested("... on Query { ", 32), nested("... on Query { ", 33)),
    ] {
        let response = app.graphql(&valid).await;
        response.assert_ok().assert_graphql_ok();
        assert_eq!(response.header("cache-control"), Some("max-age=60, public"));

        let response = app.graphql(&too_deep).await;
        response.assert_graphql_error_message("The recursion depth of the query cannot be greater than `32`");
        assert_eq!(response.header("cache-control"), None, "{too_deep}");
    }
}

#[laravel::test]
async fn uploads_through_multipart_requests() {
    let app = common::app().await;
    let disk = app
        .scope(async || storage::fake("local"))
        .await
        .expect("the local disk should be faked");

    let response = app
        .post("/graphql")
        .attach("0", Attachment::from_data(b"avatar bytes".to_vec(), "avatar.txt"))
        .form([
            (
                "operations",
                r#"{ "query": "mutation ($file: Upload!) { uploadAvatar(file: $file) }", "variables": { "file": null } }"#,
            ),
            ("map", r#"{ "0": ["variables.file"] }"#),
        ])
        .await;
    response.assert_ok().assert_graphql_ok();

    let path = response.json()["data"]["uploadAvatar"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(path.starts_with("avatars/"), "{path}");
    app.scope(async || {
        disk.assert_exists(&path).await;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}

#[laravel::test]
async fn cache_keys_choose_the_identifying_field() {
    let app = common::app().await;

    app.graphql("{ countries { cachedUserCount } }")
        .await
        .assert_json_path("data.countries.0.cachedUserCount", 2);

    app.scope(async || {
        laravel::db::table("users")
            .insert(laravel::db::values! { name: "Late", email: "late@example.com", password: "x", country_id: 1 })
            .await
    })
    .await
    .unwrap();

    app.graphql("{ countries { cachedUserCount } }")
        .await
        .assert_json_path("data.countries.0.cachedUserCount", 2);

    // The cache key of a Country is its name (`@cacheKey`), so clearing by name retires it.
    app.graphql(r#"mutation { touchCountry(name: "Turkey") }"#)
        .await
        .assert_graphql_ok();
    app.graphql("{ countries { cachedUserCount } }")
        .await
        .assert_json_path("data.countries.0.cachedUserCount", 3);
}

#[laravel::test]
async fn where_auth_limits_rows_to_the_signed_in_user() {
    let app = common::app().await;

    let response = app.graphql("{ myPosts { id } }").await;
    response.assert_graphql_ok();
    assert!(ids(&response, "data.myPosts").is_empty());

    let abigail = common::user(&app, 2).await;
    let response = app.graphql("{ myPosts { id } }").acting_as(&abigail).await;
    assert_eq!(ids(&response, "data.myPosts"), ["3", "4"]);
}

#[laravel::test]
async fn registered_where_operator_preserves_nested_related_and_paginated_constraints() {
    use laravel::db::{self, values};
    use laravel_lighthouse::query::{Condition, Operator};
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let callback_calls = std::sync::Arc::clone(&calls);
    let lighthouse = Lighthouse::new()
        .schema_sdl(
            r#"
        type Query {
            posts(where: _ @whereConditions(columns: ["votes", "published"])): [Post!]!
                @paginate(defaultCount: 1, scopes: ["published"]) @where(key: "user_id", value: 1)
                @orderBy(column: "id", direction: DESC)
            users(where: _ @whereConditions): [User!]! @all @orderBy(column: "id")
            usersHaving(hasPosts: _ @whereHasConditions(relation: "posts", columns: ["votes", "published"])): [User!]!
                @paginate(defaultCount: 10) @orderBy(column: "id")
        }
        type User { id: ID! posts: [Post!]! @hasMany }
        type Post { id: ID! }
    "#,
        )
        .where_operator("DOUBLE_GT", move |column, value| {
            callback_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let value = value
                .and_then(serde_json::Value::as_i64)
                .and_then(|value| value.checked_mul(2))
                .ok_or_else(|| laravel_lighthouse::Error::client("DOUBLE_GT requires an integer."))?;
            Ok(Condition::compare(column, Operator::Gt, value))
        })
        .scope("Post", "published", |query, _| {
            query.where_eq("published", true);
        })
        .global_scope("Post", "visible", |query| {
            query.filter(Condition::compare("id", Operator::Ne, 3));
            query.filter(Condition::compare("id", Operator::Ne, 6));
            query.filter(Condition::compare("id", Operator::Ne, 10));
        });
    let app = common::app_from(common::configure_with(
        LighthouseServiceProvider::new(lighthouse)
            .model::<common::User>()
            .model::<common::Post>(),
    ))
    .await;
    app.scope(async || {
        db::table("posts")
            .insert([
                values! { user_id: 1, title: "Twelve", votes: 12, published: true },
                values! { user_id: 1, title: "Hidden fourteen", votes: 14, published: true },
                values! { user_id: 1, title: "Sixteen", votes: 16, published: true },
                values! { user_id: 1, title: "Unpublished alternative", votes: 999, published: false },
                values! { user_id: 2, title: "Other parent alternative", votes: 12, published: true },
                values! { user_id: 3, title: "Only hidden match", votes: 12, published: true },
            ])
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    app.graphql(
        r#"{
        posts(first: 1, page: 2, where: {AND: [
            {column: VOTES, operator: DOUBLE_GT, value: 5},
            {OR: [{column: VOTES, value: 5}, {column: VOTES, value: 12},
                {column: VOTES, value: 16}, {column: VOTES, value: 999}]}
        ]}) {data {id} paginatorInfo {total count currentPage}}
        users(where: {HAS: {relation: "posts", condition: {AND: [
            {column: "votes", operator: DOUBLE_GT, value: 5}, {column: "published", value: true}
        ]}}}) {id}
        usersHaving(hasPosts: {AND: [
            {column: VOTES, operator: DOUBLE_GT, value: 5}, {column: PUBLISHED, value: true}
        ]}) {data {id} paginatorInfo {total count}}
    }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data",
        json!({
            "posts": {"data":[{"id":"5"}],"paginatorInfo":{"total":2,"count":1,"currentPage":2}},
            "users":[{"id":"1"},{"id":"2"}],
            "usersHaving":{"data":[{"id":"1"},{"id":"2"}],"paginatorInfo":{"total":2,"count":2}}
        }),
    );
    for (query, message) in [
        (
            "{users(where: {HAS: {relation: \"posts\", operator: DOUBLE_GT, amount: 1}}) {id}}",
            "The operator DOUBLE_GT is not supported.",
        ),
        (
            "{posts(where: {column: VOTES, operator: DOUBLE_GT, value: \"bad\"}) {data {id}}}",
            "DOUBLE_GT requires an integer.",
        ),
    ] {
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        let response = app.graphql(query).await;
        response.assert_graphql_error_message(message);
        assert!(response.json()["data"].is_null(), "{}", response.json());
        if query.contains("amount: 1") {
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), before);
        }
    }
}
