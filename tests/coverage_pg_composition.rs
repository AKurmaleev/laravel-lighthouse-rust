//! Test-local PostgreSQL admission plus existing public registration/native/helper composition.
//! No add-on API or production driver-denial policy is introduced.
#![cfg(feature = "laravel")]

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::FutureExt;
use laravel::config::database::ConnectionConfig;
use laravel::db;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel_lighthouse::query::{Condition, Operator};
use laravel_lighthouse::{AssertsGraphQL, Error, Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde_json::{Value, json};

#[cfg(feature = "postgres")]
const DATABASE: &str = "coverage_pg_20261228";
const DENIED: &str = "The coverage probe requires PostgreSQL.";
#[cfg(feature = "postgres")]
const NEEDLE: &str = "O'Reilly\\docs";

#[model]
pub struct Document {
    pub id: i64,
    pub tenant_id: i64,
    pub bucket: String,
    pub payload: Option<Value>,
    pub label: String,
    pub nullable: Option<String>,
}

fn require_postgres() -> laravel_lighthouse::Result<()> {
    let connection = db::default_connection().map_err(Error::internal)?;
    if connection.driver() != db::Driver::Postgres {
        return Err(Error::client(DENIED));
    }
    Ok(())
}

fn key_condition(column: &str, value: Option<&Value>) -> laravel_lighthouse::Result<Condition> {
    require_postgres()?;
    if column != "payload" {
        return Err(Error::client("PG_KEYS needs the payload column."));
    }
    let value = value.ok_or_else(|| Error::client("PG_KEYS needs a value."))?;
    let keys = value["keys"]
        .as_array()
        .ok_or_else(|| Error::client("PG_KEYS needs keys."))?;
    let mut conditions = Vec::with_capacity(keys.len());
    for key in keys {
        let key = key
            .as_str()
            .filter(|key| matches!(*key, "a" | "b"))
            .ok_or_else(|| Error::client("PG_KEYS admits only a and b."))?;
        conditions.push(Condition::JsonHasKey {
            column: format!("payload->{key}"),
        });
    }
    let condition = match value["mode"].as_str() {
        Some("any") => Condition::Any(conditions),
        Some("all") => Condition::All(conditions),
        _ => return Err(Error::client("PG_KEYS needs any or all mode.")),
    };
    match value["negate"].as_bool() {
        Some(false) => Ok(condition),
        Some(true) => Ok(Condition::Not(Box::new(condition))),
        None => Err(Error::client("PG_KEYS needs an explicit negate flag.")),
    }
}

fn lighthouse(calls: Arc<AtomicUsize>) -> Lighthouse {
    Lighthouse::new()
        .schema_sdl(
            r#"
            type Query {
                rows(where: _ @whereConditions(columns: ["id", "payload", "nullable", "label"])):
                    [Document!] @all(model: "Document") @orderBy(column: "id")
                total(where: _ @whereConditions(columns: ["id", "payload", "nullable", "label"])):
                    Int @count(model: "Document")
                page(where: _ @whereConditions(columns: ["id", "payload", "nullable", "label"])):
                    [Document!] @paginate(model: "Document", defaultCount: 1) @orderBy(column: "id")
                grouped(where: _ @whereConditions(columns: ["id", "nullable"])):
                    GroupReport @field(resolver: "GroupReport")
                keyHelper(where: _ @whereConditions(columns: ["payload"])):
                    GroupReport @field(resolver: "GroupReport")
            }
            type Document { id: ID! }
            type GroupReport { groups: [String!]! total: Int! page: [String!]! pageCount: Int! }
        "#,
        )
        .global_scope("Document", "tenant", |query| {
            query.where_eq("tenant_id", 17);
        })
        .where_operator("PG_KEYS", move |column, value| {
            calls.fetch_add(1, Ordering::SeqCst);
            key_condition(column, value)
        })
        .where_operator("PG_NE", |column, value| {
            require_postgres()?;
            let value = value
                .and_then(Value::as_str)
                .ok_or_else(|| Error::client("PG_NE needs text."))?;
            Ok(Condition::compare(column, Operator::Ne, value))
        })
        .where_operator("PG_EQ", |column, value| {
            require_postgres()?;
            let value = value.ok_or_else(|| Error::client("PG_EQ needs a value, including explicit null."))?;
            Ok(Condition::eq(column, value.clone()))
        })
        .resolver("GroupReport", |info| async move {
            let caller = Document::query()
                .filter(Document::id.ne(3_i64))
                .group_by([Document::bucket])
                .order_by(Document::bucket);
            let query = info.enhance_builder(caller, &[])?;
            let total = query.count().await.map_err(Error::internal)?;
            let groups = query.pluck(Document::bucket).await.map_err(Error::internal)?;
            let page = query.clone().limit(1).offset(1);
            let page_count = page.count().await.map_err(Error::internal)?;
            let page = page.pluck(Document::bucket).await.map_err(Error::internal)?;
            Ok(json!({"groups":groups,"total":total,"page":page,"pageCount":page_count}))
        })
}

fn app(config: ConnectionConfig, calls: Arc<AtomicUsize>) -> Application {
    let provider = LighthouseServiceProvider::new(lighthouse(calls)).model::<Document>();
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .with_config(move |settings, _| {
            settings.database.default = "coverage_pg".into();
            settings.database.add_connection("coverage_pg", config.clone());
        })
        .with_env("LIGHTHOUSE_DEBUG", "false")
        .create()
}

async fn close(app: &Application) {
    app.scope(async || {
        db::default_connection()?.close().await;
        Ok::<_, laravel::Error>(())
    })
    .await
    .expect("close the task-owned database session");
}

#[derive(Debug)]
struct SqlAttempt {
    sql: String,
    binding_count: usize,
}

async fn attempted_sql(app: &Application) -> Arc<Mutex<Vec<SqlAttempt>>> {
    let statements = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&statements);
    app.scope(async move || {
        db::default_connection()?.before_executing(move |info| {
            assert!(info.bindings.iter().all(|binding| binding.value.is_none()));
            recorded.lock().unwrap().push(SqlAttempt {
                sql: info.sql.clone(),
                binding_count: info.bindings.len(),
            });
            if info.driver != db::Driver::Postgres {
                return Err(laravel::abort_with(
                    403,
                    "unexpected SQL on an unsupported probe driver",
                ));
            }
            Ok(())
        });
        Ok::<_, laravel::Error>(())
    })
    .await
    .unwrap();
    statements
}

