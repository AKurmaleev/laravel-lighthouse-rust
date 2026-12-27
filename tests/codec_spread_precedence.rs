//! Rule-free precedence of supplied arguments over added @spread defaults.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::rules::FieldRules;
use laravel_lighthouse::schema::Value;
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, ScalarCodec,
    Variables,
};
use serde_json::{Value as Json, json};

#[derive(Clone, Copy, Debug)]
enum Order {
    SpreadFirst,
    DirectFirst,
}

const ORDERS: [Order; 2] = [Order::SpreadFirst, Order::DirectFirst];

#[derive(Default)]
struct Probe {
    parsed: Mutex<Vec<Value>>,
    resolved: Mutex<Vec<Row>>,
    serialized: AtomicUsize,
    reads: AtomicUsize,
    writes: AtomicUsize,
    validations: AtomicUsize,
}

impl DataSource for Probe {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(Error::internal("Unexpected select in rule-free spread fixture.")) })
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(Error::internal("Unexpected aggregate in rule-free spread fixture.")) })
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(Error::internal("Unexpected mutation in rule-free spread fixture.")) })
    }

    fn validate(&self, _: Vec<FieldRules>, _: Row) -> BoxFuture<'_, Result<()>> {
        self.validations.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(Error::internal("Unexpected validation in rule-free spread fixture.")) })
    }
}

struct Run {
    response: Json,
    probe: Arc<Probe>,
}

async fn run(default: &str, typed: bool, order: Order, request: Request) -> Run {
    let probe = Arc::new(Probe::default());
    let args = match order {
        Order::SpreadFirst => "input: Options @spread, token: Token",
        Order::DirectFirst => "token: Token, input: Options @spread",
    };
    let resolved = probe.clone();
    let mut builder = Lighthouse::new()
        .schema_sdl(format!(
            r#"
            scalar Token
            scalar Mixed
            input Options {{ token: Token = "{default}" note: String = "spread" }}
            type Query {{ probe({args}): Mixed @field(resolver: "Probe") }}
            "#,
        ))
        .resolver("Probe", move |info| {
            resolved.resolved.lock().unwrap().push(info.args.clone());
            async move { Ok(Json::Object(info.args)) }
        });
    if typed {
        let parsed = probe.clone();
        let serialized = probe.clone();
        builder = builder.scalar_codec(
            "Token",
            ScalarCodec::new(
                move |wire| {
                    parsed.parsed.lock().unwrap().push(wire.clone());
                    match wire {
                        Value::String(text) => text
                            .strip_prefix("in:")
                            .and_then(|text| text.parse::<i64>().ok())
                            .map(Json::from)
                            .ok_or_else(|| Error::client("Expected in:integer.")),
                        _ => Err(Error::client("Expected in:integer.")),
                    }
                },
                move |_| {
                    serialized.serialized.fetch_add(1, Ordering::SeqCst);
                    Err(Error::internal("Unexpected Token output in rule-free spread fixture."))
                },
            ),
        );
    }
    let graph = GraphQL::build(builder).unwrap();
    assert!(probe.parsed.lock().unwrap().is_empty(), "schema build invoked parse");
    let response = graph.execute_json(request, Context::new(probe.clone())).await;
    assert_eq!(probe.reads.load(Ordering::SeqCst), 0, "{order:?}: {response}");
    assert_eq!(probe.writes.load(Ordering::SeqCst), 0, "{order:?}: {response}");
    assert_eq!(
        probe.validations.load(Ordering::SeqCst),
        0,
        "fixture must remain rule-free: {response}"
    );
    assert_eq!(
        probe.serialized.load(Ordering::SeqCst),
        0,
        "Mixed output must not serialize Token"
    );
    Run { response, probe }
}

fn pair(literal: &str, variable: &str, variables: Json) -> [Request; 2] {
    [
        Request::new(literal),
        Request::new(variable).variables(Variables::from_json(variables)),
    ]
}

fn success(run: &Run, expected: Json) {
    assert_eq!(
        run.response,
        json!({"data":{"sample":expected}}),
        "parse callbacks: {:?}",
        *run.probe.parsed.lock().unwrap()
    );
    let resolved = run.probe.resolved.lock().unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(Json::Object(resolved[0].clone()), expected);
}

// Counts deliberately do not constrain callback order for two explicit leaves.
fn parsed_once_each(run: &Run, expected: &[&str]) {
    let calls = run.probe.parsed.lock().unwrap();
    assert_eq!(calls.len(), expected.len(), "{calls:?}: {}", run.response);
    for text in expected {
        let value = Value::String((*text).into());
        assert_eq!(calls.iter().filter(|wire| **wire == value).count(), 1, "{calls:?}");
    }
}

fn rejection(run: &Run) {
    assert_eq!(run.response["data"], json!({"sample":null}), "{}", run.response);
    let errors = run.response["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{}", run.response);
    assert_eq!(errors[0]["message"], "Expected in:integer.");
    assert_eq!(errors[0]["path"], json!(["sample"]));
    assert_eq!(errors[0]["locations"].as_array().unwrap().len(), 1);
    assert!(errors[0].get("extensions").is_none());
    assert!(run.probe.resolved.lock().unwrap().is_empty());
}

#[tokio::test]
async fn supplied_direct_value_skips_rejected_spread_default() {
    for order in ORDERS {
        for request in pair(
            r#"{ sample: probe(input: {}, token: "in:7") }"#,
            "query($input: Options!, $token: Token!) { sample: probe(input: $input, token: $token) }",
            json!({"input":{},"token":"in:7"}),
        ) {
            let run = run("invalid-default", true, order, request).await;
            success(&run, json!({"token":7,"note":"spread"}));
            parsed_once_each(&run, &["in:7"]);
        }
    }
}

