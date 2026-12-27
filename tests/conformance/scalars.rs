//! Section 3.5, 3.9 and 6.4.3: coercing what a resolver returns to the type of its field.

use serde_json::{Value, json};

use crate::harness::{case, data, run};

#[tokio::test]
async fn results_are_coerced_to_the_field_type() {
    run([
        data("largest int", "{ largest }", json!({ "largest": 2_147_483_647 })), // 3.5.1
        data("whole float for an int", "{ wholeNumber }", json!({ "wholeNumber": 2 })), // 3.5.1
        data("int for a float", "{ intAsFloat }", json!({ "intAsFloat": 3 })),   // 3.5.2
        // 3.5.5: always a string.
        data(
            "ids",
            "{ numberAsId textAsId }",
            json!({ "numberAsId": "7", "textAsId": "a-1" }),
        ),
        data("enum", "{ color }", json!({ "color": "GREEN" })), // 3.9
        data("custom scalar", "{ shout }", json!({ "shout": "HI" })), // 3.5
    ])
    .await;
}

#[tokio::test]
async fn results_that_do_not_fit_are_field_errors() {
    let failing = |name, field: &str, selection: &str| {
        case(
            name,
            &format!("{{ {field} {selection} one }}"),
            Value::Null,
            None,
            json!({ "data": { field: null, "one": 1 }, "errors": [{ "path": [field] }] }),
        )
    };
    run([
        failing("fraction for an int", "fraction", "").known_failure("Int returns any number"), // 3.5.1
        failing("text for an int", "word", "").known_failure("Int returns text"),               // 3.5.1
        failing("int beyond 32 bits", "tooLarge", "").known_failure("Int returns 64-bit values"), // 3.5.1
        // 3.5.2
        failing("not a number", "notANumber", "")
            .known_failure("crate: a Float that is not finite becomes null without an error"),
        failing("object for a string", "objectAsString", "").known_failure("String returns any value"), // 3.5.3
        failing("unknown enum value", "unknownColor", ""),                                              // 3.9
        failing("custom scalar", "brokenShout", ""),                                                    // 3.5
        // 6.4.3
        failing("no list for a list", "leafAsList", ""),
        failing("a list for a leaf", "listAsLeaf", "").known_failure("Int returns a list"),
        failing("a leaf for an object", "leafAsObject", "{ id }"),
        // 6.4.4: only the item that does not fit becomes null.
        case(
            "one item of a list",
            "{ colors }",
            Value::Null,
            None,
            json!({ "data": { "colors": ["RED", null, "BLUE"] }, "errors": [{ "path": ["colors", 1] }] }),
        )
        .known_failure("crate: an item that does not fit fails the whole list"),
    ])
    .await;
}
