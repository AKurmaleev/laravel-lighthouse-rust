//! Native L4b contracts supplementing the attributed scalar ports in scalars.rs.
//! No PHP execution or engine patch is assumed by these fixtures.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_graphql::Value;
use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, ScalarCodec,
    Variables,
};
use serde_json::{Value as Json, json};

struct NoData;
impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("no database")
    }
    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        panic!("no database")
    }
    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("no database")
    }
}
fn context() -> Context {
    Context::new(Arc::new(NoData))
}

fn counted_codec(parses: Arc<AtomicUsize>, serializations: Arc<AtomicUsize>) -> ScalarCodec {
    ScalarCodec::new(
        move |wire| {
            parses.fetch_add(1, Ordering::SeqCst);
            match wire {
                Value::String(text) => text
                    .strip_prefix("in:")
                    .and_then(|text| text.parse::<i64>().ok())
                    .map(Json::from)
                    .ok_or_else(|| Error::client("Expected in:integer")),
                _ => Err(Error::client("Expected in:integer")),
            }
        },
        move |domain| {
            serializations.fetch_add(1, Ordering::SeqCst);
            domain
                .as_i64()
                .map(|integer| Value::String(format!("out:{integer}")))
                .ok_or_else(|| Error::internal("private_scalar_domain_marker"))
        },
    )
}

#[tokio::test]
async fn directional_codec_converts_both_domains_before_resolver_and_at_stored_output_leaves() {
    let parses = Arc::new(AtomicUsize::new(0));
    let serializations = Arc::new(AtomicUsize::new(0));
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
            scalar Encoded
            scalar Mixed
            type Query { echo(value: Encoded = "in:0007"): Payload! @field(resolver: "Echo") }
            type Payload { direct: Encoded values: [Encoded] opaque: Mixed }
        "#,
            )
            .scalar_codec("IntegerCodec", counted_codec(parses.clone(), serializations.clone()))
            .scalar_alias("Encoded", "IntegerCodec")
            .resolver("Echo", |info| async move {
                assert!(
                    info.args["value"] == json!(7) || info.args["value"].is_null(),
                    "wire value reached resolver: {:?}",
                    info.args
                );
                Ok(json!({
                    "direct": if info.args["value"].is_null() { Json::Null } else { json!(42) },
                    "values": [7, null, 9],
                    "opaque": {"untouched": ["in:0007", null, 42]}
                }))
            }),
    )
    .unwrap();
    for (query, variables, direct, parse_count, serialize_count) in [
        (
            r#"{ echo(value: "in:0007") { direct values opaque } }"#,
            json!({}),
            json!("out:42"),
            1,
            3,
        ),
        (
            "query($v: Encoded) { echo(value: $v) { direct values opaque } }",
            json!({"v":"in:0007"}),
            json!("out:42"),
            1,
            3,
        ),
        (
            r#"query($v: Encoded = "in:0007") { echo(value: $v) { direct values opaque } }"#,
            json!({}),
            json!("out:42"),
            1,
            3,
        ),
        ("{ echo { direct values opaque } }", json!({}), json!("out:42"), 1, 3),
        (
            "query($v: Encoded) { echo(value: $v) { direct values opaque } }",
            json!({}),
            json!("out:42"),
            1,
            3,
        ),
        (
            "{ echo(value: null) { direct values opaque } }",
            json!({}),
            Json::Null,
            0,
            2,
        ),
    ] {
        let before_parse = parses.load(Ordering::SeqCst);
        let before_serialize = serializations.load(Ordering::SeqCst);
        let response = graphql
            .execute_json(
                Request::new(query).variables(Variables::from_json(variables)),
                context(),
            )
            .await;
        assert_eq!(
            response,
            json!({"data":{"echo":{"direct":direct,"values":["out:7",null,"out:9"],"opaque":{"untouched":["in:0007",null,42]}}}})
        );
        assert_eq!(parses.load(Ordering::SeqCst) - before_parse, parse_count);
        assert_eq!(
            serializations.load(Ordering::SeqCst) - before_serialize,
            serialize_count
        );
    }
}

