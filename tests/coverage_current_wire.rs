//! Owned public-API controls bound to 0.18.1 (8777a70), not a parsed-AST or performance probe.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, Variables,
};
use serde_json::{Value, json};

#[cfg(all(feature = "laravel", feature = "search"))]
mod common;

struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("owned request controls must not select database rows")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Value, Value)>>> {
        panic!("owned request controls must not aggregate database rows")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("owned request controls must not mutate database rows")
    }
}

fn context() -> Context {
    Context::new(Arc::new(NoData))
}

#[tokio::test]
async fn owned_requests_keep_selected_defaults_nulls_and_complexity_fences() {
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::clone(&calls);
    let analysis = Arc::new(Mutex::new(Vec::<Row>::new()));
    let observed = Arc::clone(&analysis);
    let mut lighthouse = Lighthouse::new()
        .schema_sdl(
            r#"type Query {
            value(n: Int): Int @field(resolver: "Value") @complexity(resolver: "Cost")
        }"#,
        )
        .resolver("Value", move |info| {
            entered.fetch_add(1, Ordering::SeqCst);
            async move { Ok(info.args["n"].clone()) }
        })
        .complexity("Cost", move |_, args| {
            observed.lock().unwrap().push(args.clone());
            usize::try_from(args["n"].as_u64().unwrap_or(1)).unwrap()
        });
    lighthouse.settings_mut().max_query_complexity = Some(10);
    lighthouse.settings_mut().debug = false;
    let graphql = GraphQL::build(lighthouse).unwrap();
    let query = r#"
        query First($n: Int = 3, $on: Boolean = true) { selected: value(n: $n) @include(if: $on) }
        query Second($n: Int = 5, $on: Boolean = true) { selected: value(n: $n) @include(if: $on) }
    "#;
    for (operation, variables, data) in [
        (
            "First",
            json!({"payload":{"keep":[1,null,{"x":"original"}]}}),
            json!({"selected":3}),
        ),
        ("Second", json!({}), json!({"selected":5})),
        ("First", json!({"n":7}), json!({"selected":7})),
        ("Second", json!({"n":null}), json!({"selected":null})),
        ("First", json!({"n":4,"on":false}), json!({})),
    ] {
        let request = Request::new(query)
            .operation_name(operation)
            .variables(Variables::from_json(variables));
        let before = serde_json::to_value(&request).unwrap();
        assert_eq!(
            graphql.execute_json(request.clone(), context()).await,
            json!({"data":data})
        );
        assert_eq!(serde_json::to_value(&request).unwrap(), before);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    let rejected = graphql
        .execute_json(
            Request::new(query)
                .operation_name("First")
                .variables(Variables::from_json(json!({"n":11}))),
            context(),
        )
        .await;
    assert_eq!(rejected["data"], Value::Null);
    assert_eq!(rejected["errors"].as_array().unwrap().len(), 1);
    assert_eq!(
        rejected["errors"][0]["message"],
        "Max query complexity should be 10 but got 11."
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        4,
        "complexity rejection must precede resolution"
    );
    assert_eq!(
        graphql.execute_json("{ value(n: 2) }", context()).await,
        json!({"data":{"value":2}})
    );
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    let expected: Vec<Row> = [
        json!({"n":3}),
        json!({"n":5}),
        json!({"n":7}),
        json!({"n":null}),
        json!({"n":4}),
        json!({"n":11}),
        json!({"n":2}),
    ]
    .into_iter()
    .map(|value| value.as_object().unwrap().clone())
    .collect();
    assert_eq!(*analysis.lock().unwrap(), expected);
}

