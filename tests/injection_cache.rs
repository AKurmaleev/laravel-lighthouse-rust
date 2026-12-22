//! Native public cache/projection controls, not PHP test ports.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, Condition, QuerySpec};
use laravel_lighthouse::rules::FieldRules;
use laravel_lighthouse::{
    AuthUser, Context, DataSource, Error, GraphQL, InjectionValues, Lighthouse, Mutation, MutationOutput, Result, Row,
};
use serde_json::{Value, json};

#[derive(Default)]
struct Cache {
    values: Mutex<HashMap<String, Value>>,
    validations: Mutex<Vec<Row>>,
    queries: Mutex<Option<Vec<QuerySpec>>>,
}

impl DataSource for Cache {
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        let mut queries = self.queries.lock().unwrap();
        let queries = queries.as_mut().expect("cache fixture must not read database rows");
        assert_eq!(query.table, "roles");
        let rows = ["a", "b", "c"]
            .into_iter()
            .filter(|name| {
                query.conditions.iter().all(|condition| match condition {
                    Condition::In {
                        column,
                        values,
                        negate: false,
                    } => {
                        assert_eq!(column, "name", "whereKey must target the configured model key");
                        values.contains(&json!(name))
                    }
                    _ => panic!("unexpected model-query condition: {condition:?}"),
                })
            })
            .map(|name| json!({"name": name}).as_object().unwrap().clone())
            .collect();
        queries.push(query);
        Box::pin(async move { Ok(rows) })
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Value, Value)>>> {
        Box::pin(async { panic!("cache fixture must not aggregate database rows") })
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        Box::pin(async { panic!("cache fixture must not mutate database rows") })
    }

    fn cache_get(&self, key: String) -> BoxFuture<'_, Result<Option<Value>>> {
        let value = self.values.lock().unwrap().get(&key).cloned();
        Box::pin(async move { Ok(value) })
    }

    fn cache_put(&self, key: String, value: Value, _: Option<Duration>) -> BoxFuture<'_, Result<()>> {
        self.values.lock().unwrap().insert(key, value);
        Box::pin(async { Ok(()) })
    }

    fn cache_increment(&self, key: String) -> BoxFuture<'_, Result<i64>> {
        let mut values = self.values.lock().unwrap();
        let count = values.get(&key).and_then(Value::as_i64).unwrap_or(0) + 1;
        values.insert(key, json!(count));
        Box::pin(async move { Ok(count) })
    }

    fn validate(&self, _: Vec<FieldRules>, input: Row) -> BoxFuture<'_, Result<()>> {
        let rejected = input.get("scope") == Some(&json!("reject"));
        self.validations.lock().unwrap().push(input);
        Box::pin(async move {
            if rejected {
                Err(Error::client("Client input rejected."))
            } else {
                Ok(())
            }
        })
    }
}

fn engine(calls: &Arc<AtomicUsize>) -> GraphQL {
    let calls = Arc::clone(calls);
    GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
        type Query {
            publicValue: Int @field(resolver: "Value") @cache
            privateValue: Int @field(resolver: "Value") @cache(private: true)
            order(scope: String): String @field(resolver: "Order") @inject(context: "client", name: "scope")
            checked(scope: String @rules(apply: ["required"])): String @field(resolver: "Echo")
                @inject(context: "client.id", name: "scope")
        }
        type Mutation { clear: Boolean @field(resolver: "Clear") @clearCache(type: "Query") }
    "#,
            )
            .resolver("Value", move |_| {
                let count = calls.fetch_add(1, Ordering::SeqCst) + 1;
                async move { Ok(json!(count)) }
            })
            .resolver("Order", |info| async move { Ok(json!(info.args["scope"].to_string())) })
            .resolver("Echo", |info| async move { Ok(info.args["scope"].clone()) })
            .resolver("Clear", |_| async { Ok(json!(true)) }),
    )
    .unwrap()
}

