//! Relation directives and N+1 batching: @belongsTo, @hasOne, @hasMany (plain and paginated), @belongsToMany,
//! @count and @aggregate on relations.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::db;
use laravel::testing::prelude::*;
use laravel_lighthouse::{AssertsGraphQL, MakesGraphQLRequests};

#[laravel::test]
async fn belongs_to_has_many_has_one_and_belongs_to_many() {
    let app = common::app().await;

    app.graphql(
        "{ allUsers(ids: [1, 2]) {
            id
            posts(orderBy: [{ column: VOTES, order: DESC }]) { id author { name } }
            latestPost { id }
            roles { name }
        } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.allUsers",
        json!([
            {
                "id": "2",
                "posts": [{ "id": "3", "author": { "name": "Abigail" } }, { "id": "4", "author": { "name": "Abigail" } }],
                "latestPost": { "id": "3" },
                "roles": [{ "name": "author" }]
            },
            {
                "id": "1",
                "posts": [{ "id": "1", "author": { "name": "Taylor" } }, { "id": "2", "author": { "name": "Taylor" } }],
                "latestPost": { "id": "1" },
                "roles": [{ "name": "editor" }, { "name": "author" }]
            }
        ]),
    );

    app.graphql("{ user(id: 3) { posts { id } roles { id } latestPost { id } postsCount totalVotes } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.user",
            json!({ "posts": [], "roles": [], "latestPost": null, "postsCount": 0, "totalVotes": null }),
        );
}

#[laravel::test]
async fn limit_on_relation_arguments_applies_per_parent() {
    let app = common::app().await;

    app.graphql("{ allUsers(ids: [1, 2]) { id posts(first: 1, orderBy: [{ column: VOTES, order: ASC }]) { id } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.allUsers",
            json!([{ "id": "2", "posts": [{ "id": "4" }] }, { "id": "1", "posts": [{ "id": "2" }] }]),
        );
}

#[laravel::test]
async fn paginated_relations_and_relation_counts() {
    let app = common::app().await;

    app.graphql(
        "{ user(id: 1) {
            pagedPosts(page: 2, first: 1) { paginatorInfo { total currentPage lastPage } data { id } }
            postsCount
            totalVotes
        } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.user",
        json!({
            "pagedPosts": { "paginatorInfo": { "total": 2, "currentPage": 2, "lastPage": 2 }, "data": [{ "id": "2" }] },
            "postsCount": 2,
            "totalVotes": 15
        }),
    );

    // `defaultCount: 2` on the relation applies without `first`.
    app.graphql("{ user(id: 2) { pagedPosts { paginatorInfo { perPage count } } } }")
        .await
        .assert_json_path(
            "data.user.pagedPosts.paginatorInfo",
            json!({ "perPage": 2, "count": 2 }),
        );
}

