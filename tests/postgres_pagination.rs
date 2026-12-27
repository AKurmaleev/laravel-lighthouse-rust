#![cfg(feature = "postgres")]

//! Runtime coverage for PostgreSQL relation pagination.
//!
//! Run against a fresh disposable database named `lighthouse_test` with
//! `LIGHTHOUSE_POSTGRES_TEST_URL` set. These tests are ignored in normal suites so
//! they never silently depend on a locally running database.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::http::Request;
use laravel::testing::prelude::*;
use laravel_lighthouse::LighthouseServer;
use laravel_lighthouse::{AssertsGraphQL, Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde_json::json;

#[path = "postgres_pagination/probe.rs"]
mod probe;
#[path = "postgres_pagination/via.rs"]
mod via;

fn test_database_url() -> String {
    let url = std::env::var("LIGHTHOUSE_POSTGRES_TEST_URL")
        .expect("set LIGHTHOUSE_POSTGRES_TEST_URL to a disposable database URL");
    let path = url
        .split(['?', '#'])
        .next()
        .and_then(|url| url.split_once("://"))
        .and_then(|(_, host)| host.split_once('/'))
        .map(|(_, database)| database);
    assert_eq!(
        path,
        Some("lighthouse_test"),
        "expected a fresh lighthouse_test database"
    );
    assert!(
        url.starts_with("postgres://") || url.starts_with("postgresql://"),
        "expected a PostgreSQL URL"
    );
    url
}

async fn postgres_app(provider: LighthouseServiceProvider, batching: &'static str) -> Application {
    app_with_pool(provider, batching, 4).await
}

async fn app_with_pool(provider: LighthouseServiceProvider, batching: &'static str, size: u32) -> Application {
    app_with_session(provider, batching, size, &[]).await
}

/// Builds an app against the explicitly guarded real-server URL. `session` runs on each new
/// connection. Fixture setup stays with each test so both apps share the same rows.
async fn app_with_session(
    provider: LighthouseServiceProvider,
    batching: &'static str,
    size: u32,
    session: &'static [&'static str],
) -> Application {
    let url = test_database_url();
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .with_config(move |config, _| {
            config.database.default = "postgres_test".into();
            let mut connection = ConnectionConfig::new(url.clone());
            connection.max_connections = size;
            for sql in session {
                connection = connection.initialize(*sql);
            }
            config.database.add_connection("postgres_test", connection);
        })
        .with_env("LIGHTHOUSE_BATCHLOAD_RELATIONS", batching)
        .create();

    app.scope(async || {
        let connection = db::default_connection()?;
        assert_eq!(connection.driver(), db::Driver::Postgres);
        connection.server_version().await?;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("the configured real database should be reachable");

    app
}

async fn assert_same_page(
    batched: &Application,
    unbatched: &Application,
    query: &str,
) -> laravel::testing::TestResponse {
    let expected = unbatched.graphql(query).await;
    let actual = batched.graphql(query).await;
    assert_eq!(actual.assert_graphql_ok().json(), expected.assert_graphql_ok().json());
    actual
}

async fn reads(app: &Application) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let counter = count.clone();
    app.scope(async move || {
        db::listen(move |info| {
            if info.read {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        });
    })
    .await;
    count
}

// Measure each relation and mode separately after schema discovery. Full response
// equality alone also passes if every request falls back to one lookup per parent.
async fn assert_batched(app: &Application, reference: &Application, fields: &[(&str, [&str; 3])]) {
    let actual = reads(app).await;
    let expected = reads(reference).await;
    for (root, modes) in fields {
        for (field, selection) in modes
            .iter()
            .zip(["data { id }", "data { id }", "edges { node { id } }"])
        {
            let query = format!("{{ {root} {{ {field}(first: 1) {{ {selection} }} }} }}");
            assert_same_page(app, reference, &query).await;
            let batch = actual.swap(0, Ordering::Relaxed);
            let per_parent = expected.swap(0, Ordering::Relaxed);
            // Root and page, plus the layout before the first page of a relation.
            assert!(
                batch <= 3 && batch < per_parent,
                "{root}.{field}: {batch} vs {per_parent} reads"
            );
        }
    }
}

fn direct_provider() -> LighthouseServiceProvider {
    let lighthouse = Lighthouse::new().schema_sdl(
        r#"
        type Query {
            users(n: Int @where(key: "id", operator: "<=")): [User]! @all @orderBy(column: "id")
            posts: [Post!]! @all @orderBy(column: "id")
        }
        type User {
            id: ID!
            numericLookup: [Post!]! @hasMany(type: PAGINATOR, localKey: "lookup", foreignKey: "user_id") @orderBy(column: "id")
            paged(minVotes: Int @where(key: "votes", operator: ">=")): [Post!]!
                @hasMany(type: PAGINATOR, scopes: ["published"])
                @orderBy(column: "id")
            simple: [Post!]! @hasMany(type: SIMPLE, scopes: ["published"]) @orderBy(column: "id", direction: DESC)
            connection: [Post!]! @hasMany(type: CONNECTION, scopes: ["published"]) @orderBy(column: "id")
            unsorted: [Post!]! @hasMany(type: PAGINATOR)
            tagged(tag: String @whereJsonContains(key: "tags")): [Post!] @hasMany(type: PAGINATOR) @orderBy(column: "id")
            ambiguous: [Post!]! @hasMany(type: PAGINATOR, scopes: ["published"]) @orderBy(column: "votes")
            comments(trashed: Trashed @trashed): [Comment!]! @morphMany(morphName: "commentable", type: PAGINATOR, scopes: ["published"]) @orderBy(column: "id")
            simpleComments(trashed: Trashed @trashed): [Comment!]! @morphMany(morphName: "commentable", type: SIMPLE, scopes: ["published"]) @orderBy(column: "id")
            connectionComments(trashed: Trashed @trashed): [Comment!]! @morphMany(morphName: "commentable", type: CONNECTION, scopes: ["published"]) @orderBy(column: "id")
        }
        type Post {
            id: ID!
            comments(trashed: Trashed @trashed): [Comment!]! @morphMany(morphName: "commentable", type: PAGINATOR, scopes: ["published"]) @orderBy(column: "id")
        }
        type Comment { id: ID! body: String! }
        "#,
    )
    .scope("Post", "published", |query, _| {
        query.where_eq("published", true);
    })
    .scope("Comment", "published", |query, _| {
        query.where_eq("published", true);
    });

    LighthouseServiceProvider::new(lighthouse)
}

async fn create_direct_fixture() -> laravel::Result<()> {
    let connection = db::default_connection()?;
    for sql in [
        "CREATE TABLE users (
            id BIGINT PRIMARY KEY, lookup BIGINT
        )",
        "CREATE TABLE posts (
            id BIGINT GENERATED BY DEFAULT AS IDENTITY (START 100) PRIMARY KEY, user_id BIGINT NOT NULL,
            votes INT NOT NULL, published BOOLEAN NOT NULL, deleted_at TIMESTAMP
        )",
        "CREATE INDEX posts_by_user_id ON posts (user_id, id)",
        "CREATE TABLE comments (
            id BIGINT PRIMARY KEY, body TEXT NOT NULL, commentable_id BIGINT, commentable_type VARCHAR(32),
            published BOOLEAN NOT NULL, deleted_at TIMESTAMP
        )",
        "CREATE INDEX comments_by_morph ON comments (commentable_type, commentable_id, id)",
        "INSERT INTO users VALUES (1, 7), (2, 7), (3, NULL), (4, NULL), (5, NULL), (6, NULL), (7, NULL), (8, NULL), (9, NULL), (10, NULL)",
        "INSERT INTO posts VALUES
            (1, 1, 5, TRUE, NULL), (2, 1, 10, TRUE, NULL),
            (3, 1, 15, FALSE, NULL), (4, 1, 20, TRUE, '2026-03-01 00:00:00'),
            (5, 2, 5, TRUE, NULL), (6, 7, 5, TRUE, NULL), (7, 2, 5, TRUE, NULL)",
        "ALTER TABLE posts ADD tags TEXT",
        "UPDATE posts SET tags = CASE id WHEN 1 THEN '[1]' WHEN 5 THEN 'bad json' END",
        "INSERT INTO comments (id, body, commentable_id, commentable_type, published, deleted_at) VALUES
            (1, 'user first', 1, 'user', TRUE, NULL), (2, 'post first', 1, 'post', TRUE, NULL),
            (3, 'user second', 1, 'user', TRUE, NULL), (4, 'user hidden', 1, 'user', FALSE, NULL),
            (5, 'user deleted', 1, 'user', TRUE, '2026-03-01 00:00:00'),
            (6, 'same id other type', 1, 'post', TRUE, NULL)",
    ] {
        connection.query(sql).unprepared().await?;
    }
    Ok(())
}

