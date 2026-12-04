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