#[tokio::test]
async fn supplied_direct_null_skips_rejected_spread_default() {
    for order in ORDERS {
        for request in pair(
            "{ sample: probe(input: {}, token: null) }",
            "query($input: Options!, $token: Token) { sample: probe(input: $input, token: $token) }",
            json!({"input":{},"token":null}),
        ) {
            let run = run("invalid-default", true, order, request).await;
            success(&run, json!({"token":null,"note":"spread"}));
            parsed_once_each(&run, &[]);
        }
    }
}

#[tokio::test]
async fn supplied_direct_winner_does_not_parse_a_valid_losing_default() {
    for order in ORDERS {
        for (literal, variables, token, calls) in [
            (
                r#"{ sample: probe(input: {}, token: "in:7") }"#,
                json!({"input":{},"token":"in:7"}),
                json!(7),
                vec!["in:7"],
            ),
            (
                "{ sample: probe(input: {}, token: null) }",
                json!({"input":{},"token":null}),
                Json::Null,
                vec![],
            ),
        ] {
            for request in pair(
                literal,
                "query($input: Options!, $token: Token) { sample: probe(input: $input, token: $token) }",
                variables,
            ) {
                let run = run("in:3", true, order, request).await;
                success(&run, json!({"token":token,"note":"spread"}));
                parsed_once_each(&run, &calls);
            }
        }
    }
}

#[tokio::test]
async fn unshadowed_invalid_spread_default_still_rejects() {
    for order in ORDERS {
        for request in [
            Request::new("{ sample: probe(input: {}) }"),
            Request::new("query($input: Options!) { sample: probe(input: $input) }")
                .variables(Variables::from_json(json!({"input":{}}))),
            Request::new("query($token: Token) { sample: probe(input: {}, token: $token) }"),
            Request::new("query($input: Options = {}) { sample: probe(input: $input) }"),
        ] {
            let run = run("invalid-default", true, order, request).await;
            rejection(&run);
            parsed_once_each(&run, &["invalid-default"]);
        }
    }
}

#[tokio::test]
async fn omitted_direct_variable_keeps_unshadowed_spread_default() {
    for order in ORDERS {
        for typed in [false, true] {
            for request in [
                Request::new("{ sample: probe(input: {}) }"),
                Request::new("query($token: Token) { sample: probe(input: {}, token: $token) }"),
                Request::new("query($input: Options!, $token: Token) { sample: probe(input: $input, token: $token) }")
                    .variables(Variables::from_json(json!({"input":{}}))),
            ] {
                let run = run("in:3", typed, order, request).await;
                success(
                    &run,
                    json!({"token":if typed { json!(3) } else { json!("in:3") },"note":"spread"}),
                );
                parsed_once_each(&run, if typed { &["in:3"] } else { &[] });
            }
        }
    }
}

#[tokio::test]
async fn explicit_nested_values_keep_legacy_collision_semantics() {
    for order in ORDERS {
        for typed in [false, true] {
            for request in pair(
                r#"{ sample: probe(input: {token: "in:5"}, token: "in:7") }"#,
                "query($input: Options!, $token: Token!) { sample: probe(input: $input, token: $token) }",
                json!({"input":{"token":"in:5"},"token":"in:7"}),
            ) {
                let run = run("invalid-default", typed, order, request).await;
                let token = match (typed, order) {
                    (true, Order::SpreadFirst) => json!(7),
                    (true, Order::DirectFirst) => json!(5),
                    (false, Order::SpreadFirst) => json!("in:7"),
                    (false, Order::DirectFirst) => json!("in:5"),
                };
                success(&run, json!({"token":token,"note":"spread"}));
                parsed_once_each(&run, if typed { &["in:5", "in:7"] } else { &[] });
            }
        }
    }
}

#[tokio::test]
async fn explicit_invalid_nested_value_still_rejects() {
    for order in ORDERS {
        for request in pair(
            r#"{ sample: probe(input: {token: "invalid-supplied"}, token: "in:7") }"#,
            "query($input: Options!, $token: Token!) { sample: probe(input: $input, token: $token) }",
            json!({"input":{"token":"invalid-supplied"},"token":"in:7"}),
        ) {
            let run = run("in:3", true, order, request).await;
            rejection(&run);
            let calls = run.probe.parsed.lock().unwrap();
            let invalid = Value::String("invalid-supplied".into());
            let direct = Value::String("in:7".into());
            assert_eq!(calls.iter().filter(|wire| **wire == invalid).count(), 1, "{calls:?}");
            let direct_count = calls.iter().filter(|wire| **wire == direct).count();
            assert!(direct_count <= 1, "{calls:?}");
            assert_eq!(calls.len(), 1 + direct_count, "unexpected/default parse: {calls:?}");
        }
    }
}

#[tokio::test]
async fn codec_off_direct_winner_keeps_raw_legacy_precedence() {
    for order in ORDERS {
        for (literal, variables, token) in [
            (
                r#"{ sample: probe(input: {}, token: "in:7") }"#,
                json!({"input":{},"token":"in:7"}),
                json!("in:7"),
            ),
            (
                "{ sample: probe(input: {}, token: null) }",
                json!({"input":{},"token":null}),
                Json::Null,
            ),
        ] {
            for request in pair(
                literal,
                "query($input: Options!, $token: Token) { sample: probe(input: $input, token: $token) }",
                variables,
            ) {
                let run = run("invalid-default", false, order, request).await;
                success(&run, json!({"token":token,"note":"spread"}));
                parsed_once_each(&run, &[]);
            }
        }
    }
}