#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn direct_relation_pages_match_the_real_server_reference() {
    let batched = postgres_app(direct_provider(), "true").await;
    let unbatched = postgres_app(direct_provider(), "false").await;
    batched.scope(create_direct_fixture).await.unwrap();

    let query = r#"{
        users {
            id
            numericLookup(first: 1) { data { id } paginatorInfo { total } }
            first: paged(minVotes: 5, first: 1) { data { id } paginatorInfo { total count currentPage lastPage } }
            beyond: paged(first: 2, page: 8) { data { id } paginatorInfo { total count lastPage } }
            zero: paged(first: 0) { data { id } paginatorInfo { total count } }
            simple(first: 1) { data { id } paginatorInfo { hasMorePages } }
            connection(first: 1, after: "MQ==") { edges { node { id } } pageInfo { total count currentPage lastPage hasNextPage } }
            ambiguous(first: 1) { data { id } paginatorInfo { total } }
            comments(first: 1) { data { id body } paginatorInfo { total } }
            withDeleted: comments(trashed: WITH, first: 10) { data { id } paginatorInfo { total } }
            simpleComments(first: 1) { data { id } paginatorInfo { hasMorePages } }
            connectionComments(first: 1) { edges { node { id } } pageInfo { total hasNextPage } }
        }
        posts { id comments(first: 1) { data { id body } paginatorInfo { total } } }
    }"#;
    let response = assert_same_page(&batched, &unbatched, query).await;
    response
        .assert_json_path("data.users.0.simple.data", json!([{ "id": "2" }]))
        .assert_json_path("data.users.0.first.data", json!([{ "id": "1" }]))
        .assert_json_path("data.users.0.first.paginatorInfo.total", 2)
        .assert_json_path("data.users.0.beyond.data", json!([]))
        .assert_json_path("data.users.0.beyond.paginatorInfo.total", 2)
        .assert_json_path("data.users.0.zero.data", json!([]))
        .assert_json_path("data.users.0.zero.paginatorInfo.total", 2)
        .assert_json_path("data.users.0.comments.paginatorInfo.total", 2)
        .assert_json_path("data.users.0.withDeleted.paginatorInfo.total", 3)
        .assert_json_path("data.users.1.comments.paginatorInfo.total", 0)
        .assert_json_path("data.users.0.numericLookup.data", json!([{ "id": "6" }]))
        .assert_json_path("data.users.1.numericLookup.data", json!([{ "id": "6" }]))
        .assert_json_path("data.users.2.numericLookup.data", json!([]))
        .assert_json_path("data.posts.0.comments.paginatorInfo.total", 2);

    assert_batched(
        &batched,
        &unbatched,
        &[
            ("users", ["paged", "simple", "connection"]),
            ("users", ["comments", "simpleComments", "connectionComments"]),
        ],
    )
    .await;
    // JSON errors must stay on the original parent, even for an otherwise batchable order.
    let tagged = r#"{ users { id tagged(tag: "one", first: 1) { data { id } } } }"#;
    let actual = batched.graphql(tagged).await.json();
    assert_eq!(actual, unbatched.graphql(tagged).await.json());
    assert_eq!(actual["errors"][0]["path"], json!(["users", 1, "tagged"]));
    assert!(actual["data"]["users"][0]["tagged"].is_object(), "{actual}");
    let count = reads(&batched).await;
    for field in ["unsorted", "ambiguous"] {
        let q = format!("{{ users {{ {field}(first: 1) {{ data {{ id }} }} }} }}");
        assert_same_page(&batched, &unbatched, &q).await;
        assert!(count.swap(0, Ordering::Relaxed) >= 21);
    }
    assert_batch_sizes(&batched, &unbatched).await;
    assert_transaction(&batched).await;
    assert_layout_changes(&batched, &unbatched).await;
}

