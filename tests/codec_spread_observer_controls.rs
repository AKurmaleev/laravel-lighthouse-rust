//! Preservation boundaries for observer-aware spread defaults and argument namespaces.

use std::any::Any;
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::rules::FieldRules;
use laravel_lighthouse::schema::Value;
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, InjectionValues, Lighthouse, Mutation, MutationOutput, Request, Result, Row,
    ScalarCodec, Variables,
};
use serde_json::{Value as Json, json};

type StoredUpload = (String, Option<String>, String, bool);

#[derive(Default)]
struct Probe {
    parsed: Mutex<Vec<Value>>,
    observed: Mutex<Vec<Row>>,
    validated: Mutex<Vec<Row>>,
    hashed: Mutex<Vec<String>>,
    uploads: Mutex<Vec<StoredUpload>>,
    resolved: Mutex<Vec<Row>>,
}

impl DataSource for Probe {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("custom resolver fixture must not read models")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        panic!("custom resolver fixture must not aggregate models")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("custom resolver fixture must not write models")
    }

    fn validate(&self, _: Vec<FieldRules>, input: Row) -> BoxFuture<'_, Result<()>> {
        self.validated.lock().unwrap().push(input);
        Box::pin(async { Ok(()) })
    }

    fn hash(&self, value: String) -> BoxFuture<'_, Result<String>> {
        self.hashed.lock().unwrap().push(value.clone());
        Box::pin(async move { Ok(format!("hashed:{value}")) })
    }

    fn store_upload(
        &self,
        upload: Arc<dyn Any + Send + Sync>,
        disk: Option<String>,
        path: String,
        public: bool,
    ) -> BoxFuture<'_, Result<String>> {
        let value = upload.downcast_ref::<String>().unwrap().clone();
        self.uploads.lock().unwrap().push((value, disk, path, public));
        Box::pin(async { Ok("stored/file".to_owned()) })
    }
}

async fn run(schema: &str, request: Request, injection: Json, uploads: bool) -> (Json, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let parsed = probe.clone();
    let resolved = probe.clone();
    let observed = probe.clone();
    let graph = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(format!("scalar Token scalar Mixed scalar Upload {schema}"))
            .scalar_codec(
                "Token",
                ScalarCodec::new(
                    move |wire| {
                        parsed.parsed.lock().unwrap().push(wire.clone());
                        match wire {
                            Value::String(text) if text.starts_with("in:") => Ok(json!(format!("parsed:{text}"))),
                            _ => Err(Error::client("Rejected observer token.")),
                        }
                    },
                    |_| panic!("Mixed response must not serialize Token"),
                ),
            )
            .validator("Observe", move |args| {
                observed.observed.lock().unwrap().push(args.clone());
                vec![("token".to_owned(), vec!["nullable".to_owned()])]
            })
            .resolver("Echo", move |info| {
                resolved.resolved.lock().unwrap().push(info.args.clone());
                async move { Ok(Json::Object(info.args)) }
            }),
    )
    .unwrap();
    assert!(probe.parsed.lock().unwrap().is_empty());
    let mut context = Context::new(probe.clone())
        .with_injection_values(InjectionValues::try_new(injection.as_object().unwrap().clone()).unwrap())
        .unwrap();
    if uploads {
        context = context.with_uploads(vec![Arc::new("file bytes".to_owned())]);
    }
    let response = graph.execute_json(request, context).await;
    (response, probe)
}

fn pair(literal: &str, query: &str, variables: Json) -> [Request; 2] {
    [
        Request::new(literal),
        Request::new(query).variables(Variables::from_json(variables)),
    ]
}

fn parsed(probe: &Probe, expected: &[&str]) {
    let calls = probe.parsed.lock().unwrap();
    assert_eq!(calls.len(), expected.len(), "{calls:?}");
    for text in expected {
        assert_eq!(
            calls
                .iter()
                .filter(|value| **value == Value::String((*text).into()))
                .count(),
            1,
            "{calls:?}"
        );
    }
}