#[tokio::test]
async fn output_conversion_does_not_depend_on_an_input_codec_call() {
    let serializations = Arc::new(AtomicUsize::new(0));
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"scalar Encoded type Query { node: Node! @field(resolver: "Node") } type Node { value: Encoded! }"#,
            )
            .scalar_codec(
                "Encoded",
                counted_codec(Arc::new(AtomicUsize::new(0)), serializations.clone()),
            )
            .resolver("Node", |_| async { Ok(json!({"value":42})) }),
    )
    .unwrap();
    assert_eq!(
        graphql.execute_json("{ node { alias: value } }", context()).await,
        json!({"data":{"node":{"alias":"out:42"}}})
    );
    assert_eq!(serializations.load(Ordering::SeqCst), 1);
}

// Values, nullability, paths and all-leaf counts retain the frozen native
// review_regressions.rs::scalar_list_errors_complete_at_the_actual_item_boundary contract.
#[tokio::test]
async fn indexed_errors_preserve_nullable_siblings_and_bubble_non_null_ancestors() {
    for (ty, values, query, data, path, conversions) in [
        (
            "[Encoded]",
            json!([42, "invalid", 7]),
            "{ sibling visible: values }",
            json!({"sibling":1,"visible":["out:42",null,"out:7"]}),
            json!(["visible", 1]),
            3,
        ),
        (
            "[Encoded!]",
            json!([42, "invalid", 7]),
            "{ sibling visible: values }",
            json!({"sibling":1,"visible":null}),
            json!(["visible", 1]),
            3,
        ),
        (
            "[Encoded!]!",
            json!([42, "invalid", 7]),
            "{ sibling visible: values }",
            Json::Null,
            json!(["visible", 1]),
            3,
        ),
        (
            "[[Encoded]]!",
            json!([[42, "invalid", 7], [9]]),
            "{ outer: node { matrix: values } }",
            json!({"outer":{"matrix":[["out:42",null,"out:7"],["out:9"]]}}),
            json!(["outer", "matrix", 0, 1]),
            4,
        ),
        (
            "[[Encoded!]!]",
            json!([[42, "invalid", 7], [9]]),
            "{ outer: node { matrix: values } }",
            json!({"outer":{"matrix":null}}),
            json!(["outer", "matrix", 0, 1]),
            4,
        ),
    ] {
        let serializations = Arc::new(AtomicUsize::new(0));
        let nested = values.clone();
        let graphql = GraphQL::build(Lighthouse::new()
            .schema_sdl(format!(r#"scalar Encoded type Query {{ sibling: Int! @field(resolver: "Sibling") values: {ty} @field(resolver: "Values") node: Node! @field(resolver: "Node") }} type Node {{ values: {ty} }}"#))
            .scalar_codec("Encoded", counted_codec(Arc::new(AtomicUsize::new(0)), serializations.clone()))
            .resolver("Sibling", |_| async { Ok(json!(1)) })
            .resolver("Values", move |_| { let values = values.clone(); async move { Ok(values) } })
            .resolver("Node", move |_| { let values = nested.clone(); async move { Ok(json!({"values":values})) } })).unwrap();
        let response = graphql.execute_json(query, context()).await;
        assert_eq!(response["data"], data, "{ty}: {response}");
        assert_eq!(response["errors"].as_array().unwrap().len(), 1, "{response}");
        assert_eq!(response["errors"][0]["message"], "Internal server error");
        assert_eq!(response["errors"][0]["path"], path);
        assert_eq!(response["errors"][0]["locations"].as_array().unwrap().len(), 1);
        assert!(response["errors"][0].get("extensions").is_none());
        assert!(!response.to_string().contains("private_scalar_domain_marker"));
        assert_eq!(serializations.load(Ordering::SeqCst), conversions);
        assert_eq!(
            graphql.execute_json("{ sibling }", context()).await,
            json!({"data":{"sibling":1}})
        );
    }
}

#[tokio::test]
async fn structured_errors_and_serialized_null_use_the_actual_item_boundary() {
    for (non_null, serialized_null) in [(false, false), (true, false), (false, true), (true, true)] {
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let graphql = GraphQL::build(Lighthouse::new()
            .schema_sdl(format!(r#"scalar Encoded type Query {{ values: [Encoded{}] @field(resolver: "Values") sibling: Int! @field(resolver: "Sibling") }}"#, if non_null { "!" } else { "" }))
            .scalar_codec("Encoded", ScalarCodec::new(|_| unreachable!("output only"), move |domain| {
                seen.fetch_add(1, Ordering::SeqCst);
                if domain == &json!(-1) {
                    if serialized_null { return Ok(Value::Null); }
                    return Err(Error::validation([("value".into(), vec!["Outside allowed domain".into()])].into_iter().collect()));
                }
                Ok(Value::String(format!("out:{}", domain.as_i64().unwrap())))
            }))
            .resolver("Values", |_| async { Ok(json!([7,-1,9])) })
            .resolver("Sibling", |_| async { Ok(json!(1)) })).unwrap();
        let response = graphql.execute_json("{ alias: values sibling }", context()).await;
        assert_eq!(
            response["data"],
            if non_null {
                json!({"alias":null,"sibling":1})
            } else {
                json!({"alias":["out:7",null,"out:9"],"sibling":1})
            }
        );
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        if serialized_null && !non_null {
            assert!(response.get("errors").is_none(), "{response}");
        } else {
            assert_eq!(response["errors"].as_array().unwrap().len(), 1);
            assert_eq!(response["errors"][0]["path"], json!(["alias", 1]));
            assert_eq!(response["errors"][0]["locations"], json!([{"line":1,"column":3}]));
            if !serialized_null {
                assert_eq!(
                    response["errors"][0]["extensions"],
                    json!({"validation":{"value":["Outside allowed domain"]}})
                );
            } else {
                assert_eq!(response["errors"][0]["message"], "Internal server error");
                assert!(response["errors"][0].get("extensions").is_none());
            }
        }
    }
}

#[tokio::test]
async fn input_errors_precede_business_and_guards_precede_parsing() {
    let parses = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let effects = calls.clone();
    let graphql = GraphQL::build(Lighthouse::new()
        .schema_sdl(r#"scalar Encoded type Query { value(input: Encoded!): Int @field(resolver: "Value") guarded(input: Encoded!): Int @guard @field(resolver: "Value") sibling: Int! @field(resolver: "Sibling") }"#)
        .scalar_codec("Encoded", counted_codec(parses.clone(), Arc::new(AtomicUsize::new(0))))
        .resolver("Value", move |_| { effects.fetch_add(1, Ordering::SeqCst); async { Ok(json!(7)) } })
        .resolver("Sibling", |_| async { Ok(json!(1)) })).unwrap();
    for request in [
        Request::new("{ alias: value(input: 7) sibling }"),
        Request::new("query($v: Encoded!) { alias: value(input: $v) sibling }")
            .variables(Variables::from_json(json!({"v":"invalid"}))),
    ] {
        let response = graphql.execute_json(request, context()).await;
        assert_eq!(response["data"], json!({"alias":null,"sibling":1}));
        assert_eq!(response["errors"].as_array().unwrap().len(), 1);
        assert_eq!(response["errors"][0]["message"], "Expected in:integer");
        assert_eq!(response["errors"][0]["path"], json!(["alias"]));
        assert!(response["errors"][0].get("extensions").is_none());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let before = parses.load(Ordering::SeqCst);
    let rejected = graphql
        .execute_json(r#"{ guarded(input: "in:7") sibling }"#, context())
        .await;
    assert_eq!(rejected["errors"][0]["message"], "Unauthenticated.");
    assert_eq!(parses.load(Ordering::SeqCst), before);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        graphql.execute_json(r#"{ value(input: "in:7") }"#, context()).await,
        json!({"data":{"value":7}})
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn materialized_defaults_recheck_live_predicates_without_a_cache() {
    let allowed = Arc::new(AtomicBool::new(true));
    let predicate = allowed.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let effects = calls.clone();
    let graphql = GraphQL::build(Lighthouse::new()
        .schema_sdl(r#"scalar Legacy input Item { value: Legacy = "allowed" nested: [Item] } type Query { value(input: Item!): Int @field(resolver: "Value") }"#)
        .scalar("Legacy", move |_| predicate.load(Ordering::SeqCst))
        .resolver("Value", move |_| { effects.fetch_add(1, Ordering::SeqCst); async { Ok(json!(1)) } })).unwrap();
    let request = || Request::new("query($v: Item! = {}) { value(input: $v) }");
    assert_eq!(
        graphql.execute_json(request(), context()).await,
        json!({"data":{"value":1}})
    );
    allowed.store(false, Ordering::SeqCst);
    let rejected = graphql.execute_json(request(), context()).await;
    assert!(rejected.get("errors").is_some(), "{rejected}");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn defaults_reject_expansion_cycles_but_accept_finite_recursive_values() {
    for (input, accepted) in [
        ("input Item { next: Item = {} }", false),
        ("input Item { next: Other = {} } input Other { next: Item = {} }", false),
        ("input Item { next: [Item] = [{}] }", false),
        ("input Item { next: Item }", true),
        ("input Item { next: Item = {next: null} }", true),
        ("input Item { next: [Item] = [] }", true),
    ] {
        let result = GraphQL::build(
            Lighthouse::new()
                .schema_sdl(format!(
                    r#"{input} type Query {{ value(input: Item!): Int @field(resolver: "Value") }}"#
                ))
                .resolver("Value", |_| async { panic!("build must not execute callbacks") }),
        );
        assert_eq!(result.is_ok(), accepted, "{input}: {result:?}");
    }
}

#[tokio::test]
async fn aliases_override_qualified_then_basename_then_conventional_bindings() {
    fn named(label: &'static str) -> ScalarCodec {
        ScalarCodec::new(|_| Ok(json!(7)), move |_| Ok(Value::from(label)))
    }
    for (class, alias, expected) in [
        (Some("Codecs\\Integer"), true, "alias"),
        (Some("Codecs\\Integer"), false, "qualified"),
        (Some("Other\\Integer"), false, "basename"),
        (None, false, "convention"),
    ] {
        let declaration = class.map_or("scalar Encoded".into(), |class| {
            format!("scalar Encoded @scalar(class: {class:?})")
        });
        let mut lighthouse = Lighthouse::new()
            .schema_sdl(format!(
                r#"{declaration} type Query {{ value: Encoded @field(resolver: "Value") }}"#
            ))
            .scalar_codec("Encoded", named("convention"))
            .scalar_codec("Codecs\\Integer", named("qualified"))
            .scalar_codec("Integer", named("basename"))
            .scalar_codec("Alias", named("alias"))
            .scalar("Encoded", |_| false)
            .resolver("Value", |_| async { Ok(json!(42)) });
        if alias {
            lighthouse = lighthouse.scalar_alias("Encoded", "Alias");
        }
        let graphql = GraphQL::build(lighthouse).unwrap();
        assert_eq!(
            graphql.execute_json("{ value }", context()).await,
            json!({"data":{"value":expected}})
        );
    }
    let invalid = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(r#"scalar Encoded type Query { value: Encoded @field(resolver: "Value") }"#)
            .scalar_alias("Encoded", "missing")
            .resolver("Value", |_| async { Ok(json!(7)) }),
    );
    assert!(invalid.is_err(), "missing explicit alias target was silently ignored");
}

#[test]
fn codec_callbacks_are_shared_without_requiring_clone_captures() {
    fn shared<T: Send + Sync>() {}
    shared::<ScalarCodec>();
    let domain = std::sync::Mutex::new(7_i64);
    let codec = ScalarCodec::new(
        move |_| Ok(json!(*domain.lock().unwrap())),
        |_| Ok(Value::from("out:7")),
    );
    let _registration = Lighthouse::new()
        .scalar_codec("Encoded", codec.clone())
        .scalar_codec("Other", codec);
}

#[tokio::test]
async fn typed_input_retains_literal_kinds_singletons_omissions_and_opaque_domains() {
    let calls = Arc::new(AtomicUsize::new(0));
    let parsed = calls.clone();
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
            scalar Token
            scalar Opaque
            scalar Mixed
            input Item { token: Token = DEFAULT }
            type Query {
                values(items: [[Item]], optional: Token): Mixed @field(resolver: "Values")
                opaque(value: Opaque!): Opaque! @field(resolver: "Opaque")
            }
        "#,
            )
            .scalar_codec(
                "Token",
                ScalarCodec::new(
                    move |wire| {
                        parsed.fetch_add(1, Ordering::SeqCst);
                        match wire {
                            Value::Enum(name) => Ok(json!({"kind":"enum","text":name.as_str()})),
                            Value::String(text) => Ok(json!({"kind":"string","text":text})),
                            _ => Err(Error::client("Expected token")),
                        }
                    },
                    |_| unreachable!("Token is input only"),
                ),
            )
            .scalar_codec(
                "Opaque",
                ScalarCodec::new(
                    |wire| {
                        assert!(matches!(wire, Value::Object(_)));
                        Ok(json!({"domain":["  untouched  ",null,{"token":"not an input field"}]}))
                    },
                    |domain| {
                        assert_eq!(
                            domain,
                            &json!({"domain":["  untouched  ",null,{"token":"not an input field"}]})
                        );
                        Ok(async_graphql::value!({"wire":[7,null,{"token":"unchanged"}]}))
                    },
                ),
            )
            .resolver("Values", |info| async move { Ok(json!(info.args)) })
            .resolver("Opaque", |info| async move { Ok(info.args["value"].clone()) }),
    )
    .unwrap();
    for (query, variables, expected, parses) in [
        (
            "{ values(items: {token: LITERAL}) }",
            json!({}),
            json!({"items":[[{"token":{"kind":"enum","text":"LITERAL"}}]]}),
            1,
        ),
        (
            r#"{ values(items: {token: "LITERAL"}) }"#,
            json!({}),
            json!({"items":[[{"token":{"kind":"string","text":"LITERAL"}}]]}),
            1,
        ),
        (
            "query($v: Token) { values(items: [[{token: $v}]]) }",
            json!({}),
            json!({"items":[[{"token":{"kind":"enum","text":"DEFAULT"}}]]}),
            1,
        ),
        (
            "query($v: Token) { values(items: [[{token: $v}]]) }",
            json!({"v":null}),
            json!({"items":[[{"token":null}]]}),
            0,
        ),
        (
            "query($items: [[Item]]) { values(items: $items) }",
            json!({"items":{"token":"LITERAL"}}),
            json!({"items":[[{"token":{"kind":"string","text":"LITERAL"}}]]}),
            1,
        ),
        ("query($v: Token) { values(optional: $v) }", json!({}), json!({}), 0),
        ("{ values(optional: null) }", json!({}), json!({"optional":null}), 0),
    ] {
        let before = calls.load(Ordering::SeqCst);
        assert_eq!(
            graphql
                .execute_json(
                    Request::new(query).variables(Variables::from_json(variables)),
                    context()
                )
                .await,
            json!({"data":{"values":expected}})
        );
        assert_eq!(calls.load(Ordering::SeqCst) - before, parses);
    }
    assert_eq!(
        graphql
            .execute_json("{ opaque(value: {token: [1, null]}) }", context())
            .await,
        json!({"data":{"opaque":{"wire":[7,null,{"token":"unchanged"}]}}})
    );
}

#[tokio::test]
async fn nested_guards_deny_before_parsing_and_non_null_input_errors_bubble() {
    let parses = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let effects = calls.clone();
    let graphql = GraphQL::build(Lighthouse::new()
        .schema_sdl(r#"scalar Encoded type Query { node: Node! @field(resolver: "Node") sibling: Int! @field(resolver: "Sibling") } type Node { guarded(input: Encoded!): Int @guard @field(resolver: "Value") required(input: Encoded!): Int! @field(resolver: "Value") }"#)
        .scalar_codec("Encoded", counted_codec(parses.clone(), Arc::new(AtomicUsize::new(0))))
        .resolver("Node", |_| async { Ok(json!({})) })
        .resolver("Sibling", |_| async { Ok(json!(1)) })
        .resolver("Value", move |_| { effects.fetch_add(1, Ordering::SeqCst); async { Ok(json!(7)) } })).unwrap();
    let denied = graphql
        .execute_json(
            r#"{ outer: node { alias: guarded(input: "in:7") } sibling }"#,
            context(),
        )
        .await;
    assert_eq!(denied["data"], json!({"outer":{"alias":null},"sibling":1}));
    assert_eq!(denied["errors"][0]["message"], "Unauthenticated.");
    assert_eq!(denied["errors"][0]["path"], json!(["outer", "alias"]));
    assert_eq!(parses.load(Ordering::SeqCst), 0);
    let rejected = graphql
        .execute_json("{ outer: node { alias: required(input: 7) } sibling }", context())
        .await;
    assert_eq!(rejected["data"], Json::Null);
    assert_eq!(rejected["errors"].as_array().unwrap().len(), 1);
    assert_eq!(rejected["errors"][0]["path"], json!(["outer", "alias"]));
    assert_eq!(parses.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let null = graphql
        .execute_json("{ node { required(input: null) } }", context())
        .await;
    assert!(null.get("errors").is_some());
    assert_eq!(
        parses.load(Ordering::SeqCst),
        1,
        "engine rejects non-null null before parsing"
    );
}

#[tokio::test]
async fn separate_item_errors_keep_real_indices_and_all_successful_siblings() {
    let calls = Arc::new(AtomicUsize::new(0));
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(r#"scalar Encoded type Query { values: [Encoded] @field(resolver: "Values") }"#)
            .scalar_codec("Encoded", counted_codec(Arc::new(AtomicUsize::new(0)), calls.clone()))
            .resolver("Values", |_| async { Ok(json!(["bad", 7, "bad", 9])) }),
    )
    .unwrap();
    let response = graphql.execute_json("{ alias: values }", context()).await;
    assert_eq!(response["data"], json!({"alias":[null,"out:7",null,"out:9"]}));
    let errors = response["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    for index in [0, 2] {
        let error = errors
            .iter()
            .find(|error| error["path"] == json!(["alias", index]))
            .unwrap();
        assert_eq!(error["message"], "Internal server error");
        assert_eq!(error["locations"], json!([{"line":1,"column":3}]));
        assert!(error.get("extensions").is_none());
    }
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[cfg(feature = "laravel")]
mod http {
    use super::*;
    use laravel::config::database::ConnectionConfig;
    use laravel::testing::prelude::*;
    use laravel_lighthouse::LighthouseServiceProvider;

    #[laravel::test]
    async fn provider_single_and_batch_preserve_conversion_errors_and_request_isolation() {
        let provider = LighthouseServiceProvider::new(Lighthouse::new()
            .schema_sdl(r#"scalar Encoded type Query { value(input: Encoded = "in:7"): Encoded @field(resolver: "Value") bad: [Encoded] @field(resolver: "Bad") }"#)
            .scalar_codec("Encoded", counted_codec(Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))))
            .resolver("Value", |info| async move { Ok(info.args["input"].clone()) })
            .resolver("Bad", |_| async { Ok(json!([7,"private_scalar_domain_marker",9])) }));
        let app = Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([
                ("APP_DEBUG", "false"),
                ("LIGHTHOUSE_DEBUG", "false"),
                ("CACHE_STORE", "memory"),
                ("SESSION_DRIVER", "memory"),
                ("QUEUE_CONNECTION", "sync"),
                ("BROADCAST_CONNECTION", "discard"),
                ("WORKFLOW_STORE", "memory"),
                ("FEATURE_STORE", "memory"),
                ("OTEL_SDK_DISABLED", "true"),
            ])
            .with_config(|config, _| {
                config.database.default = "scalar_contract".into();
                let mut connection = ConnectionConfig::new("sqlite::memory:");
                connection.max_connections = 1;
                config.database.add_connection("scalar_contract", connection);
            })
            .with_providers(move |providers| {
                providers.add(provider);
            })
            .create();
        for body in [
            json!({"query":"{ value }"}),
            json!({"query":r#"{ value(input: "in:0007") }"#}),
            json!({"query":"query($v: Encoded) { value(input: $v) }","variables":{"v":"in:7"}}),
            json!({"query":r#"query($v: Encoded = "in:7") { value(input: $v) }"#}),
        ] {
            app.post("/graphql")
                .json(body)
                .await
                .assert_ok()
                .assert_json_path("data.value", "out:7");
        }
        let response = app
            .post("/graphql")
            .json(json!([
                {"query":"{ alias: value(input: 7) }"},
                {"query":"{ alias: bad }"},
                {"query":"{ value }"}
            ]))
            .await;
        response.assert_ok();
        let body = response.json();
        assert_eq!(body[0]["data"], json!({"alias":null}));
        assert_eq!(body[0]["errors"][0]["message"], "Expected in:integer");
        assert_eq!(body[1]["data"], json!({"alias":["out:7",null,"out:9"]}));
        assert_eq!(body[1]["errors"].as_array().unwrap().len(), 1);
        assert_eq!(body[1]["errors"][0]["path"], json!(["alias", 1]));
        assert_eq!(body[1]["errors"][0]["message"], "Internal server error");
        assert!(body[1]["errors"][0].get("extensions").is_none());
        assert!(!body.to_string().contains("private_scalar_domain_marker"));
        assert_eq!(body[2], json!({"data":{"value":"out:7"}}));
        app.post("/graphql")
            .json(json!({"query":"{ value }"}))
            .await
            .assert_ok()
            .assert_json_path("data.value", "out:7");
    }
}
