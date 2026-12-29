//! Additional native execution characterizations on v0.18.1, not subscription support.
//!
//! PR99 already covers schema admission. These tests extend its inert-declaration
//! controls through public GraphQL execution; none registers, stores, expires,
//! revokes, queues or delivers a subscription. No PHP test is copied or ported.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::lifecycle::ExecutionHooks;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    AuthUser, Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Result, Row,
};
use serde_json::{Value, json};

struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("inert metadata controls must not select database rows")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Value, Value)>>> {
        panic!("inert metadata controls must not aggregate database rows")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("inert metadata controls must not mutate database rows")
    }
}

fn context(user: Option<&str>) -> Context {
    let user = user.map(|id| {
        let mut attributes = Row::new();
        attributes.insert("id".into(), json!(id));
        AuthUser::new(attributes, ())
    });
    Context::new(Arc::new(NoData)).with_user(user)
}

// Resolver registration and response aliases are real, but neither turns the
// declaration's subscription name into an executable registration or receipt.
#[tokio::test]
async fn inert_broadcast_names_and_queue_arguments_do_not_dispatch_named_resolvers() {
    for queue_argument in ["", ", shouldQueue: false", ", shouldQueue: true"] {
        let publishes = Arc::new(AtomicUsize::new(0));
        let named = Arc::new(AtomicUsize::new(0));
        let publish_calls = Arc::clone(&publishes);
        let named_calls = Arc::clone(&named);
        let graphql = GraphQL::build(
            Lighthouse::new()
                .schema_sdl(format!(
                    r#"
                    directive @broadcast(subscription: String!, shouldQueue: Boolean) on FIELD_DEFINITION
                    type Query {{ changed: Boolean! @field(resolver: "Changed") }}
                    type Mutation {{
                        publish: Boolean! @field(resolver: "Publish")
                            @broadcast(subscription: "Changed"{queue_argument})
                    }}
                    "#
                ))
                .resolver("Publish", move |info| {
                    assert_eq!(info.parent_type(), "Mutation");
                    assert_eq!(info.field_name(), "publish");
                    publish_calls.fetch_add(1, Ordering::SeqCst);
                    async { Ok(json!(true)) }
                })
                .resolver("Changed", move |info| {
                    assert_eq!(info.parent_type(), "Query");
                    assert_eq!(info.field_name(), "changed");
                    named_calls.fetch_add(1, Ordering::SeqCst);
                    async { Ok(json!(true)) }
                })
                .field_middleware(|info, next| next.run(info))
                .manipulate_ast(|_| Ok(())),
        )
        .expect("unregistered broadcast declaration remains inert with hooks and middleware");

        assert_eq!(publishes.load(Ordering::SeqCst), 0);
        assert_eq!(named.load(Ordering::SeqCst), 0);
        assert_eq!(
            graphql
                .execute_json("mutation { changed: publish again: publish }", context(None))
                .await,
            json!({"data": {"changed": true, "again": true}}),
            "no subscription receipt for queue argument {queue_argument:?}"
        );
        assert_eq!(publishes.load(Ordering::SeqCst), 2);
        assert_eq!(named.load(Ordering::SeqCst), 0);

        assert_eq!(
            graphql.execute_json("{ changed }", context(None)).await,
            json!({"data": {"changed": true}})
        );
        assert_eq!(named.load(Ordering::SeqCst), 1);
        assert_eq!(publishes.load(Ordering::SeqCst), 2);
    }
}