#[tokio::test]
async fn rules_validator_and_inject_fields_parse_losing_defaults_but_hash_and_upload_fields_do_not() {
    for (input_marker, token_marker, extra, field_marker) in [
        ("", "@rules(apply: [\"nullable\"])", "", ""),
        ("@validator(class: \"Observe\")", "", "", ""),
        ("", "", "", "@validator(class: \"Observe\")"),
        ("", "", "", "@inject(context: \"server.token\", name: \"token\")"),
    ] {
        let schema = format!(
            "input Options {input_marker} {{ token: Token = \"bad\" {token_marker} {extra} }}
             type Query {{ probe(input: Options @spread, token: Token): Mixed @field(resolver: \"Echo\") {field_marker} }}"
        );
        for request in pair(
            "{ probe(input: {}, token: \"in:7\") }",
            "query($input: Options!, $token: Token!) { probe(input: $input, token: $token) }",
            json!({"input":{},"token":"in:7"}),
        ) {
            let (response, probe) = run(&schema, request, json!({"server":{"token":null}}), false).await;
            assert_eq!(response["data"], json!({"probe":null}), "{schema}: {response}");
            assert_eq!(
                response["errors"][0]["message"], "Rejected observer token.",
                "{response}"
            );
            parsed(&probe, &["bad"]);
            assert!(probe.observed.lock().unwrap().is_empty());
            assert!(probe.validated.lock().unwrap().is_empty());
            assert!(probe.hashed.lock().unwrap().is_empty());
            assert!(probe.uploads.lock().unwrap().is_empty());
            assert!(probe.resolved.lock().unwrap().is_empty());
        }
    }
    for (token_marker, extra) in [("@hash", ""), ("", "file: Upload @upload")] {
        let schema = format!(
            "input Options {{ token: Token = \"bad\" {token_marker} {extra} }}
             type Query {{ probe(input: Options @spread, token: Token): Mixed @field(resolver: \"Echo\") }}"
        );
        for request in pair(
            "{ probe(input: {}, token: \"in:7\") }",
            "query($input: Options!, $token: Token!) { probe(input: $input, token: $token) }",
            json!({"input":{},"token":"in:7"}),
        ) {
            let (response, probe) = run(&schema, request, json!({}), false).await;
            assert_eq!(response, json!({"data":{"probe":{"token":"parsed:in:7"}}}), "{schema}");
            parsed(&probe, &["in:7"]);
            assert!(probe.observed.lock().unwrap().is_empty());
            assert!(probe.validated.lock().unwrap().is_empty());
            assert!(probe.hashed.lock().unwrap().is_empty());
            assert!(probe.uploads.lock().unwrap().is_empty());
            assert_eq!(probe.resolved.lock().unwrap().len(), 1);
        }
    }
}

#[tokio::test]
async fn recursive_validators_observe_complete_parsed_inputs_before_late_discard() {
    let schema = r#"
        input Options @validator(class: "Observe") { token: Token = "in:3" }
        type Query { probe(input: Options @spread, token: Token): Mixed
            @field(resolver: "Echo") @validator(class: "Observe") }
    "#;
    for request in pair(
        "{ probe(input: {}, token: \"in:7\") }",
        "query($input: Options!, $token: Token!) { probe(input: $input, token: $token) }",
        json!({"input":{},"token":"in:7"}),
    ) {
        let (response, probe) = run(schema, request, json!({}), false).await;
        assert_eq!(response, json!({"data":{"probe":{"token":"parsed:in:7"}}}));
        parsed(&probe, &["in:3", "in:7"]);
        let visits = probe.observed.lock().unwrap();
        assert_eq!(visits.len(), 2);
        assert!(visits.iter().any(|row| row.get("token") == Some(&json!("parsed:in:3"))));
        assert!(
            visits
                .iter()
                .any(|row| row.get("input") == Some(&json!({"token":"parsed:in:3"})))
        );
        assert_eq!(
            probe.validated.lock().unwrap()[0]["input"],
            json!({"token":"parsed:in:3"})
        );
    }
}

#[tokio::test]
async fn hash_and_upload_fields_skip_the_losing_default_and_still_store_the_upload() {
    let schema = r#"
        input Options { token: Token = "in:3" @hash file: Upload @upload(disk: "local", path: "assets", public: true) }
        type Query { probe(input: Options @spread, token: Token): Mixed @field(resolver: "Echo") }
    "#;
    let request = Request::new("query($input: Options!) { probe(input: $input, token: \"in:7\") }").variables(
        Variables::from_json(json!({"input":{"file":{"__lighthouse_upload":0}}})),
    );
    let (response, probe) = run(schema, request, json!({}), true).await;
    assert_eq!(
        response,
        json!({"data":{"probe":{"token":"parsed:in:7","file":"stored/file"}}})
    );
    parsed(&probe, &["in:7"]);
    assert!(probe.hashed.lock().unwrap().is_empty());
    assert_eq!(
        *probe.uploads.lock().unwrap(),
        [(
            "file bytes".to_owned(),
            Some("local".to_owned()),
            "assets".to_owned(),
            true
        )]
    );
}

#[tokio::test]
async fn injected_null_and_renamed_winners_keep_complete_input_codec_calls() {
    for value in [json!(null), json!("server value")] {
        let schema = r#"
            input Options { token: Token = "in:3" @rename(attribute: "key") }
            type Query { probe(input: Options @spread, token: Token @rename(attribute: "key")): Mixed
                @field(resolver: "Echo") @inject(context: "server.token", name: "token") }
        "#;
        let (response, probe) = run(
            schema,
            Request::new("{ probe(input: {}, token: \"in:7\") }"),
            json!({"server":{"token":value}}),
            false,
        )
        .await;
        assert_eq!(response, json!({"data":{"probe":{"key":value}}}));
        parsed(&probe, &["in:3", "in:7"]);
    }
}

#[tokio::test]
async fn nested_injection_wins_over_a_renamed_default_after_validation() {
    for fields in [
        r#"key: String token: Token = "in:3" @rename(attribute: "key")"#,
        r#"token: Token = "in:3" @rename(attribute: "key") key: String"#,
    ] {
        let schema = format!(
            r#"
            input Options @validator(class: "Observe") {{ {fields} note: String = "keep" }}
            type Query {{ probe(input: Options!): Mixed @field(resolver: "Echo")
                @inject(context: "server.key", name: "input.key") }}
            "#
        );
        for value in [json!("server value"), Json::Null] {
            for request in pair(
                "{ probe(input: {}) }",
                "query($input: Options!) { probe(input: $input) }",
                json!({"input":{}}),
            ) {
                let (response, probe) = run(&schema, request, json!({"server":{"key":value}}), false).await;
                parsed(&probe, &["in:3"]);
                assert_eq!(probe.observed.lock().unwrap()[0]["token"], "parsed:in:3");
                assert_eq!(
                    response,
                    json!({"data":{"probe":{"input":{"key":value,"note":"keep"}}}})
                );
            }
        }
    }
}

#[tokio::test]
async fn nested_injection_reserves_only_the_visible_spread_name() {
    let schema = r#"
        input Target { key: String }
        input Options {
            target: Target @spread
            fallback: String = "default" @rename(attribute: "key")
            hidden: String @rename(attribute: "note") @drop
            note: String = "keep"
        }
        type Query { probe(input: Options!): Mixed @field(resolver: "Echo")
            @inject(context: "server.key", name: "input.target.key")
            @inject(context: "server.key", name: "input.hidden") }
    "#;
    let (response, _) = run(
        schema,
        Request::new("{ probe(input: {target: {}}) }"),
        json!({"server":{"key":"injected"}}),
        false,
    )
    .await;
    assert_eq!(
        response,
        json!({"data":{"probe":{"input":{"key":"injected","note":"keep"}}}})
    );
}

#[tokio::test]
async fn renamed_collisions_reserve_both_schema_and_final_names_in_either_order() {
    for args in [
        "input: Options @spread, direct: Token @rename(attribute: \"key\")",
        "direct: Token @rename(attribute: \"key\"), input: Options @spread",
    ] {
        let schema = format!(
            r#"
            input Options {{ token: Token = "bad" @rename(attribute: "key") sibling: Token = "in:4" }}
            type Query {{ probe({args}): Mixed @field(resolver: "Echo") }}
        "#
        );
        for request in pair(
            "{ probe(input: {}, direct: \"in:7\") }",
            "query($input: Options!, $direct: Token!) { probe(input: $input, direct: $direct) }",
            json!({"input":{},"direct":"in:7"}),
        ) {
            let (response, probe) = run(&schema, request, json!({}), false).await;
            assert_eq!(
                response,
                json!({"data":{"probe":{"key":"parsed:in:7","sibling":"parsed:in:4"}}})
            );
            parsed(&probe, &["in:7", "in:4"]);
        }
    }
}

#[tokio::test]
async fn separate_spread_paths_keep_surviving_siblings_and_first_default_reservation() {
    let schema = r#"
        input First { token: Token = "in:3" left: Token = "in:4" }
        input Second { token: Token = "bad" right: Token = "in:5" }
        type Query { probe(a: First @spread, b: Second @spread): Mixed @field(resolver: "Echo") }
    "#;
    let (response, probe) = run(schema, Request::new("{ probe(a: {}, b: {}) }"), json!({}), false).await;
    assert_eq!(
        response,
        json!({"data":{"probe":{"token":"parsed:in:3","left":"parsed:in:4","right":"parsed:in:5"}}})
    );
    parsed(&probe, &["in:3", "in:4", "in:5"]);
}

#[tokio::test]
async fn same_input_type_at_two_spread_paths_does_not_hide_ordinary_object_values() {
    let schema = r#"
        input Options { token: Token = "bad" }
        type Query { probe(a: Options @spread, b: Options @spread, ordinary: Options, token: Token): Mixed @field(resolver: "Echo") }
    "#;
    let (response, probe) = run(
        schema,
        Request::new("{ probe(a: {}, b: {}, ordinary: {token: \"in:5\"}, token: \"in:7\") }"),
        json!({}),
        false,
    )
    .await;
    assert_eq!(
        response,
        json!({"data":{"probe":{"ordinary":{"token":"parsed:in:5"},"token":"parsed:in:7"}}})
    );
    parsed(&probe, &["in:5", "in:7"]);
    let (response, probe) = run(
        schema,
        Request::new("{ probe(a: {}, b: {}, ordinary: {token: \"bad\"}, token: \"in:7\") }"),
        json!({}),
        false,
    )
    .await;
    assert_eq!(response["errors"][0]["message"], "Rejected observer token.");
    parsed(&probe, &["bad"]);
    assert!(probe.resolved.lock().unwrap().is_empty());
}

#[tokio::test]
async fn omitted_direct_argument_uses_its_schema_default_but_explicit_null_reserves_it() {
    let schema = r#"
        input Options { token: Token = "bad" }
        type Query { probe(input: Options @spread, token: Token = "in:9"): Mixed @field(resolver: "Echo") }
    "#;
    for request in [
        Request::new("{ probe(input: {}) }"),
        Request::new("query($token: Token) { probe(input: {}, token: $token) }"),
    ] {
        let (response, probe) = run(schema, request, json!({}), false).await;
        assert_eq!(response, json!({"data":{"probe":{"token":"parsed:in:9"}}}));
        parsed(&probe, &["in:9"]);
    }
    let (response, probe) = run(
        schema,
        Request::new("{ probe(input: {}, token: null) }"),
        json!({}),
        false,
    )
    .await;
    assert_eq!(response, json!({"data":{"probe":{"token":null}}}));
    parsed(&probe, &[]);
}