fn context(cache: &Arc<Cache>, projection: Option<Value>) -> Context {
    let source: Arc<dyn DataSource> = cache.clone();
    let context = Context::new(source).with_user(Some(AuthUser::new(
        json!({"id": "same-user"}).as_object().unwrap().clone(),
        (),
    )));
    match projection {
        Some(value) => context
            .with_injection_values(InjectionValues::try_new(value.as_object().unwrap().clone()).unwrap())
            .unwrap(),
        None => context,
    }
}

#[tokio::test]
async fn projected_key_namespace_precedes_record_arguments_and_user_with_shared_invalidation() {
    let cache = Arc::new(Cache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let resolver_calls = Arc::clone(&calls);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { record: Record @field(resolver: "Record") }
                type Record {
                    id: ID!
                    value(input: String): Int @field(resolver: "Value") @cache
                    privateValue(input: String): Int @field(resolver: "Value") @cache(private: true)
                }
                type Mutation { clear: Boolean @field(resolver: "Clear") @clearCache(type: "Record") }
            "#,
            )
            .resolver("Record", |_| async { Ok(json!({"id":"record-7"})) })
            .resolver("Value", move |_| {
                let count = resolver_calls.fetch_add(1, Ordering::SeqCst) + 1;
                async move { Ok(json!(count)) }
            })
            .resolver("Clear", |_| async { Ok(json!(true)) }),
    )
    .unwrap();
    let request_context = |projected: bool| {
        context(&cache, projected.then(|| json!({"client":{"id":"tenant-1"}}))).with_user(Some(AuthUser::new(
            json!({"id":"reader-4"}).as_object().unwrap().clone(),
            (),
        )))
    };
    let public_query = r#"{ record { value(input: "ordinary") } }"#;
    let private_query = r#"{ record { privateValue(input: "ordinary") } }"#;
    assert_eq!(
        graphql.execute_json(public_query, request_context(false)).await,
        json!({"data":{"record":{"value":1}}})
    );
    assert_eq!(
        graphql.execute_json(private_query, request_context(false)).await,
        json!({"data":{"record":{"privateValue":2}}})
    );
    let legacy_public = r#"lighthouse:Record:record-7:value:{"input":"ordinary"}:v0:v0:v0"#;
    let legacy_private = r#"lighthouse:Record:record-7:privateValue:{"input":"ordinary"}:auth:reader-4:v0:v0:v0"#;
    {
        let values = cache.values.lock().unwrap();
        assert_eq!(values.len(), 2);
        assert!(values.contains_key(legacy_public));
        assert!(values.contains_key(legacy_private));
    }
    for _ in 0..2 {
        assert_eq!(
            graphql.execute_json(public_query, request_context(true)).await,
            json!({"data":{"record":{"value":3}}})
        );
        assert_eq!(
            graphql.execute_json(private_query, request_context(true)).await,
            json!({"data":{"record":{"privateValue":4}}})
        );
    }
    assert!(
        cache.values.lock().unwrap().keys().all(|key| !key.contains("tenant-1")),
        "the projection-only tenant marker must not be serialized into cache keys"
    );
    let projected_keys: Vec<_> = cache
        .values
        .lock()
        .unwrap()
        .keys()
        .filter(|key| key.starts_with("lighthouse-injected:v1:"))
        .cloned()
        .collect();
    assert_eq!(
        projected_keys.len(),
        2,
        "projected writes use their own fixed namespace before variable components"
    );
    let mut fingerprints = Vec::new();
    for legacy in [legacy_public, legacy_private] {
        let tail = legacy.strip_prefix("lighthouse:").unwrap();
        let key = projected_keys.iter().find(|key| key.ends_with(tail)).unwrap();
        let (fingerprint, actual_tail) = key
            .strip_prefix("lighthouse-injected:v1:")
            .unwrap()
            .split_once(':')
            .unwrap();
        assert_eq!(actual_tail, tail);
        assert_eq!(fingerprint.len(), 43);
        assert!(
            fingerprint
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        );
        assert!(!key.contains("tenant-1"));
        fingerprints.push(fingerprint);
    }
    assert_eq!(fingerprints[0], fingerprints[1]);
    assert_eq!(
        graphql.execute_json("mutation { clear }", request_context(true)).await,
        json!({"data":{"clear":true}})
    );
    assert_eq!(
        cache.values.lock().unwrap().get("lighthouse:cache-version:Record"),
        Some(&json!(1))
    );
    for (projected, public, private) in [(false, 5, 6), (true, 7, 8)] {
        assert_eq!(
            graphql.execute_json(public_query, request_context(projected)).await,
            json!({"data":{"record":{"value":public}}})
        );
        assert_eq!(
            graphql.execute_json(private_query, request_context(projected)).await,
            json!({"data":{"record":{"privateValue":private}}})
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn rules_validate_client_arguments_before_injection_without_revalidating_replacements() {
    let cache = Arc::new(Cache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let graphql = engine(&calls);
    let projection = json!({"client":{"id":"server"}});
    assert_eq!(
        graphql
            .execute_json(
                r#"{ checked(scope: "caller") }"#,
                context(&cache, Some(projection.clone()))
            )
            .await,
        json!({"data":{"checked":"server"}})
    );
    assert_eq!(
        *cache.validations.lock().unwrap(),
        vec![json!({"scope":"caller"}).as_object().unwrap().clone()]
    );
    let rejected = graphql
        .execute_json(r#"{ checked(scope: "reject") }"#, context(&cache, Some(projection)))
        .await;
    assert_eq!(rejected["errors"][0]["message"], json!("Client input rejected."));
    assert_eq!(rejected["data"]["checked"], Value::Null);
    assert_eq!(cache.validations.lock().unwrap().len(), 2);
    assert_eq!(cache.validations.lock().unwrap()[1]["scope"], json!("reject"));
}

#[tokio::test]
async fn clear_cache_invalidates_public_and_private_entries_across_projections() {
    let cache = Arc::new(Cache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let graphql = engine(&calls);
    for (projection, public, private) in [("a", 1, 2), ("b", 3, 4)] {
        let values = json!({"client":{"id":projection}});
        assert_eq!(
            graphql
                .execute_json("{ publicValue }", context(&cache, Some(values.clone())))
                .await,
            json!({"data":{"publicValue":public}})
        );
        assert_eq!(
            graphql
                .execute_json("{ privateValue }", context(&cache, Some(values)))
                .await,
            json!({"data":{"privateValue":private}})
        );
    }
    assert_eq!(
        graphql
            .execute_json(
                "mutation { clear }",
                context(&cache, Some(json!({"client":{"id":"a"}})))
            )
            .await,
        json!({"data":{"clear":true}})
    );
    assert_eq!(
        cache.values.lock().unwrap().get("lighthouse:cache-version:Query"),
        Some(&json!(1))
    );
    for (projection, public, private) in [("a", 5, 6), ("b", 7, 8)] {
        let values = json!({"client":{"id":projection}});
        assert_eq!(
            graphql
                .execute_json("{ publicValue }", context(&cache, Some(values.clone())))
                .await,
            json!({"data":{"publicValue":public}})
        );
        assert_eq!(
            graphql
                .execute_json("{ privateValue }", context(&cache, Some(values)))
                .await,
            json!({"data":{"privateValue":private}})
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn absent_empty_and_typed_projections_partition_entries_without_changing_legacy_keys() {
    let cache = Arc::new(Cache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let graphql = engine(&calls);
    for _ in 0..2 {
        assert_eq!(
            graphql.execute_json("{ publicValue }", context(&cache, None)).await,
            json!({"data":{"publicValue":1}})
        );
    }
    assert!(
        cache
            .values
            .lock()
            .unwrap()
            .contains_key("lighthouse:Query::publicValue:v0:v0:v0")
    );
    let projections = [
        json!({}),
        json!({"client": null}),
        json!({"client": []}),
        json!({"client": {}}),
        json!({"client": [1, 2]}),
        json!({"client": [2, 1]}),
        json!({"client": "1"}),
        json!({"client": 1}),
        json!({"client": true}),
    ];
    for (index, projection) in projections.into_iter().enumerate() {
        for _ in 0..2 {
            assert_eq!(
                graphql
                    .execute_json("{ publicValue }", context(&cache, Some(projection.clone())))
                    .await,
                json!({"data":{"publicValue":index + 2}})
            );
        }
    }
    assert_eq!(calls.load(Ordering::SeqCst), 10);
}

#[tokio::test]
async fn projected_model_cache_preserves_each_where_key_constraint_and_shared_invalidation() {
    let cache = Arc::new(Cache {
        queries: Mutex::new(Some(Vec::new())),
        ..Cache::default()
    });
    let graphql = GraphQL::build(
        Lighthouse::new()
            .model_table("Role", "roles", "name")
            .schema_sdl(
                r#"
                type Query {
                    roles(keys: [ID!] @whereKey, other: [ID!] @whereKey): [Role!]! @all @cache
                }
                type Role { name: ID! }
                type Mutation { clear: Boolean @field(resolver: "Clear") @clearCache(type: "Query") }
            "#,
            )
            .resolver("Clear", |_| async { Ok(json!(true)) }),
    )
    .unwrap();
    let first = r#"{ roles(keys: ["a", "b"], other: ["b", "c"]) { name } }"#;
    let second = r#"{ roles(keys: ["a", "b"], other: ["a"]) { name } }"#;
    for marker in ["tenant-one", "tenant-two"] {
        for (query, name) in [(first, "b"), (second, "a")] {
            for _ in 0..2 {
                assert_eq!(
                    graphql
                        .execute_json(query, context(&cache, Some(json!({"client": marker}))))
                        .await,
                    json!({"data": {"roles": [{"name": name}]}}),
                );
            }
        }
    }
    assert_eq!(cache.queries.lock().unwrap().as_ref().unwrap().len(), 4);
    for query in cache.queries.lock().unwrap().as_ref().unwrap() {
        assert_eq!(
            query.conditions.len(),
            2,
            "each whereKey constraint survives finalization"
        );
    }
    {
        let values = cache.values.lock().unwrap();
        assert_eq!(values.len(), 4);
        for key in values.keys() {
            assert!(key.starts_with("lighthouse-injected:v1:"));
            assert!(key.contains(":whereKey"));
            assert!(
                key.contains("other"),
                "pre-finalization key filters remain in cache identity"
            );
            assert!(!key.contains("tenant-one") && !key.contains("tenant-two"));
        }
    }
    assert_eq!(
        graphql.execute_json("mutation { clear }", context(&cache, None)).await,
        json!({"data": {"clear": true}})
    );
    for marker in ["tenant-one", "tenant-two"] {
        assert_eq!(
            graphql
                .execute_json(first, context(&cache, Some(json!({"client": marker}))))
                .await,
            json!({"data": {"roles": [{"name": "b"}]}})
        );
    }
    assert_eq!(cache.queries.lock().unwrap().as_ref().unwrap().len(), 6);
}

#[tokio::test]
async fn equivalent_projections_share_public_and_private_entries_without_reordering_values() {
    let cache = Arc::new(Cache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    let graphql = engine(&calls);
    let first: Value =
        serde_json::from_str(r#"{"client":{"z":2,"a":1},"secret":"private_projection_marker"}"#).unwrap();
    let second: Value =
        serde_json::from_str(r#"{"secret":"private_projection_marker","client":{"a":1,"z":2}}"#).unwrap();
    assert_ne!(first.to_string(), second.to_string());
    for projection in [&first, &second] {
        assert_eq!(
            graphql
                .execute_json("{ publicValue }", context(&cache, Some(projection.clone())))
                .await,
            json!({"data":{"publicValue":1}})
        );
        assert_eq!(
            graphql
                .execute_json("{ privateValue }", context(&cache, Some(projection.clone())))
                .await,
            json!({"data":{"privateValue":2}})
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        graphql.execute_json("{ order }", context(&cache, Some(first))).await,
        json!({"data":{"order":"{\"z\":2,\"a\":1}"}})
    );
    for key in cache.values.lock().unwrap().keys() {
        assert!(key.starts_with("lighthouse-injected:v1:"));
        assert!(!key.contains("private_projection_marker"));
        assert!(!key.contains("secret"));
        assert!(!key.contains("client"));
    }
}