#[laravel::test]
async fn paginated_has_many_matches_the_per_parent_queries() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { users: [User!]! @all @orderBy(column: "id") }
        type User {
            id: ID!
            paged(min: Int @where(key: "votes", operator: ">="), orderBy: _ @orderBy(columns: ["votes"])): [Post!]!
                @hasMany(type: PAGINATOR, scopes: ["published"], defaultCount: 2, maxCount: 3)
                @orderBy(column: "id", direction: DESC)
            simple: [Post!]! @hasMany(type: SIMPLE, scopes: ["published"]) @orderBy(column: "id")
            connection: [Post!]! @hasMany(type: CONNECTION, scopes: ["published"]) @orderBy(column: "id")
            qualified: [Post!]! @hasMany(type: PAGINATOR, scopes: ["published"]) @orderBy(column: "posts.id", direction: DESC)
            # The column deliberately does not exist. A count for first: 0 skips ordering.
            countOnly: [Post!]! @hasMany(type: PAGINATOR) @orderBy(column: "unused_order")
            tied: [Post!]! @hasMany(type: PAGINATOR, scopes: ["published"]) @orderBy(column: "votes", direction: DESC)
        }
        type Post { id: ID! title: String! }
        "#,
    );
    let make_app = |batching| {
        let provider = laravel_lighthouse::LighthouseServiceProvider::new(lighthouse.clone())
            .model::<common::User>()
            .model::<common::Post>();
        common::app_from(common::configure_with(provider).with_env("LIGHTHOUSE_BATCHLOAD_RELATIONS", batching))
    };
    let batched = make_app("true").await;
    let unbatched = make_app("false").await;
    for app in [&batched, &unbatched] {
        app.scope(async || {
            db::table("posts")
                .insert([
                    db::values! { user_id: 1, title: "Five", votes: 25, published: true },
                    db::values! { user_id: 1, title: "Six", votes: 25, published: true },
                    db::values! { user_id: 1, title: "Seven", votes: 30, published: true },
                ])
                .await?;
            db::table("posts")
                .filter(db::col("id").eq(1))
                .update(db::values! { deleted_at: "2026-03-01 00:00:00" })
                .await?;
            // SQLite can scan this index backwards on an individual parent's descending query.
            db::default_connection()?
                .query("CREATE INDEX posts_by_user_votes ON posts(user_id, votes)")
                .statement()
                .await?;
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
    }

    let query = r#"{
        users {
            id
            ordered: paged(orderBy: [{ column: VOTES, order: ASC }]) {
                data { id title }
                paginatorInfo { total count currentPage lastPage perPage firstItem lastItem hasMorePages }
            }
            filtered: paged(min: 30) { data { id } paginatorInfo { total } }
            second: paged(first: 1, page: 2) { data { id } paginatorInfo { total currentPage lastPage hasMorePages } }
            beyond: paged(first: 1, page: 15) { data { id } paginatorInfo { total count lastPage hasMorePages } }
            zero: paged(first: 0) { data { id } paginatorInfo { total count lastPage } }
            simple(first: 2) { data { id } paginatorInfo { count hasMorePages } }
            last: simple(first: 2, page: 2) { data { id } paginatorInfo { count hasMorePages } }
            simpleZero: simple(first: 0) { data { id } paginatorInfo { hasMorePages } }
            qualified(first: 1) { data { id } paginatorInfo { total } }
            countOnly(first: 0) { data { id } paginatorInfo { total } }
            tied(first: 1, page: 2) { data { id } paginatorInfo { total } }
            connection(first: 1, after: "MQ==") {
                edges { cursor node { id } }
                pageInfo { total count currentPage lastPage hasNextPage hasPreviousPage startCursor endCursor }
            }
            empty: connection(first: 0) { edges { cursor } pageInfo { total hasNextPage } }
        }
    }"#;
    let expected = unbatched.graphql(query).await;
    let actual = batched.graphql(query).await;
    assert_eq!(actual.assert_graphql_ok().json(), expected.assert_graphql_ok().json());

    actual
        .assert_json_path(
            "data.users.0.ordered.data",
            json!([{ "id": "6", "title": "Six" }, { "id": "5", "title": "Five" }]),
        )
        .assert_json_path("data.users.0.filtered.data", json!([{ "id": "7" }]))
        .assert_json_path("data.users.0.beyond.paginatorInfo.total", 3)
        .assert_json_path("data.users.0.simple.paginatorInfo.hasMorePages", true)
        .assert_json_path("data.users.0.last.paginatorInfo.hasMorePages", false)
        .assert_json_path("data.users.0.qualified.data", json!([{ "id": "7" }]))
        .assert_json_path("data.users.0.connection.edges.0.node.id", "6")
        .assert_json_path("data.users.1.second.data", json!([]))
        .assert_json_path("data.users.1.second.paginatorInfo.total", 1)
        .assert_json_path("data.users.2.second.paginatorInfo.total", 0);

    batched
        .graphql("{ users { paged(first: 4) { data { id } } } }")
        .await
        .assert_graphql_error_message("Maximum number of 3 requested items exceeded, got 4. Fetch smaller chunks.");
}

