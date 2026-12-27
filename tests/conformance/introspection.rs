//! Section 4.2: a few queries that any engine with introspection answers alike.

use serde_json::{Value, json};

use crate::harness::{case, data, run};

#[tokio::test]
async fn the_schema_names_its_root_types() {
    // 4.2.1
    run([data(
        "root types",
        "{ __schema { queryType { name } mutationType { name } subscriptionType { name } } one }",
        json!({
            "__schema": {
                "queryType": { "name": "Query" },
                "mutationType": { "name": "Mutation" },
                "subscriptionType": null,
            },
            "one": 1,
        }),
    )])
    .await;
}

#[tokio::test]
async fn types_describe_themselves() {
    let kind = |kind: &str| json!({ "kind": kind });
    run([
        // 4.2.2
        data(
            "kinds",
            r#"{
                object: __type(name: "Box") { kind }
                interface: __type(name: "Animal") { kind }
                union: __type(name: "Pet") { kind }
                enum: __type(name: "Color") { kind }
                input: __type(name: "Point") { kind }
                scalar: __type(name: "JSON") { kind }
                unknown: __type(name: "Nobody") { kind }
            }"#,
            json!({
                "object": kind("OBJECT"),
                "interface": kind("INTERFACE"),
                "union": kind("UNION"),
                "enum": kind("ENUM"),
                "input": kind("INPUT_OBJECT"),
                "scalar": kind("SCALAR"),
                "unknown": null,
            }),
        ),
        // 4.2.2: non-null and list types wrap the named type.
        data(
            "fields and wrapped types",
            r#"{ __type(name: "Dog") {
                interfaces { name }
                fields { name type { kind name ofType { kind name } } }
            } }"#,
            json!({ "__type": {
                "interfaces": [{ "name": "Animal" }],
                "fields": [
                    { "name": "id", "type": {
                        "kind": "NON_NULL", "name": null, "ofType": { "kind": "SCALAR", "name": "ID" },
                    } },
                    { "name": "name", "type": { "kind": "SCALAR", "name": "String", "ofType": null } },
                    { "name": "barks", "type": { "kind": "SCALAR", "name": "Boolean", "ofType": null } },
                ],
            } }),
        ),
        // 4.2.4: the default is written as a GraphQL literal.
        data(
            "input fields",
            r#"{ __type(name: "Point") { inputFields { name defaultValue } } }"#,
            json!({ "__type": { "inputFields": [
                { "name": "x", "defaultValue": null },
                { "name": "y", "defaultValue": "5" },
                { "name": "color", "defaultValue": null },
                { "name": "tags", "defaultValue": null },
                { "name": "inner", "defaultValue": null },
            ] } }),
        ),
        // 4.2: introspection fields follow the rules of other fields, here merging and descriptions.
        data(
            "repeated",
            r#"{ __type(name: "Color") { name } __type(name: "Color") { description } }"#,
            json!({ "__type": { "name": "Color", "description": "The colors." } }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn deprecated_members_are_shown_on_request() {
    run([
        // 4.2.2: `includeDeprecated` is false by default.
        data(
            "enum values",
            r#"{ __type(name: "Color") {
                enumValues { name }
                all: enumValues(includeDeprecated: true) { name isDeprecated deprecationReason }
            } }"#,
            json!({ "__type": {
                "enumValues": [{ "name": "RED" }, { "name": "GREEN" }],
                "all": [
                    { "name": "RED", "isDeprecated": false, "deprecationReason": null },
                    { "name": "GREEN", "isDeprecated": false, "deprecationReason": null },
                    { "name": "BLUE", "isDeprecated": true, "deprecationReason": "Out of paint." },
                ],
            } }),
        ),
        // 3.13.3: a deprecated field still works.
        case(
            "deprecated field",
            "{ old }",
            Value::Null,
            None,
            json!({ "data": { "old": 1 } }),
        ),
    ])
    .await;
}
