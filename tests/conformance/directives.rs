//! Section 3.13.1 and 3.13.2: `@skip` and `@include`, applied by CollectFields in 6.3.2.

use serde_json::{Value, json};

use crate::harness::{case, data, request_error, run};

#[tokio::test]
async fn conditions_come_from_literals_and_variables() {
    let one = |name, declaration: &str, directive: &str, variables, kept: bool| {
        let query = format!("query{declaration} {{ one {directive} two }}");
        if kept {
            case(name, &query, variables, None, json!({ "data": { "one": 1, "two": 2 } })).resolves(&["one", "two"])
        } else {
            case(name, &query, variables, None, json!({ "data": { "two": 2 } })).resolves(&["two"])
        }
    };
    let none = Value::Null;
    run([
        one("skip true", "", "@skip(if: true)", none.clone(), false),
        one("skip false", "", "@skip(if: false)", none.clone(), true),
        one("include true", "", "@include(if: true)", none.clone(), true),
        one("include false", "", "@include(if: false)", none.clone(), false),
        one(
            "variable",
            "($v: Boolean!)",
            "@skip(if: $v)",
            json!({ "v": true }),
            false,
        ),
        one(
            "default",
            "($v: Boolean! = false)",
            "@include(if: $v)",
            none.clone(),
            false,
        ),
        one(
            "sent over the default",
            "($v: Boolean = false)",
            "@include(if: $v)",
            json!({ "v": true }),
            true,
        ),
        // 3.13.2: a field stays only if neither directive removes it. The order does not count.
        one(
            "both, skipped",
            "",
            "@skip(if: true) @include(if: true)",
            none.clone(),
            false,
        ),
        one(
            "both, not included",
            "",
            "@include(if: false) @skip(if: false)",
            none.clone(),
            false,
        ),
        one("both, kept", "", "@skip(if: false) @include(if: true)", none, true),
        // 5.4.2.1
        case("no condition", "{ one @skip two }", Value::Null, None, request_error()),
    ])
    .await;
}

#[tokio::test]
async fn conditions_apply_to_fragments() {
    run([
        data(
            "spread",
            "{ box { a ...F @skip(if: true) } } fragment F on Box { b }",
            json!({ "box": { "a": 1 } }),
        ),
        data(
            "inline fragment",
            "{ box { a ... on Box @include(if: false) { b } } }",
            json!({ "box": { "a": 1 } }),
        ),
        data(
            "inline without a type",
            "{ box { a ... @include(if: false) { b } } }",
            json!({ "box": { "a": 1 } }),
        ),
        data(
            "field inside a fragment",
            "{ box { ... { a b @skip(if: true) } } }",
            json!({ "box": { "a": 1 } }),
        ),
        // 6.3.2: a skipped spread does not count as visited.
        data(
            "a second spread of a skipped fragment",
            "{ box { ...F @skip(if: true) ...F } } fragment F on Box { b }",
            json!({ "box": { "b": 2 } }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn a_skipped_field_leaves_no_trace() {
    run([
        // 6.3.2: the skipped occurrence is not collected, so it takes no place and adds no selections.
        data(
            "a repeated field",
            "{ box @skip(if: true) { a } one box { b } }",
            json!({ "one": 1, "box": { "b": 2 } }),
        )
        .resolves(&["one", "box"]),
        // 6.4: it cannot fail either.
        data(
            "a failing field",
            "{ one failStrict @skip(if: true) }",
            json!({ "one": 1 }),
        )
        .resolves(&["one"]),
        // 6.3: no collected fields give an empty map.
        data("all root fields", "{ one @skip(if: true) }", json!({}))
            .known_failure("data is null when every root field is skipped"),
        data(
            "all fields of an object",
            "{ box { a @skip(if: true) } one }",
            json!({ "box": {}, "one": 1 }),
        )
        .known_failure("an object without collected fields is null"),
        data(
            "all fields of one occurrence",
            "{ box { a @skip(if: true) } box { b } }",
            json!({ "box": { "b": 2 } }),
        )
        .known_failure("an object without collected fields is null and hides its other occurrence"),
    ])
    .await;
}