#[laravel::test]
async fn pivot_aggregates_preserve_duplicate_links_and_ignore_missing_numbers() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { allUsers: [User!]! @all @orderBy(column: "id") }
        type User {
            id: ID!
            membershipCount: Int! @count(relation: "roles")
            scoreCount: Int! @count(relation: "roles", columns: ["score"])
            distinctScoreCount: Int! @count(relation: "roles", columns: ["score"], distinct: true)
            distinctLinkCount: Int! @count(relation: "roles", columns: ["pivot"], distinct: true)
            scoreSum: Float @aggregate(relation: "roles", column: "score", function: SUM)
            scoreAvg: Float @aggregate(relation: "roles", column: "score", function: AVG)
            scoreMin: Float @aggregate(relation: "roles", column: "score", function: MIN)
            scoreMax: Float @aggregate(relation: "roles", column: "score", function: MAX)
            roles: [Role!]! @belongsToMany
        }
        type Role { id: ID! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::User>(),
    ))
    .await;

    app.scope(async || {
        let db = db::default_connection()?;
        db.query("ALTER TABLE roles ADD COLUMN score TEXT").statement().await?;
        db.query("UPDATE roles SET score = '1' WHERE id = 1").statement().await?;
        db.query("INSERT INTO roles (name, score) VALUES ('number', '3'), ('text', 'not-a-number')")
            .statement()
            .await?;

        // Role 2 is shared and has a null score. Role 3 has two identical links and one with a different label.
        db.query("ALTER TABLE role_user ADD COLUMN label TEXT").statement().await?;
        db.query("INSERT INTO role_user (user_id, role_id, label) VALUES (1, 3, 'a'), (1, 3, 'a'), (1, 3, 'b'), (1, 4, NULL)")
            .statement()
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    app.graphql(
        "{ allUsers { id membershipCount scoreCount distinctScoreCount distinctLinkCount scoreSum scoreAvg scoreMin scoreMax } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.allUsers",
        json!([
            { "id": "1", "membershipCount": 6, "scoreCount": 5, "distinctScoreCount": 3, "distinctLinkCount": 5,
              "scoreSum": 10, "scoreAvg": 2.5, "scoreMin": 1, "scoreMax": 3 },
            { "id": "2", "membershipCount": 1, "scoreCount": 0, "distinctScoreCount": 0, "distinctLinkCount": 1,
              "scoreSum": null, "scoreAvg": null, "scoreMin": null, "scoreMax": null },
            { "id": "3", "membershipCount": 0, "scoreCount": 0, "distinctScoreCount": 0, "distinctLinkCount": 0,
              "scoreSum": null, "scoreAvg": null, "scoreMin": null, "scoreMax": null }
        ]),
    );
}

#[laravel::test]
async fn paginated_belongs_to_many_keeps_each_parents_pivot() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { users: [User!]! @all @orderBy(column: "id") }
        type User {
            roles: [Role!]! @belongsToMany @orderBy(column: "id")
            paged: [Role!]! @belongsToMany(relation: "roles", type: PAGINATOR) @orderBy(column: "id")
            simple: [Role!]! @belongsToMany(relation: "roles", type: SIMPLE) @orderBy(column: "id")
            connection: [Role!]! @belongsToMany(relation: "roles", type: CONNECTION) @orderBy(column: "id")
        }
        type Role { id: ID! pivot: Membership }
        type Membership { label: String! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::User>(),
    ))
    .await;
    app.scope(async || {
        let db = db::default_connection()?;
        db.query("ALTER TABLE role_user ADD COLUMN label TEXT")
            .statement()
            .await?;
        db.query("UPDATE role_user SET label = 'link-' || user_id || '-' || role_id")
            .statement()
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    let response = app
        .graphql(
            "{
            users {
                roles { id pivot { label } }
                paged(first: 1) { data { id pivot { label } } paginatorInfo { total } }
                second: paged(first: 1, page: 2) { data { id pivot { label } } }
                simple(first: 1) { data { id pivot { label } } paginatorInfo { hasMorePages } }
                connection(first: 1) { edges { node { id pivot { label } } } }
            }
        }",
        )
        .await;
    response.assert_graphql_ok();
    let body = response.json();
    let users = &body["data"]["users"];
    // Both users have role 2, but the membership is different.
    let shared = json!({"id":"2", "pivot":{"label":"link-1-2"}});
    assert_eq!(users[0]["roles"][1], shared);
    assert_eq!(users[0]["second"]["data"], json!([shared]));
    assert_eq!(users[0]["paged"]["paginatorInfo"]["total"], 2);
    assert_eq!(users[0]["simple"]["paginatorInfo"]["hasMorePages"], true);
    for (i, label) in [(0, "link-1-1"), (1, "link-2-2")] {
        let first = &users[i]["roles"][0];
        assert_eq!(first["pivot"]["label"], label);
        assert_eq!(&users[i]["paged"]["data"][0], first);
        assert_eq!(&users[i]["simple"]["data"][0], first);
        assert_eq!(&users[i]["connection"]["edges"][0]["node"], first);
    }
    assert_eq!(users[2]["paged"]["data"], json!([]));
}