#[tokio::test]
async fn owned_query_text_parse_and_validation_errors_leave_reuse_clean() {
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::clone(&calls);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl("type Query { value: Int! @field(resolver: \"Value\") }")
            .resolver("Value", move |_| {
                entered.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!(7)) }
            }),
    )
    .unwrap();
    let original = Request::new("query Good { value }").operation_name("Good");
    for (text, operation) in [
        ("query {", "Good"),
        ("query Good { missing }", "Good"),
        ("query Good { value }", "Absent"),
    ] {
        let mut changed = original.clone();
        changed.query = text.into();
        changed.operation_name = Some(operation.into());
        let response = graphql.execute_json(changed, context()).await;
        assert!(
            response["errors"].as_array().is_some_and(|errors| !errors.is_empty()),
            "{response}"
        );
        assert_eq!(response["data"], Value::Null, "{response}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    assert_eq!(
        graphql.execute_json(original, context()).await,
        json!({"data":{"value":7}})
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn repeated_fields_with_boolean_defaults_keep_per_request_values_and_counts() {
    let calls = Arc::new(AtomicUsize::new(0));
    let entered = Arc::clone(&calls);
    let mut lighthouse = Lighthouse::new()
        .schema_sdl(
            r#"type Query { item(n: Int): Pair @field(resolver: "Pair") }
            type Pair { a: Int b: Int }"#,
        )
        .resolver("Pair", move |info| {
            entered.fetch_add(1, Ordering::SeqCst);
            async move { Ok(json!({"a":info.args["n"],"b":info.args["n"]})) }
        });
    lighthouse.settings_mut().max_query_complexity = Some(100);
    let graphql = GraphQL::build(lighthouse).unwrap();
    let query = r#"query($n: Int = 3, $on: Boolean = true) {
        item(n: $n) @include(if: $on) { a }
        item(n: $n) { b }
    }"#;
    for (index, (variables, expected)) in [
        (json!({}), json!({"a":3,"b":3})),
        (json!({"n":7,"on":false}), json!({"b":7})),
        (json!({"n":null}), json!({"a":null,"b":null})),
    ]
    .into_iter()
    .enumerate()
    {
        let request = Request::new(query).variables(Variables::from_json(variables));
        assert_eq!(
            graphql.execute_json(request, context()).await,
            json!({"data":{"item":expected}})
        );
        assert_eq!(calls.load(Ordering::SeqCst), index + 1);
    }
    let invalid = graphql
        .execute_json(
            Request::new(query).variables(Variables::from_json(json!({"on":null}))),
            context(),
        )
        .await;
    assert_eq!(
        invalid["errors"][0]["message"],
        r#"Invalid value for argument "if", expected type "Boolean""#
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "explicit null must not acquire the Boolean default"
    );
    assert_eq!(
        graphql
            .execute_json(
                Request::new(query).variables(Variables::from_json(json!({"n":9}))),
                context(),
            )
            .await,
        json!({"data":{"item":{"a":9,"b":9}}})
    );
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[cfg(all(feature = "laravel", feature = "search"))]
mod http {
    use super::common;
    use laravel::testing::prelude::*;
    use laravel_lighthouse::{AssertsGraphQL, Lighthouse, LighthouseConfig, LighthouseServiceProvider};
    use serde_json::{Value, json};

    fn lighthouse() -> Lighthouse {
        Lighthouse::new()
            .schema_sdl(
                r#"
            type Query {
                publicValue: Int! @field(resolver: "Value") @cacheControl(maxAge: 60, scope: PUBLIC)
                privateValue: Int! @field(resolver: "Value") @cacheControl(maxAge: 30, scope: PRIVATE)
                plain: Int! @field(resolver: "Value")
            }
        "#,
            )
            .resolver("Value", |_| async { Ok(json!(7)) })
    }

    fn app(lighthouse: Lighthouse) -> Application {
        common::configure_with(LighthouseServiceProvider::new(lighthouse))
            .with_envs([
                ("APP_ENV", "testing"),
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
                let config = config.section_mut::<LighthouseConfig>();
                config.route_enabled = true;
                config.route_uri = "/graphql".into();
                config.route_group = "none".into();
                config.debug = Some(false);
                config.validate_on_boot = false;
                config.max_query_complexity = 0;
                config.max_query_depth = 0;
            })
            .create()
    }

    fn assert_request_error(body: Value, message: &str) {
        assert_eq!(
            body,
            json!({"errors":[{"message":message,"extensions":{"category":"request"}}]})
        );
    }

    #[laravel::test]
    async fn native_http_single_operation_header_and_error_controls() {
        let app = app(lighthouse());
        for (query, name, header, field) in [
            ("{ publicValue }", None, "max-age=60, public", "publicValue"),
            (
                "query Q { publicValue }",
                Some("Q"),
                "max-age=60, public",
                "publicValue",
            ),
            ("query Q { publicValue }", Some(""), "max-age=60, public", "publicValue"),
            (
                "query Q { privateValue }",
                Some(""),
                "max-age=30, private",
                "privateValue",
            ),
            ("{ privateValue }", None, "max-age=30, private", "privateValue"),
            ("{ plain }", None, "no-cache, private", "plain"),
            (
                "query Public { publicValue } query Private { privateValue }",
                Some("Public"),
                "max-age=60, public",
                "publicValue",
            ),
            (
                "query Public { publicValue } query Private { privateValue }",
                Some("Private"),
                "max-age=30, private",
                "privateValue",
            ),
        ] {
            let mut body = json!({"query":query});
            if let Some(name) = name {
                body["operationName"] = json!(name);
            }
            let response = app.post("/graphql").json(body).await;
            response.assert_ok().assert_graphql_ok();
            assert_eq!(response.json(), json!({"data":{field:7}}));
            assert_eq!(response.header("cache-control"), Some(header));
        }
        for (body, header) in [
            (json!({"query":"query {"}), None),
            (json!({"query":"{ absentField }"}), Some("no-cache, public")),
            (
                json!({"query":"query Q { publicValue }","operationName":"Missing"}),
                Some("no-cache, public"),
            ),
            (json!({}), None),
        ] {
            let response = app.post("/graphql").json(body).await;
            response.assert_ok();
            assert!(
                response.json()["errors"]
                    .as_array()
                    .is_some_and(|errors| !errors.is_empty())
            );
            assert_eq!(response.header("cache-control"), header);
        }
        for body in [json!(true), json!({"query":7})] {
            let response = app.post("/graphql").json(body).await;
            response.assert_ok();
            assert_request_error(response.json(), "The request body must be a JSON GraphQL operation.");
            assert_eq!(response.header("cache-control"), None);
        }
    }

    #[laravel::test]
    async fn native_http_batch_keeps_order_errors_and_no_header() {
        let app = app(lighthouse());
        let response = app
            .post("/graphql")
            .json(json!([
                {"query":"query A { publicValue }","operationName":"A"},
                {"query":"query B { privateValue }","operationName":"B"},
                true, {"query":"query {"}, {"query":"{ plain }"}
            ]))
            .await;
        response.assert_ok();
        let body = response.json();
        assert_eq!(body.as_array().unwrap().len(), 5);
        assert_eq!(body[0], json!({"data":{"publicValue":7}}));
        assert_eq!(body[1], json!({"data":{"privateValue":7}}));
        assert_request_error(body[2].clone(), "The batched operation is not a GraphQL operation.");
        assert!(body[3]["errors"].as_array().is_some_and(|errors| !errors.is_empty()));
        assert_eq!(body[4], json!({"data":{"plain":7}}));
        assert_eq!(response.header("cache-control"), None);
        let empty = app.post("/graphql").json(json!([])).await;
        empty.assert_ok();
        assert_eq!(empty.json(), json!([]));
        assert_eq!(empty.header("cache-control"), None);
    }

    #[laravel::test]
    async fn native_http_schema_without_header_directives_stays_headerless() {
        let app = app(Lighthouse::new()
            .schema_sdl("type Query { value: Int! @field(resolver: \"Value\") }")
            .resolver("Value", |_| async { Ok(json!(7)) }));
        let response = app
            .post("/graphql")
            .json(json!({"query":"query Q { value }","operationName":"Q"}))
            .await;
        response.assert_ok().assert_graphql_ok();
        assert_eq!(response.json(), json!({"data":{"value":7}}));
        assert_eq!(response.header("cache-control"), None);
    }

    #[laravel::test]
    async fn native_http_get_wire_controls() {
        let app = app(lighthouse());
        for (uri, data, header) in [
            (
                "/graphql?query=%7B+publicValue+%7D",
                json!({"publicValue":7}),
                "max-age=60, public",
            ),
            (
                "/graphql?query=query+Q+%7B+privateValue+%7D&operationName=Q",
                json!({"privateValue":7}),
                "max-age=30, private",
            ),
            (
                "/graphql?query=query+Q+%7B+publicValue+%7D&operationName=",
                json!({"publicValue":7}),
                "max-age=60, public",
            ),
            (
                "/graphql?query=%7B+publicValue+%7D&variables=%5B1%5D",
                json!({"publicValue":7}),
                "max-age=60, public",
            ),
            (
                "/graphql?query=query+Public+%7B+publicValue+%7D+query+Private+%7B+privateValue+%7D&operationName=Public",
                json!({"publicValue":7}),
                "max-age=60, public",
            ),
            (
                "/graphql?query=query+Public+%7B+publicValue+%7D+query+Private+%7B+privateValue+%7D&operationName=Private",
                json!({"privateValue":7}),
                "max-age=30, private",
            ),
        ] {
            let response = app.get(uri).await;
            response.assert_ok().assert_graphql_ok();
            assert_eq!(response.json(), json!({"data":data}));
            assert_eq!(response.header("cache-control"), Some(header));
        }
        let response = app.get("/graphql?query=%7B+publicValue+%7D&variables=%7B").await;
        response.assert_ok();
        assert_request_error(response.json(), "The variables are not valid JSON.");
        assert_eq!(response.header("cache-control"), None);
        for (uri, header) in [
            (
                "/graphql?query=query+Q+%7B+publicValue+%7D&operationName=Missing",
                Some("no-cache, public"),
            ),
            ("/graphql?query=query+%7B", None),
        ] {
            let response = app.get(uri).await;
            response.assert_ok();
            assert!(
                response.json()["errors"]
                    .as_array()
                    .is_some_and(|errors| !errors.is_empty())
            );
            assert_eq!(response.header("cache-control"), header);
        }
    }

    #[laravel::test]
    async fn native_http_raw_json_wire_controls() {
        let app = app(lighthouse());
        let response = app
            .post("/graphql")
            .header("content-type", "application/json")
            .body(br#"{"query":"query Q { publicValue }","operationName":"Q"}"#.to_vec())
            .await;
        response.assert_ok().assert_graphql_ok();
        assert_eq!(response.json(), json!({"data":{"publicValue":7}}));
        assert_eq!(response.header("cache-control"), Some("max-age=60, public"));
        // Framework load_input rejects malformed JSON before Lighthouse's valid-scalar fallback.
        for (bytes, message) in [
            (
                b"{".as_slice(),
                "Invalid JSON body: EOF while parsing an object at line 1 column 1",
            ),
            (
                b"not-json".as_slice(),
                "Invalid JSON body: expected ident at line 1 column 2",
            ),
        ] {
            let response = app
                .post("/graphql")
                .header("content-type", "application/json")
                .body(bytes.to_vec())
                .await;
            response.assert_bad_request();
            assert_eq!(response.error().map(ToString::to_string).as_deref(), Some(message));
            response.assert_header_contains("content-type", "text/html");
            let html = response.text();
            assert_eq!(
                html.split_once("<body>").map(|(_, body)| body),
                Some(
                    r#"<div class="laravel-error"><div class="center"><strong>400</strong><span>Bad Request</span></div></div></body></html>"#
                )
            );
            assert!(!html.contains("Invalid JSON body:"));
            assert_eq!(response.header("cache-control"), None);
        }
        let response = app
            .post("/graphql")
            .header("content-type", "application/json")
            .body(b"true".to_vec())
            .await;
        response.assert_ok();
        assert_request_error(response.json(), "The request body must be a JSON GraphQL operation.");
        assert!(response.error().is_none());
        assert_eq!(response.header("cache-control"), None);
    }

    const BOUNDARY: &str = "coverage-current-wire-20261228";

    fn multipart(parts: &[(&str, &str)], ignored_file: bool) -> Vec<u8> {
        let mut body = String::new();
        for (name, value) in parts {
            body.push_str(&format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            ));
        }
        if ignored_file {
            body.push_str(&format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"0\"; filename=\"synthetic.txt\"\r\nContent-Type: text/plain\r\n\r\nsynthetic file bytes\r\n"));
        }
        body.push_str(&format!("--{BOUNDARY}--\r\n"));
        body.into_bytes()
    }

    #[laravel::test]
    async fn native_http_multipart_wire_controls() {
        let app = app(lighthouse());
        let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
        let operation = r#"{"query":"query Q { publicValue }","operationName":"Q"}"#;
        for map in ["{}", "not-json"] {
            let response = app
                .post("/graphql")
                .header("content-type", &content_type)
                .body(multipart(&[("operations", operation), ("map", map)], true))
                .await;
            response.assert_ok().assert_graphql_ok();
            assert_eq!(response.json(), json!({"data":{"publicValue":7}}));
            assert_eq!(response.header("cache-control"), Some("max-age=60, public"));
        }
        let response = app
            .post("/graphql")
            .header("content-type", &content_type)
            .body(multipart(&[("operations", operation)], false))
            .await;
        response.assert_ok().assert_graphql_ok();
        assert_eq!(response.json(), json!({"data":{"publicValue":7}}));
        assert_eq!(response.header("cache-control"), Some("max-age=60, public"));
        let operations = r#"[{"query":"{ publicValue }"},{"query":"{ privateValue }"}]"#;
        let response = app
            .post("/graphql")
            .header("content-type", &content_type)
            .body(multipart(&[("operations", operations), ("map", "{}")], false))
            .await;
        response.assert_ok();
        assert_eq!(
            response.json(),
            json!([{"data":{"publicValue":7}},{"data":{"privateValue":7}}])
        );
        assert_eq!(response.header("cache-control"), None);
        for (parts, message) in [
            (vec![("operations", "{")], "The operations field must be JSON."),
            (vec![("map", "{}")], "The multipart request could not be read."),
        ] {
            let response = app
                .post("/graphql")
                .header("content-type", &content_type)
                .body(multipart(&parts, false))
                .await;
            response.assert_ok();
            assert_request_error(response.json(), message);
            assert_eq!(response.header("cache-control"), None);
        }
    }
}