// Intentionally retain public ResolveInfo only in test memory. This is not a
// serializable subscriber DTO, stored authorization or worker reconstruction.
#[tokio::test]
async fn inert_broadcast_failure_and_reuse_preserve_operation_local_context() {
    let retained = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&retained);
    let factories = Arc::new(AtomicUsize::new(0));
    let factory_calls = Arc::clone(&factories);
    let endings = Arc::new(Mutex::new(Vec::new()));
    let observed_endings = Arc::clone(&endings);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                directive @broadcast(subscription: String!, shouldQueue: Boolean) on FIELD_DEFINITION
                type Query { ready: Boolean }
                type Mutation {
                    publish(actor: ID, fail: Boolean! = false): ID
                        @field(resolver: "Publish")
                        @inject(context: "user.id", name: "actor")
                        @broadcast(subscription: "Changed", shouldQueue: true)
                }
                "#,
            )
            .resolver("Publish", move |info| {
                let actor = info.args["actor"].clone();
                let fail = info.args["fail"] == json!(true);
                observed.lock().expect("retained info lock").push(info);
                async move {
                    if fail {
                        Err(Error::Client("synthetic retry failure".into()))
                    } else {
                        Ok(actor)
                    }
                }
            })
            .lifecycle(move || {
                factory_calls.fetch_add(1, Ordering::SeqCst);
                let starts = Arc::new(AtomicUsize::new(0));
                let observed_starts = Arc::clone(&starts);
                let endings = Arc::clone(&observed_endings);
                ExecutionHooks::new()
                    .start_execution(move |_| {
                        assert_eq!(observed_starts.fetch_add(1, Ordering::SeqCst), 0);
                        Box::pin(async { Ok(()) })
                    })
                    .end_execution(move |event| {
                        assert_eq!(starts.load(Ordering::SeqCst), 1);
                        assert!(!event.response.extensions.contains_key("lighthouse_subscriptions"));
                        endings.lock().expect("endings lock").push(event.response.errors.len());
                        Box::pin(async { Ok(()) })
                    })
            }),
    )
    .expect("inert broadcast declaration must permit ordinary execution");

    assert_eq!(
        graphql
            .execute_json(
                "mutation { first: publish(actor: \"spoofed\") }",
                context(Some("alpha"))
            )
            .await,
        json!({"data": {"first": "alpha"}})
    );
    let failed = graphql
        .execute_json("mutation { second: publish(fail: true) }", context(Some("beta")))
        .await;
    assert_eq!(failed["data"], json!({"second": null}));
    assert_eq!(failed["errors"].as_array().expect("error array").len(), 1);
    assert_eq!(failed["errors"][0]["message"], "synthetic retry failure");
    assert_eq!(failed["errors"][0]["path"], json!(["second"]));
    assert!(failed.get("extensions").is_none());
    assert_eq!(
        graphql
            .execute_json("mutation { third: publish(actor: \"spoofed\") }", context(None))
            .await,
        json!({"data": {"third": null}})
    );
    assert_eq!(
        graphql
            .execute_json("mutation { fourth: publish }", context(Some("gamma")))
            .await,
        json!({"data": {"fourth": "gamma"}})
    );
    assert_eq!(factories.load(Ordering::SeqCst), 4);
    assert_eq!(*endings.lock().expect("endings lock"), vec![0, 1, 0, 0]);

    let retained = retained.lock().expect("retained info lock");
    assert_eq!(retained.len(), 4);
    for (info, expected_actor, expected_fail) in [
        (&retained[0], json!("alpha"), false),
        (&retained[1], json!("beta"), true),
        (&retained[2], Value::Null, false),
        (&retained[3], json!("gamma"), false),
    ] {
        assert_eq!(info.field_name(), "publish");
        assert_eq!(info.args["actor"], expected_actor);
        assert_eq!(info.args["fail"], json!(expected_fail));
        assert_eq!(
            info.context
                .user()
                .map(|user| user.attributes()["id"].clone())
                .unwrap_or(Value::Null),
            expected_actor
        );
    }
}

// Fresh @guard/@can checks on ordinary mutations are supported today. They do
// not establish subscription revocation, TTL expiry or queued retry authorization.
#[tokio::test]
async fn inert_broadcast_mutation_rechecks_live_gate_after_denial_and_regrant() {
    let allowed = Arc::new(AtomicBool::new(true));
    let current_permission = Arc::clone(&allowed);
    let checks = Arc::new(AtomicUsize::new(0));
    let gate_calls = Arc::clone(&checks);
    let publishes = Arc::new(AtomicUsize::new(0));
    let publish_calls = Arc::clone(&publishes);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                directive @broadcast(subscription: String!, shouldQueue: Boolean) on FIELD_DEFINITION
                type Query { ready: Boolean }
                type Event { id: ID! }
                type Mutation {
                    publish: Event @guard @can(ability: "publish")
                        @field(resolver: "Publish")
                        @broadcast(subscription: "Changed", shouldQueue: true)
                }
                "#,
            )
            .gate("publish", move |check| {
                assert_eq!(check.user.expect("guarded gate user").attributes()["id"], "alpha");
                gate_calls.fetch_add(1, Ordering::SeqCst);
                let permitted = current_permission.load(Ordering::SeqCst);
                async move { Ok(permitted) }
            })
            .resolver("Publish", move |_| {
                publish_calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!({"id": "event-1"})) }
            }),
    )
    .expect("ordinary guarded mutation with inert metadata must build");
    let operation = "mutation { changed: publish { id } }";

    let guest = graphql.execute_json(operation, context(None)).await;
    assert_eq!(guest["data"], json!({"changed": null}));
    assert_eq!(guest["errors"].as_array().expect("error array").len(), 1);
    assert_eq!(guest["errors"][0]["message"], "Unauthenticated.");
    assert_eq!(guest["errors"][0]["path"], json!(["changed"]));
    assert!(guest.get("extensions").is_none());
    assert_eq!(checks.load(Ordering::SeqCst), 0);
    assert_eq!(publishes.load(Ordering::SeqCst), 0);

    let success = json!({"data": {"changed": {"id": "event-1"}}});
    assert_eq!(graphql.execute_json(operation, context(Some("alpha"))).await, success);
    assert_eq!(checks.load(Ordering::SeqCst), 1);
    assert_eq!(publishes.load(Ordering::SeqCst), 1);

    allowed.store(false, Ordering::SeqCst);
    let denied = graphql.execute_json(operation, context(Some("alpha"))).await;
    assert_eq!(denied["data"], json!({"changed": null}));
    assert_eq!(denied["errors"].as_array().expect("error array").len(), 1);
    assert_eq!(denied["errors"][0]["message"], "This action is unauthorized.");
    assert_eq!(denied["errors"][0]["path"], json!(["changed"]));
    assert!(denied.get("extensions").is_none());
    assert_eq!(checks.load(Ordering::SeqCst), 2);
    assert_eq!(publishes.load(Ordering::SeqCst), 1);

    allowed.store(true, Ordering::SeqCst);
    assert_eq!(graphql.execute_json(operation, context(Some("alpha"))).await, success);
    assert_eq!(checks.load(Ordering::SeqCst), 3);
    assert_eq!(publishes.load(Ordering::SeqCst), 2);
}