#[laravel::test]
async fn repeated_pivot_links_count_as_separate_memberships() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { user(id: ID! @eq): User @find }
        type User {
            roles: [Role!]! @belongsToMany(type: PAGINATOR, table: "memberships",
                foreignPivotKey: "member", relatedPivotKey: "role", relatedKey: "name")
            simple: [Role!]! @belongsToMany(type: SIMPLE, table: "memberships",
                foreignPivotKey: "member", relatedPivotKey: "role", relatedKey: "name")
        }
        type Role { name: String! pivot: Membership! }
        type Membership { label: String! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::User>(),
    ))
    .await;
    app.scope(async || {
        let db = db::default_connection()?;
        db.query("CREATE TABLE memberships (member INTEGER, role TEXT, label TEXT)")
            .statement()
            .await?;
        db.query("INSERT INTO memberships VALUES (1, 'editor', 'a'), (1, 'editor', 'b'), (1, 'absent', 'c')")
            .statement()
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    let response = app
        .graphql(
            "{ user(id: 1) {
            first: roles(first: 1) { data { pivot { label } } paginatorInfo { total } }
            next: roles(first: 1, page: 2) { data { pivot { label } } }
            simple(first: 0) { data { name } paginatorInfo { hasMorePages } }
        } }",
        )
        .await;
    response
        .assert_graphql_ok()
        .assert_json_path("data.user.first.paginatorInfo.total", 2)
        .assert_json_path(
            "data.user.simple",
            json!({"data": [], "paginatorInfo": {"hasMorePages": false}}),
        );
    let body = response.json();
    let mut labels = ["first", "next"].map(|page| {
        let data = body["data"]["user"][page]["data"].as_array().unwrap();
        assert_eq!(data.len(), 1);
        data[0]["pivot"]["label"].as_str().unwrap()
    });
    labels.sort_unstable();
    assert_eq!(labels, ["a", "b"]);
}