async fn assert_unsupported_driver(url: &str) {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = app(ConnectionConfig::new(url), Arc::clone(&calls));
    let outcome = AssertUnwindSafe(async {
        let statements = attempted_sql(&app).await;
        app.graphql("{ __typename }").await.assert_graphql_ok();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // Schema discovery is blocked before acquisition too, but is not leaf execution.
        let blocked_discovery_count = std::mem::take(&mut *statements.lock().unwrap()).len();
        for tree in [
            r#"{column: PAYLOAD, operator: PG_KEYS, value: {keys: ["a"], mode: "any", negate: false}}"#,
            r#"{OR: [{}, {column: PAYLOAD, operator: PG_KEYS, value: {keys: ["a"], mode: "any", negate: false}}]}"#,
            r#"{AND: [{OR: []}, {column: PAYLOAD, operator: PG_KEYS, value: {keys: ["a"], mode: "any", negate: false}}]}"#,
        ] {
            let before = calls.load(Ordering::SeqCst);
            let result = app.graphql(&format!(
                "{{ rows(where: {tree}) {{ id }} total(where: {tree}) page(first: 1, where: {tree}) {{ data {{ id }} }} }}"
            )).await;
            result.assert_graphql_error_message(DENIED);
            let body = result.json();
            let errors = body["errors"].as_array().unwrap();
            assert_eq!(errors.len(), 3, "{body}");
            let mut paths: Vec<_> = errors.iter().map(|error| {
                assert_eq!(error["message"], DENIED, "{body}");
                error["path"].clone()
            }).collect();
            paths.sort_by_key(Value::to_string);
            assert_eq!(paths, vec![json!(["page"]), json!(["rows"]), json!(["total"])]);
            assert_eq!(body.get("data"), Some(&Value::Null), "required paginator bubbles to data:null");
            assert_eq!(calls.load(Ordering::SeqCst) - before, 3);
            let statements = statements.lock().unwrap();
            assert!(statements.is_empty(),
                "leaf rejection must precede SQL; {blocked_discovery_count} blocked warm-up attempts excluded; unexpected SQL/binding counts: {:?}",
                statements.iter().map(|attempt| (&attempt.sql, attempt.binding_count)).collect::<Vec<_>>());
        }
    }).catch_unwind().await;
    close(&app).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[laravel::test]
async fn coverage_pg_sqlite_rejects_registered_leaf_before_rows_count_or_page_sql() {
    assert_unsupported_driver("sqlite::memory:").await;
}

#[cfg(feature = "mysql")]
#[laravel::test]
async fn coverage_pg_mysql_rejects_registered_leaf_without_connecting() {
    assert_unsupported_driver("mysql://compiler.invalid/coverage_pg_never_connect").await;
}

#[cfg(feature = "postgres")]
fn postgres_config() -> ConnectionConfig {
    assert_eq!(
        std::env::var("COVERAGE_PG_ALLOW_TEMP_FIXTURES").as_deref(),
        Ok(DATABASE)
    );
    let url = std::env::var("COVERAGE_PG_TEST_URL").expect("execution owner supplies COVERAGE_PG_TEST_URL privately");
    assert!(url.starts_with("postgres://") || url.starts_with("postgresql://"));
    assert!(!url.contains('#'), "URL fragments are not admitted");
    assert!(
        url.split_once('?')
            .is_none_or(|(_, query)| query == "sslmode=disable" || query == "sslmode=require"),
        "only an optional sslmode parameter is admitted; no connection overrides"
    );
    let address = url.split_once("://").unwrap().1.split(['?', '#']).next().unwrap();
    let (authority, database) = address.split_once('/').expect("explicit PostgreSQL database");
    assert_eq!(database, DATABASE);
    let host = authority.rsplit('@').next().unwrap().split(':').next().unwrap();
    assert!(matches!(host, "localhost" | "127.0.0.1"), "loopback PostgreSQL only");
    let mut config = ConnectionConfig::new(url)
        .initialize("SET statement_timeout = '5s'")
        .initialize("SET lock_timeout = '2s'")
        .initialize(
            "CREATE TEMP TABLE documents (
            id BIGINT PRIMARY KEY, tenant_id BIGINT NOT NULL, bucket TEXT NOT NULL,
            payload JSONB, label TEXT NOT NULL, nullable TEXT
        )",
        )
        .initialize(
            r#"INSERT INTO documents VALUES
            (1,17,'a','{"a":null,"b":1,"tags":["x","y"]}',$needle$O'Reilly\docs$needle$,NULL),
            (2,17,'a','{"a":1,"tags":["x"]}','Alpha','keep'),
            (3,17,'b','{}','alpha',NULL),
            (4,17,'b',NULL,'beta',NULL),
            (5,17,'c','null','Gamma','keep'),
            (6,17,'c','["a","b"]','A_%',NULL),
            (7,17,'d','{"tags":[]}','Z','keep'),
            (8,18,'foreign','{"a":null,"b":1,"tags":["x","y"]}',$needle$O'Reilly\docs$needle$,NULL)"#,
        );
    config.max_connections = 1;
    config
}

#[cfg(feature = "postgres")]
#[laravel::test]
#[ignore = "execution owner must admit an isolated real PostgreSQL database"]
async fn coverage_pg_live_registered_keys_preserve_nulls_tenant_rows_count_and_page() {
    let calls = Arc::new(AtomicUsize::new(0));
    let app = app(postgres_config(), Arc::clone(&calls));
    let outcome = AssertUnwindSafe(async {
        app.scope(async || {
            let connection = db::default_connection()?;
            assert_eq!(connection.driver(), db::Driver::Postgres);
            assert_eq!(
                connection
                    .query("SELECT current_database()")
                    .scalar::<String>()
                    .await?
                    .as_deref(),
                Some(DATABASE)
            );
            let version = connection
                .query("SELECT current_setting('server_version_num')::integer")
                .scalar::<i32>()
                .await?
                .expect("server version");
            assert!(version >= 140_000);
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
        app.graphql("{ __typename }").await.assert_graphql_ok();
        let statements = attempted_sql(&app).await;
        for (mode, keys, negate, ids) in [
            ("any", vec!["a", "b"], false, vec![1, 2]),
            ("all", vec!["a", "b"], false, vec![1]),
            ("any", vec!["a", "b"], true, vec![3, 4, 5, 6, 7]),
            ("all", vec!["a", "b"], true, vec![2, 3, 4, 5, 6, 7]),
            ("any", vec![], false, vec![]),
            ("all", vec![], false, vec![1, 2, 3, 4, 5, 6, 7]),
            ("any", vec![], true, vec![1, 2, 3, 4, 5, 6, 7]),
            ("all", vec![], true, vec![]),
        ] {
            let before = calls.load(Ordering::SeqCst);
            let result = app
                .graphql_with(
                    r#"query($value: Mixed) {
                rows(where: {column: PAYLOAD, operator: PG_KEYS, value: $value}) { id }
                total(where: {column: PAYLOAD, operator: PG_KEYS, value: $value})
                page(first: 1, page: 2, where: {column: PAYLOAD, operator: PG_KEYS, value: $value}) {
                    data { id } paginatorInfo { total count currentPage }
                }
            }"#,
                    json!({"value":{"mode":mode,"keys":keys,"negate":negate}}),
                )
                .await;
            result.assert_graphql_ok();
            let body = result.json();
            let expected: Vec<Value> = ids.iter().map(|id| json!({"id":id.to_string()})).collect();
            assert_eq!(
                body["data"]["rows"],
                json!(expected),
                "{mode}/{keys:?}/{negate}: {body}"
            );
            assert_eq!(body["data"]["total"], json!(ids.len()));
            assert_eq!(body["data"]["page"]["paginatorInfo"]["total"], json!(ids.len()));
            assert_eq!(
                body["data"]["page"]["paginatorInfo"]["count"],
                json!(usize::from(ids.len() > 1))
            );
            assert_eq!(body["data"]["page"]["paginatorInfo"]["currentPage"], 2);
            assert_eq!(
                body["data"]["page"]["data"],
                json!(expected.into_iter().skip(1).take(1).collect::<Vec<_>>())
            );
            assert_eq!(
                calls.load(Ordering::SeqCst) - before,
                3,
                "pagination count cloning must not retranslate leaves"
            );
        }
        statements.lock().unwrap().clear();
        let before_helper = calls.load(Ordering::SeqCst);
        let helper = app
            .graphql(
                r#"{
            keyHelper(where: {column: PAYLOAD, operator: PG_KEYS,
                value: {keys: ["a", "b"], mode: "any", negate: false}}) { total }
        }"#,
            )
            .await;
        helper.assert_graphql_error_message("Internal server error");
        assert_eq!(
            calls.load(Ordering::SeqCst) - before_helper,
            1,
            "reject the translated carrier, not an unknown model column"
        );
        assert_eq!(helper.json()["errors"][0]["path"], json!(["keyHelper"]));
        assert!(helper.json()["errors"][0].get("extensions").is_none());
        assert!(
            statements.lock().unwrap().is_empty(),
            "typed helper must reject JSON-key carriers before SQL"
        );
        app.scope(async || {
            let leaked_groups = db::default_connection()?
                .query("SELECT count(DISTINCT bucket) FROM documents WHERE id <> $1 AND nullable <> $2 OR id IN ($3, $4, $5) AND tenant_id = $6")
                .bind(3_i64).bind("never").bind(1_i64).bind(3_i64).bind(8_i64).bind(17_i64)
                .scalar::<i64>().await?;
            assert_eq!(leaked_groups, Some(4), "unparenthesized control must bypass the caller filter for row 3, adding bucket b");
            Ok::<_, laravel::Error>(())
        }).await.unwrap();
        let grouped = app
            .graphql(
                r#"{
            grouped(where: {OR: [
                {column: NULLABLE, operator: PG_NE, value: "never"},
                {column: ID, operator: IN, value: [1, 3, 8]}
            ]}) { groups total page pageCount }
        }"#,
            )
            .await;
        grouped.assert_graphql_ok().assert_json_path(
            "data.grouped",
            json!({
                "groups":["a","c","d"],"total":3,"page":["c"],"pageCount":1
            }),
        );
        statements.lock().unwrap().clear();
        let bound = app
            .graphql_with(
                r#"query($needle: Mixed) {
            rows(where: {column: LABEL, operator: PG_EQ, value: $needle}) { id }
            total(where: {column: LABEL, operator: PG_EQ, value: $needle})
        }"#,
                json!({"needle":NEEDLE}),
            )
            .await;
        bound
            .assert_graphql_ok()
            .assert_json_path("data", json!({"rows":[{"id":"1"}],"total":1}));
        {
            let sql = statements.lock().unwrap();
            assert_eq!(sql.len(), 2, "observe only bound rows and total: {sql:?}");
            for attempt in sql.iter() {
                assert!(!attempt.sql.contains(NEEDLE));
                assert!(!attempt.sql.contains("O''Reilly"));
                assert_eq!(attempt.binding_count, 2, "tenant and label must each be bound: {attempt:?}");
                let parameter = |column: &str| {
                    let prefix = format!("\"{column}\" = $");
                    let suffix = attempt.sql.split_once(&prefix).expect("bound column predicate").1;
                    let digits: String = suffix.chars().take_while(char::is_ascii_digit).collect();
                    digits.parse::<usize>().expect("positional parameter index")
                };
                let mut parameters = [parameter("tenant_id"), parameter("label")];
                parameters.sort_unstable();
                assert_eq!(parameters, [1, 2], "label must not reuse the tenant binding: {attempt:?}");
            }
        }
        let explicit_null = app
            .graphql(
                r#"{
            rows(where: {column: PAYLOAD, operator: PG_EQ, value: null}) { id }
            total(where: {column: PAYLOAD, operator: PG_EQ, value: null})
        }"#,
            )
            .await;
        explicit_null
            .assert_graphql_ok()
            .assert_json_path("data", json!({"rows":[{"id":"4"}],"total":1}));
        statements.lock().unwrap().clear();
        let missing = app
            .graphql("{ rows(where: {column: PAYLOAD, operator: PG_EQ}) { id } }")
            .await;
        missing.assert_graphql_error_message("PG_EQ needs a value, including explicit null.");
        assert!(statements.lock().unwrap().is_empty());
    })
    .catch_unwind()
    .await;
    close(&app).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
