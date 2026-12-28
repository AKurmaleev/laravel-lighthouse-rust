//! Section 6.4.4: field errors, their paths (7.1.2) and how null moves up to a nullable position.

use serde_json::{Value, json};

use crate::harness::{Case, case, run};

/// A query whose response has data and an error at each path.
fn failing(name: &'static str, query: &str, data: Value, paths: &[Value]) -> Case {
    let errors: Vec<_> = paths.iter().map(|path| json!({ "path": path })).collect();
    case(
        name,
        query,
        Value::Null,
        None,
        json!({ "data": data, "errors": errors }),
    )
}

#[tokio::test]
async fn null_moves_up_to_the_nearest_nullable_field() {
    run([
        failing(
            "nullable field",
            "{ one fail two }",
            json!({ "one": 1, "fail": null, "two": 2 }),
            &[json!(["fail"])],
        ),
        failing(
            "non-null field",
            "{ box { a failStrict } one }",
            json!({ "box": null, "one": 1 }),
            &[json!(["box", "failStrict"])],
        ),
        failing(
            "past a non-null parent",
            "{ box { box { strictBox { failStrict } } a } }",
            json!({ "box": { "box": null, "a": 1 } }),
            &[json!(["box", "box", "strictBox", "failStrict"])],
        ),
        failing(
            "up to data",
            "{ one strictBox { strictBox { failStrict } } }",
            Value::Null,
            &[json!(["strictBox", "strictBox", "failStrict"])],
        ),
        failing(
            "non-null root field",
            "mutation { failStrict }",
            Value::Null,
            &[json!(["failStrict"])],
        ),
        // 6.4.3: null for a non-null type is a field error of its own.
        failing(
            "null from the resolver",
            "{ box { missing } }",
            json!({ "box": null }),
            &[json!(["box", "missing"])],
        ),
    ])
    .await;
}

#[tokio::test]
async fn null_moves_up_through_lists() {
    // The second box fails its non-null `flaky` field.
    run([
        failing(
            "[T]",
            "{ boxes { flaky } }",
            json!({ "boxes": [{ "flaky": 1 }, null] }),
            &[json!(["boxes", 1, "flaky"])],
        ),
        failing(
            "[T!]",
            "{ boxesOfStrict { flaky } one }",
            json!({ "boxesOfStrict": null, "one": 1 }),
            &[json!(["boxesOfStrict", 1, "flaky"])],
        ),
        failing(
            "[T]!",
            "{ strictBoxes { flaky } }",
            json!({ "strictBoxes": [{ "flaky": 1 }, null] }),
            &[json!(["strictBoxes", 1, "flaky"])],
        ),
        failing(
            "[T!]! at the root",
            "{ strictBoxesOfStrict { flaky } }",
            Value::Null,
            &[json!(["strictBoxesOfStrict", 1, "flaky"])],
        ),
        failing(
            "[T!]! in a nullable object",
            "{ box { strictBoxesOfStrict { flaky } } one }",
            json!({ "box": null, "one": 1 }),
            &[json!(["box", "strictBoxesOfStrict", 1, "flaky"])],
        ),
        // 6.4.3: the path of a null item ends with its index.
        failing(
            "null item in [Int!]",
            "{ result: intsOfStrict one }",
            json!({ "result": null, "one": 1 }),
            &[json!(["result", 1])],
        ),
        failing(
            "null item in [[Int!]]",
            "{ matrixOfStrict }",
            json!({ "matrixOfStrict": [[1, 2], [], null] }),
            &[json!(["matrixOfStrict", 2, 1])],
        ),
        failing(
            "invalid custom scalar before a null item",
            "{ strictShouts one }",
            json!({ "strictShouts": null, "one": 1 }),
            &[json!(["strictShouts", 1])],
        ),
        failing(
            "null item in a required mutation list stops later mutations",
            "mutation { result: strictIntsWithNull save }",
            Value::Null,
            &[json!(["result", 1])],
        )
        .resolves(&["strictIntsWithNull"]),
    ])
    .await;
}

#[tokio::test]
async fn every_failing_field_is_reported() {
    run([
        failing(
            "in different places",
            "{ fail box { fail a } one }",
            json!({ "fail": null, "box": { "fail": null, "a": 1 }, "one": 1 }),
            &[json!(["fail"]), json!(["box", "fail"])],
        ),
        failing(
            "in every list item",
            "{ boxes { a fail } }",
            json!({ "boxes": [{ "a": 1, "fail": null }, { "a": 3, "fail": null }] }),
            &[json!(["boxes", 0, "fail"]), json!(["boxes", 1, "fail"])],
        ),
        // 7.1.2: the path uses response keys.
        failing(
            "under aliases",
            "{ x: boxes { y: flaky } z: fail }",
            json!({ "x": [{ "y": 1 }, null], "z": null }),
            &[json!(["x", 1, "y"]), json!(["z"])],
        ),
        // 6.4.4: one error per field, also when the query repeats it.
        failing(
            "once per field",
            "{ fail fail }",
            json!({ "fail": null }),
            &[json!(["fail"])],
        )
        .resolves(&["fail"]),
        failing(
            "in a merged object",
            "{ box { a } box { failStrict } }",
            json!({ "box": null }),
            &[json!(["box", "failStrict"])],
        ),
    ])
    .await;
}
