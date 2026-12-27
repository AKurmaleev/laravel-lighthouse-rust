//! Section 7: the entries of the response and of its errors.

use std::sync::Arc;

use laravel_lighthouse::lifecycle::{ExecutionHooks, ExtensionResponse};
use laravel_lighthouse::{Context, Error, GraphQL, Lighthouse, ValidationMessages};
use serde_json::{Value, json};

use crate::fixture::NoData;
use crate::harness::{case, request_error, run};

#[tokio::test]
async fn a_request_error_has_no_data() {
    let none = Value::Null;
    run([
        // 7.1.2
        case("syntax", "{ one", none.clone(), None, request_error()),
        case(
            "no operation",
            "fragment F on Query { one }",
            none.clone(),
            None,
            request_error(),
        ),
        case("validation", "{ one unknown }", none.clone(), None, request_error()),
        // 7.1: "this entry must not be present". The other cases accept null as well, so that this shows up once.
        case("no data entry", "{ unknown }", none, None, request_error())
            .without_data()
            .known_failure("crate: a response always has data, null on a request error"),
    ])
    .await;
}

#[tokio::test]
async fn a_field_error_says_what_failed_and_where() {
    let query = "{\n  one\n  fail\n  failInternal\n}";
    run([
        // 7.1.2: the location is the start of the field, counted from one. The first message comes from the resolver.
        // The crate hides the second one from clients.
        case(
            "message and location",
            query,
            Value::Null,
            None,
            json!({
                "data": { "one": 1, "fail": null, "failInternal": null },
                "errors": [
                    { "message": "It failed.", "path": ["fail"], "locations": [{ "line": 3, "column": 3 }] },
                    {
                        "message": "Internal server error",
                        "path": ["failInternal"],
                        "locations": [{ "line": 4, "column": 3 }],
                    },
                ],
            }),
        ),
    ])
    .await;
}

/// 7.1 and 7.1.2: `extensions` is free for the service, on the response and on each error.
#[tokio::test]
async fn extensions_pass_through() {
    let lighthouse = Lighthouse::new()
        .schema_sdl(r#"type Query { fail: Int @field(resolver: "Fail") }"#)
        .resolver("Fail", |_| async {
            Err(Error::validation(ValidationMessages::from_iter([(
                "name".to_owned(),
                vec!["Too short.".to_owned()],
            )])))
        })
        .lifecycle(|| {
            ExecutionHooks::new().build_extensions_response(|_| {
                Box::pin(async {
                    Ok(Some(ExtensionResponse {
                        key: "trace".into(),
                        content: json!({ "id": [1, null] }),
                    }))
                })
            })
        });
    let response = GraphQL::build(lighthouse)
        .unwrap()
        .execute_json("{ fail }", Context::new(Arc::new(NoData)))
        .await;

    assert_eq!(response["data"], json!({ "fail": null }));
    assert_eq!(response["extensions"], json!({ "trace": { "id": [1, null] } }));
    assert_eq!(
        response["errors"][0]["extensions"],
        json!({ "validation": { "name": ["Too short."] } })
    );
}
