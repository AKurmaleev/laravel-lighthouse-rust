//! Section 6.4.3, CompleteValue: lists, and the object type behind an interface or union.

use serde_json::{Value, json};

use crate::harness::{case, data, run};

#[tokio::test]
async fn lists_keep_their_shape() {
    run([
        data("null leaves", "{ ints }", json!({ "ints": [1, null, 3] })),
        data("empty list", "{ empty }", json!({ "empty": [] })),
        data("null list", "{ noList }", json!({ "noList": null })),
        data(
            "nested lists",
            "{ matrix }",
            json!({ "matrix": [[1, 2], [], [3, null]] }),
        ),
        data(
            "objects in nested lists",
            "{ boxGrid { id } }",
            json!({ "boxGrid": [[{ "id": "1" }], [], [{ "id": "3" }]] }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn a_null_item_is_not_completed_further() {
    // 6.4.3: null stays null whatever the item type is, and it is no error where the item is nullable.
    run([
        data(
            "object",
            "{ boxesWithNull { a } }",
            json!({ "boxesWithNull": [{ "a": 1 }, null] }),
        )
        .known_failure("null items of a list are completed as values"),
        data(
            "union",
            "{ petsWithNull { __typename } }",
            json!({ "petsWithNull": [{ "__typename": "Dog" }, null] }),
        )
        .known_failure("null items of a list are completed as values"),
        data("list", "{ matrixWithNull }", json!({ "matrixWithNull": [[1], null] }))
            .known_failure("null items of a list are completed as values"),
    ])
    .await;
}

#[tokio::test]
async fn each_item_has_its_own_concrete_type() {
    run([
        data(
            "interface",
            "{ animals { __typename id } }",
            json!({ "animals": [{ "__typename": "Dog", "id": "1" }, { "__typename": "Cat", "id": "2" }] }),
        ),
        data(
            "union",
            "{ pets { __typename } }",
            json!({ "pets": [{ "__typename": "Dog" }, { "__typename": "Cat" }] }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn an_impossible_type_is_a_field_error() {
    // 6.4.3, ResolveAbstractType must give a possible type.
    let failing = |name, field: &str| {
        case(
            name,
            &format!("{{ {field} {{ __typename }} one }}"),
            Value::Null,
            None,
            json!({ "data": { field: null, "one": 1 }, "errors": [{ "path": [field] }] }),
        )
    };
    run([
        failing("does not implement the interface", "unknownAnimal"),
        failing("not a member of the union", "unknownPet"),
        failing("no type at all", "unnamedAnimal"),
    ])
    .await;
}