async fn assert_transaction(batched: &Application) {
    // The loader must not leave the caller’s transaction to read the page.
    let (server, context) = batched
        .scope(async || {
            let server = laravel::resolve::<LighthouseServer>().await?;
            let mut request = Request::from_http(laravel::axum::http::Request::new(laravel::axum::body::Body::empty()));
            let context = server.context(&mut request).await?;
            Ok::<_, laravel::Error>((server, context))
        })
        .await
        .unwrap();
    let joined = Arc::new(AtomicUsize::new(0));
    let observed = joined.clone();
    let rollback = batched
        .scope(async || {
            db::listen(move |info| {
                if info.read && info.joined_transaction && info.sql.contains("from \"posts\"") {
                    assert_eq!(info.connection, "postgres_test");
                    assert!(!info.sql.contains("__lighthouse_"));
                    observed.fetch_add(1, Ordering::Relaxed);
                }
            });
            db::transaction(async |_| {
                db::table("posts")
                    .insert(db::values! { user_id: 3, votes: 1, published: true })
                    .await?;
                let inside = server
                    .execute(
                        "{ users(n: 6) { id paged(first: 1) { data { id } paginatorInfo { total } } } }",
                        context,
                    )
                    .await;
                assert_eq!(inside["data"]["users"][2]["paged"]["paginatorInfo"]["total"], 1);
                Err::<(), laravel::Error>(std::io::Error::other("roll back the fixture").into())
            })
            .await
        })
        .await
        .unwrap_err();
    assert_eq!(joined.load(Ordering::Relaxed), 12);
    assert_eq!(rollback.to_string(), "roll back the fixture");
    assert!(
        !batched
            .scope(async || db::table("posts").filter(db::col("user_id").eq(3)).exists().await)
            .await
            .unwrap()
    );
}