#[laravel::test]
async fn relations_are_batched_instead_of_one_query_per_parent() {
    let app = common::app().await;
    let queries = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&queries);
    let counting = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let enabled = Arc::clone(&counting);

    app.scope(async || {
        db::listen(move |_| {
            if enabled.load(Ordering::SeqCst) {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    // The first request reads the table columns once; count the queries of a warm request.
    app.graphql("{ allUsers { id } }").await.assert_graphql_ok();
    counting.store(true, Ordering::SeqCst);
    app.graphql("{ allUsers { posts { author { roles { name } } } postsCount } }")
        .await
        .assert_graphql_ok();
    counting.store(false, Ordering::SeqCst);

    // One query per relation level (users, posts, authors, role_user, roles) plus the grouped counts, which the
    // batch window may split in two. Without batching this query costs about twenty.
    let total = queries.load(Ordering::SeqCst);
    assert!(total <= 8, "expected batched relation queries, got {total}");
}

#[laravel::test]
async fn batching_can_be_turned_off() {
    let app = common::app_from(common::configure().with_env("LIGHTHOUSE_BATCHLOAD_RELATIONS", "false")).await;

    app.graphql("{ allUsers(ids: [1]) { posts { id author { name } } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path(
            "data.allUsers.0.posts",
            json!([{ "id": "1", "author": { "name": "Taylor" } }, { "id": "2", "author": { "name": "Taylor" } }]),
        );
}

// Partial PAGINATOR port of nuwave/lighthouse v6.77.1 (66fcd2d85abd64891ffed227ab884c2ce174ed7f),
// MorphManyDirectiveTest::testQueryMorphManyPaginator; adds morph isolation and ordered paging.
#[laravel::test]
async fn explicit_morph_many_paginator_keeps_parent_and_type_scope() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query {
            post(id: ID! @eq): Post @find
            user(id: ID! @eq): User @find
        }
        type Post {
            id: ID!
            remarks: [Comment!]! @morphMany(type: PAGINATOR, morphName: "commentable") @orderBy(column: "id", direction: DESC)
        }
        type User {
            id: ID!
            remarks: [Comment!]! @morphMany(type: PAGINATOR, morphName: "commentable") @orderBy(column: "id", direction: DESC)
        }
        type Comment { id: ID! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
            .model::<common::Post>()
            .model::<common::User>(),
    ))
    .await;
    app.scope(async || {
        db::table("comments")
            .insert([
                laravel::db::values! { id: 3, body: "Second", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 4, body: "Third", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 5, body: "Same key, other type", commentable_id: 1, commentable_type: "user" },
                laravel::db::values! { id: 6, body: "Other parent", commentable_id: 3, commentable_type: "post" },
            ])
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("the morph pagination fixtures should be inserted");

    app.graphql(
        "{ post(id: 1) { remarks(first: 1, page: 2) { data { id } paginatorInfo { total currentPage lastPage } } }
           user(id: 1) { remarks(first: 1) { data { id } paginatorInfo { total currentPage lastPage } } } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data",
        json!({
            "post": { "remarks": { "data": [{ "id": "3" }], "paginatorInfo": { "total": 3, "currentPage": 2, "lastPage": 3 } } },
            "user": { "remarks": { "data": [{ "id": "5" }], "paginatorInfo": { "total": 1, "currentPage": 1, "lastPage": 1 } } }
        }),
    );
}

#[laravel::test]
async fn morph_many_paginator_defaults_and_limits_follow_directive_then_config() {
    let lighthouse = common::lighthouse()
        .scope("Comment", "visible", |query, _| {
            query.where_eq("body", "visible");
        })
        .schema_sdl(
            r#"
            type Query { post(id: ID! @eq): Post @find }
            type Post {
                remarks: [Comment!]! @morphMany(type: PAGINATOR, morphName: "commentable", scopes: ["visible"], defaultCount: 1, maxCount: 3) @orderBy(column: "id", direction: DESC)
                configured: [Comment!]! @morphMany(type: PAGINATOR, morphName: "commentable", scopes: ["visible"]) @orderBy(column: "id", direction: DESC)
                nullConfigured: [Comment!]! @morphMany(type: PAGINATOR, morphName: "commentable", scopes: ["visible"], defaultCount: null, maxCount: null) @orderBy(column: "id", direction: DESC)
            }
            type Comment { id: ID! }
            "#,
        );
    let app = common::app_from(
        common::configure_with(laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::Post>())
            .with_env("LIGHTHOUSE_PAGINATION_DEFAULT_COUNT", "2")
            .with_env("LIGHTHOUSE_PAGINATION_MAX_COUNT", "2"),
    )
    .await;
    app.scope(async || {
        db::table("comments")
            .insert([
                laravel::db::values! { id: 3, body: "visible", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 4, body: "visible", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 5, body: "visible", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 6, body: "hidden", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 7, body: "visible", commentable_id: 1, commentable_type: "user" },
                laravel::db::values! { id: 8, body: "visible", commentable_id: 3, commentable_type: "post" },
            ])
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("the scoped morph pagination fixtures should be inserted");

    app.graphql(
        "{ post(id: 1) {
            remarks { data { id } paginatorInfo { total perPage } }
            configured { data { id } paginatorInfo { total perPage } }
            nullConfigured { data { id } paginatorInfo { total perPage } }
            override: remarks(first: 3) { data { id } paginatorInfo { total perPage } }
        } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.post",
        json!({
            "remarks": { "data": [{ "id": "5" }], "paginatorInfo": { "total": 3, "perPage": 1 } },
            "configured": { "data": [{ "id": "5" }, { "id": "4" }], "paginatorInfo": { "total": 3, "perPage": 2 } },
            "nullConfigured": { "data": [{ "id": "5" }, { "id": "4" }], "paginatorInfo": { "total": 3, "perPage": 2 } },
            "override": { "data": [{ "id": "5" }, { "id": "4" }, { "id": "3" }], "paginatorInfo": { "total": 3, "perPage": 3 } }
        }),
    );
    for (field, first, message) in [
        (
            "remarks",
            4,
            "Maximum number of 3 requested items exceeded, got 4. Fetch smaller chunks.",
        ),
        (
            "configured",
            3,
            "Maximum number of 2 requested items exceeded, got 3. Fetch smaller chunks.",
        ),
        (
            "nullConfigured",
            3,
            "Maximum number of 2 requested items exceeded, got 3. Fetch smaller chunks.",
        ),
        (
            "remarks",
            -1,
            "Requested pagination amount must be non-negative, got -1.",
        ),
    ] {
        app.graphql(&format!(
            "{{ post(id: 1) {{ {field}(first: {first}) {{ data {{ id }} }} }} }}"
        ))
        .await
        .assert_graphql_error_message(message);
    }
}

#[laravel::test]
async fn morph_many_simple_and_connection_pagination_keep_parent_and_type_scope() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { post(id: ID! @eq): Post @find }
        type Post {
            id: ID!
            simple: [Comment!]! @morphMany(type: SIMPLE, morphName: "commentable") @orderBy(column: "id", direction: DESC)
            connection: [Comment!]! @morphMany(type: CONNECTION, morphName: "commentable") @orderBy(column: "id", direction: DESC)
        }
        type Comment { id: ID! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::Post>(),
    ))
    .await;
    app.scope(async || {
        db::table("comments")
            .insert([
                laravel::db::values! { id: 3, body: "Second", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 4, body: "Third", commentable_id: 1, commentable_type: "post" },
                laravel::db::values! { id: 5, body: "Same key, other type", commentable_id: 1, commentable_type: "user" },
                laravel::db::values! { id: 6, body: "Other parent", commentable_id: 3, commentable_type: "post" },
            ])
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("the morph pagination fixtures should be inserted");

    app.graphql(
        "{ post(id: 1) {
            simple(first: 2, page: 2) { data { id } paginatorInfo { currentPage hasMorePages } }
            connection(first: 2) { edges { node { id } } pageInfo { total hasNextPage } }
        } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.post",
        json!({
            "simple": { "data": [{ "id": "1" }], "paginatorInfo": { "currentPage": 2, "hasMorePages": false } },
            "connection": {
                "edges": [{ "node": { "id": "4" } }, { "node": { "id": "3" } }],
                "pageInfo": { "total": 3, "hasNextPage": true }
            }
        }),
    );
}

#[laravel::test]
async fn paginated_morph_to_many_and_inverse_keep_the_right_pivot_rows() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query {
            post(id: ID! @eq): Post @find
            tag(id: ID! @eq): Tag @find
        }
        type Post {
            id: ID!
            pivot: Taggable!
            paged: [Tag!]! @morphToMany(morphName: "taggable", type: PAGINATOR, defaultCount: 1) @orderBy(column: "id")
            simple: [Tag!]! @morphToMany(morphName: "taggable", type: SIMPLE) @orderBy(column: "id")
            connection: [Tag!]! @morphToMany(morphName: "taggable", type: CONNECTION) @orderBy(column: "id")
        }
        type Tag {
            id: ID!
            pivot: Taggable!
            paged: [Post!]! @morphedByMany(morphName: "taggable", type: PAGINATOR, defaultCount: 1) @orderBy(column: "id")
            simple: [Post!]! @morphedByMany(morphName: "taggable", type: SIMPLE) @orderBy(column: "id")
            connection: [Post!]! @morphedByMany(morphName: "taggable", type: CONNECTION) @orderBy(column: "id")
        }
        type Taggable { tag_id: ID! taggable_id: ID! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse).model::<common::Post>(),
    ))
    .await;
    app.scope(async || {
        // Same keys, different morph type. Tag 3 is excluded by the global scope.
        db::table("taggables")
            .insert([
                laravel::db::values! { tag_id: 1, taggable_id: 3, taggable_type: "user" },
                laravel::db::values! { tag_id: 3, taggable_id: 3, taggable_type: "post" },
                // Repeat the same link so both directions page memberships instead of distinct rows.
                laravel::db::values! { tag_id: 2, taggable_id: 2, taggable_type: "post" },
                laravel::db::values! { tag_id: 2, taggable_id: 2, taggable_type: "post" },
            ])
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    let tag = json!({"id": "2", "pivot": {"tag_id": "2", "taggable_id": "3"}});
    let post = json!({"id": "3", "pivot": {"tag_id": "1", "taggable_id": "3"}});
    app.graphql(
        r#"{
            post(id: 3) {
                paged(page: 2) { data { id pivot { tag_id taggable_id } } paginatorInfo { total } }
                simple(first: 1, page: 2) { data { id pivot { tag_id taggable_id } } paginatorInfo { hasMorePages } }
                connection(first: 1, after: "MQ==") { edges { node { id pivot { tag_id taggable_id } } } pageInfo { total hasNextPage } }
            }
            tag(id: 1) {
                paged(page: 2) { data { id pivot { tag_id taggable_id } } paginatorInfo { total } }
                simple(first: 1, page: 2) { data { id pivot { tag_id taggable_id } } paginatorInfo { hasMorePages } }
                connection(first: 1, after: "MQ==") { edges { node { id pivot { tag_id taggable_id } } } pageInfo { total hasNextPage } }
            }
        }"#,
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data",
        json!({
            "post": {
                "paged": {"data": [tag], "paginatorInfo": {"total": 2}},
                "simple": {"data": [tag], "paginatorInfo": {"hasMorePages": false}},
                "connection": {"edges": [{"node": tag}], "pageInfo": {"total": 2, "hasNextPage": false}}
            },
            "tag": {
                "paged": {"data": [post], "paginatorInfo": {"total": 2}},
                "simple": {"data": [post], "paginatorInfo": {"hasMorePages": false}},
                "connection": {"edges": [{"node": post}], "pageInfo": {"total": 2, "hasNextPage": false}}
            }
        }),
    );

    let empty = json!({"data": [], "paginatorInfo": {"hasMorePages": false}});
    app.graphql(
        "{
            post(id: 2) {
                simple(first: 0) { data { id } paginatorInfo { hasMorePages } }
                first: simple(first: 1) { data { id } paginatorInfo { hasMorePages } }
                paged(first: 0) { data { id } paginatorInfo { total } }
                connection(first: 0) { edges { node { id } } pageInfo { total } }
            }
            tag(id: 2) { simple(first: 0) { data { id } paginatorInfo { hasMorePages } } }
        }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data",
        json!({
            "post": {
                "simple": empty,
                "first": {"data": [{"id": "2"}], "paginatorInfo": {"hasMorePages": true}},
                "paged": {"data": [], "paginatorInfo": {"total": 2}},
                "connection": {"edges": [], "pageInfo": {"total": 2}}
            },
            "tag": {"simple": empty}
        }),
    );
}

#[laravel::test]
async fn paginated_has_many_through_applies_the_parent_and_scope_before_paging() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"
        type Query { country(id: ID! @eq): Country @find }
        type Country {
            paged: [Post!]! @hasManyThrough(through: "User", scopes: ["published"], type: PAGINATOR, defaultCount: 1, maxCount: 2)
                @orderBy(column: "id", direction: DESC)
            simple: [Post!]! @hasManyThrough(through: "User", scopes: ["published"], type: SIMPLE)
                @orderBy(column: "id", direction: DESC)
            connection: [Post!]! @hasManyThrough(through: "User", scopes: ["published"], type: CONNECTION)
                @orderBy(column: "id", direction: DESC)
        }
        type Post { id: ID! }
        "#,
    );
    let app = common::app_from(common::configure_with(
        laravel_lighthouse::LighthouseServiceProvider::new(lighthouse)
            .model::<common::User>()
            .model::<common::Post>(),
    ))
    .await;
    app.scope(async || {
        // User 3 has no country. User 2 now has two published posts in country 1.
        db::table("posts")
            .insert([
                laravel::db::values! { id: 5, user_id: 3, title: "Other author", published: true },
                laravel::db::values! { id: 6, user_id: 2, title: "Another post", published: true },
            ])
            .await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();

    app.graphql(
        "{ country(id: 1) {
            paged(page: 2) { data { id } paginatorInfo { total currentPage } }
            simple(first: 2, page: 2) { data { id } paginatorInfo { hasMorePages } }
            connection(first: 2) { edges { node { id } } pageInfo { total hasNextPage } }
        } }",
    )
    .await
    .assert_graphql_ok()
    .assert_json_path(
        "data.country",
        json!({
            "paged": {"data": [{"id": "3"}], "paginatorInfo": {"total": 3, "currentPage": 2}},
            "simple": {"data": [{"id": "1"}], "paginatorInfo": {"hasMorePages": false}},
            "connection": {
                "edges": [{"node": {"id": "6"}}, {"node": {"id": "3"}}],
                "pageInfo": {"total": 3, "hasNextPage": true}
            }
        }),
    );
    app.graphql("{ country(id: 1) { paged(first: 3) { data { id } } } }")
        .await
        .assert_graphql_error_message("Maximum number of 2 requested items exceeded, got 3. Fetch smaller chunks.");
}

#[laravel::test]
async fn paginated_has_many_sees_uncommitted_posts_in_the_callers_transaction() {
    use laravel::http::Request;
    use laravel_lighthouse::LighthouseServer;

    let app = common::app().await;
    app.scope(async || {
        let server = laravel::resolve::<LighthouseServer>().await?;
        let mut request = Request::from_http(laravel::axum::http::Request::new(laravel::axum::body::Body::empty()));
        let context = server.context(&mut request).await?;
        let query = "{ allUsers { id pagedPosts(first: 2) { data { id } paginatorInfo { total } } } }";

        // The context predates the transaction. Exercise both the first lookup and a subsequent one.
        for total in [1, 2] {
            let inside = db::transaction(async |_| {
                db::table("posts")
                    .insert(db::values! { user_id: 3, title: "New" })
                    .await?;
                Ok(server.execute(query, context.clone()).await)
            })
            .await?;
            let committed = server.execute(query, context.clone()).await;
            assert_eq!(
                committed["data"]["allUsers"][0]["pagedPosts"]["paginatorInfo"]["total"],
                total
            );
            assert_eq!(inside, committed);
        }
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
}
