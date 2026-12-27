//! Section 6.3.2, CollectFields: fragments and the types they apply to.

use serde_json::json;

use crate::harness::{data, run};

#[tokio::test]
async fn fragments_add_their_fields_in_place() {
    run([
        data(
            "named",
            "{ box { b ...F id } } fragment F on Box { a }",
            json!({ "box": { "b": 2, "a": 1, "id": "1" } }),
        ),
        data(
            "inline with a type condition",
            "{ box { b ... on Box { a } } }",
            json!({ "box": { "b": 2, "a": 1 } }),
        ),
        data(
            "inline without one",
            "{ box { b ... { a } } }",
            json!({ "box": { "b": 2, "a": 1 } }),
        ),
        data(
            "nested",
            "{ box { ...F } } fragment F on Box { a ...G } fragment G on Box { ... { b } }",
            json!({ "box": { "a": 1, "b": 2 } }),
        ),
        data(
            "on the query root",
            "{ ...F two } fragment F on Query { one }",
            json!({ "one": 1, "two": 2 }),
        ),
        data(
            "on the mutation root",
            "mutation { ...F b: save } fragment F on Mutation { a: slowSave }",
            json!({ "a": 1, "b": 2 }),
        )
        .runs(&["start slowSave", "end slowSave", "start save", "end save"]),
    ])
    .await;
}

#[tokio::test]
async fn a_type_condition_selects_the_concrete_type() {
    // 6.3.2, DoesFragmentTypeApply
    run([
        data(
            "members of an interface",
            "{ animals { name ... on Dog { barks } ... on Cat { lives } } }",
            json!({ "animals": [{ "name": "Rex", "barks": true }, { "name": "Tom", "lives": 9 }] }),
        ),
        data(
            "members of a union",
            "{ pets { ...D ...C } } fragment D on Dog { barks } fragment C on Cat { lives }",
            json!({ "pets": [{ "barks": true }, { "lives": 9 }] }),
        ),
        data(
            "an interface on a union",
            "{ pet { ... on Animal { name } } }",
            json!({ "pet": { "name": "Tom" } }),
        ),
        data(
            "an interface on an object",
            "{ pet { ... on Cat { ... on Animal { name } } } }",
            json!({ "pet": { "name": "Tom" } }),
        ),
        data(
            "a union on itself",
            "{ pet { ...P } } fragment P on Pet { ... on Cat { lives } }",
            json!({ "pet": { "lives": 9 } }),
        )
        .known_failure("a fragment on a union never applies"),
        data(
            "a union on an interface",
            "{ animal { ... on Pet { ... on Dog { barks } } } }",
            json!({ "animal": { "barks": true } }),
        )
        .known_failure("a fragment on a union never applies"),
        // 6.4.3: an object without matching fields is an empty map.
        data("no match", "{ pet { ... on Dog { barks } } }", json!({ "pet": {} }))
            .known_failure("an object without collected fields is null"),
    ])
    .await;
}

#[tokio::test]
async fn fields_merge_across_fragments() {
    run([
        // 6.3.2: one response key, one call.
        data(
            "with the field itself",
            "{ box { a } ...F ... on Query { box { id } } } fragment F on Query { box { b } }",
            json!({ "box": { "a": 1, "b": 2, "id": "1" } }),
        )
        .resolves(&["box"]),
        data(
            "the same fragment twice",
            "mutation { ...F ...F } fragment F on Mutation { save }",
            json!({ "save": 1 }),
        )
        .resolves(&["save"]),
        // 5.3.2: fields of different object types never meet, so one key may mean another field on each.
        data(
            "one key for different types",
            "{ animals { ... on Dog { label: name } ... on Cat { label: nick } } }",
            json!({ "animals": [{ "label": "Rex" }, { "label": "Tommy" }] }),
        ),
    ])
    .await;
}