async fn assert_batch_sizes(batched: &Application, reference: &Application) {
    batched
        .scope(async || {
            let db = db::default_connection()?;
            for sql in [
                "INSERT INTO users (id) SELECT generate_series(11, 1001)",
                "INSERT INTO posts (id, user_id, votes, published) VALUES (8,1000,1,TRUE),(9,1001,1,TRUE)",
            ] {
                db.query(sql).unprepared().await?;
            }
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
    let count = reads(batched).await;
    // The loader sends at most 1,000 keys at once, which leaves one parent on its own.
    for (n, budget) in [(1, 3), (2, 2), (20, 2), (1000, 2), (1001, 4)] {
        for page in [1, 15] {
            let query = format!(
                "{{ users(n: {n}) {{ id paged(first: 2, page: {page}) {{ data {{ id }} paginatorInfo {{ total }} }} }} }}"
            );
            let result = assert_same_page(batched, reference, &query).await;
            assert_eq!(result.json()["data"]["users"].as_array().unwrap().len(), n);
            let reads = count.swap(0, Ordering::Relaxed);
            assert!(reads <= budget, "{reads} reads for {n} parents on page {page}");
        }
    }
}

// Reuse one application across DDL. The page statement itself notices each change, including
// the last one, which invalidates the proof that ordering by id alone is deterministic.
async fn assert_layout_changes(batched: &Application, reference: &Application) {
    batched
        .scope(async || {
            db::default_connection()?
                .query(
                    "INSERT INTO posts (user_id, votes, published)
                      SELECT id, n, TRUE FROM users, generate_series(1, 2) n WHERE id <= 20",
                )
                .unprepared()
                .await
        })
        .await
        .unwrap();
    let count = reads(batched).await;
    let query = "{ users(n: 20) { paged(first: 1) { data { id } paginatorInfo { total } } } }";
    for (ddl, batchable) in [
        ("DROP INDEX posts_by_user_id", true),
        ("ALTER TABLE posts ALTER user_id TYPE INT", true),
        (
            "ALTER TABLE posts DROP CONSTRAINT posts_pkey, ADD PRIMARY KEY (id, user_id)",
            false,
        ),
    ] {
        batched
            .scope(async || db::default_connection().unwrap().query(ddl).unprepared().await.unwrap())
            .await;
        for _ in 0..2 {
            assert_same_page(batched, reference, query).await;
        }
        count.store(0, Ordering::Relaxed);
        assert_same_page(batched, reference, query).await;
        let reads = count.swap(0, Ordering::Relaxed);
        if batchable {
            assert_eq!(reads, 2, "{ddl}");
        } else {
            assert!(reads >= 41, "{ddl}: {reads} reads");
        }
    }
}
