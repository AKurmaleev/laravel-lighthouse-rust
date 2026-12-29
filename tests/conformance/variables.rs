//! Sections 5.8.5, 6.1.2 and 6.4.1, validating variable positions, coercing values and using them in arguments.

use serde_json::{Value, json};

use crate::harness::{Case, case, request_error, run};

/// `args` with one variable `$v`, and what its resolver receives.
fn sent(name: &'static str, ty: &str, argument: &str, variables: Value, received: Value) -> Case {
    let query = format!("query($v: {ty}) {{ args({argument}) }}");
    case(name, &query, variables, None, json!({ "data": { "args": received } }))
}

fn rejected(name: &'static str, ty: &str, argument: &str, variables: Value) -> Case {
    let query = format!("query($v: {ty}) {{ args({argument}) }}");
    case(name, &query, variables, None, request_error())
}

#[tokio::test]
async fn values_are_coerced_to_the_variable_type() {
    run([
        sent("int", "Int", "int: $v", json!({ "v": 1 }), json!({ "int": 1 })), // 3.5.1
        // 3.5: a number without a fractional part is an integer, however the transport writes it.
        sent(
            "1.0 for an int",
            "Int",
            "int: $v",
            json!({ "v": 1.0 }),
            json!({ "int": 1 }),
        )
        .known_failure("Int rejects 1.0"),
        // 3.5.2
        sent(
            "int for a float",
            "Float",
            "float: $v",
            json!({ "v": 1 }),
            json!({ "float": 1 }),
        ),
        // 3.5.5
        case(
            "int for an id",
            "query($v: ID) { echoId(id: $v) }",
            json!({ "v": 4 }),
            None,
            json!({ "data": { "echoId": "4" } }),
        ),
        // 3.9: a transport without enum values sends the name as a string.
        sent(
            "enum",
            "Color",
            "color: $v",
            json!({ "v": "RED" }),
            json!({ "color": "RED" }),
        ),
        // 3.11
        sent(
            "one value for a list",
            "[Int]",
            "ints: $v",
            json!({ "v": 1 }),
            json!({ "ints": [1] }),
        ),
        // 3.10: defaults apply inside the value.
        sent(
            "input object",
            "Point",
            "point: $v",
            json!({ "v": { "x": 1, "inner": { "x": 2, "y": null } } }),
            json!({ "point": { "inner": { "x": 2, "y": null }, "x": 1, "y": 5 } }),
        ),
        sent(
            "finite recursive input variable",
            "Node",
            "node: $v",
            json!({ "v": { "x": 9, "next": { "next": null } } }),
            json!({ "node": { "next": { "next": null, "x": 1 }, "x": 9 } }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn values_of_another_type_are_rejected() {
    run([
        rejected("string for an int", "Int", "int: $v", json!({ "v": "1" })), // 3.5.1
        // 3.5.1
        rejected(
            "int beyond 32 bits",
            "Int",
            "int: $v",
            json!({ "v": 2_147_483_648_u32 }),
        )
        .known_failure("Int accepts 64-bit values"),
        rejected("int for a string", "String", "string: $v", json!({ "v": 1 })), // 3.5.3
        rejected("unknown enum value", "Color", "color: $v", json!({ "v": "PINK" })), // 3.9
        rejected("custom scalar", "Even", "even: $v", json!({ "v": 3 })),        // 3.5
        // 3.12
        rejected(
            "null in a list of non-null",
            "[Int!]",
            "strictInts: $v",
            json!({ "v": [1, null] }),
        ),
        rejected("missing input field", "Point", "point: $v", json!({ "v": { "y": 1 } })), // 3.10
        // 3.10
        rejected(
            "unknown input field",
            "Point",
            "point: $v",
            json!({ "v": { "x": 1, "z": 1 } }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn absent_null_and_default_values_differ() {
    let defaulted = |name, ty: &str, variables, received: Value| {
        let query = format!("query($v: {ty}) {{ defaulted(n: $v) }}");
        case(
            name,
            &query,
            variables,
            None,
            json!({ "data": { "defaulted": received } }),
        )
    };
    run([
        sent("variable default", "Int = 3", "int: $v", json!({}), json!({ "int": 3 })),
        sent(
            "a value replaces the default",
            "Int = 3",
            "int: $v",
            json!({ "v": 4 }),
            json!({ "int": 4 }),
        ),
        sent(
            "null replaces the default",
            "Int = 3",
            "int: $v",
            json!({ "v": null }),
            json!({ "int": null }),
        ),
        sent("null", "Int", "int: $v", json!({ "v": null }), json!({ "int": null })),
        // 6.4.1: an absent variable leaves the argument out, so the argument's own default applies.
        sent("absent", "Int", "int: $v", json!({}), json!({})),
        defaulted("absent uses the argument default", "Int", json!({}), json!({ "n": 7 })),
        defaulted(
            "null keeps the argument default out",
            "Int",
            json!({ "v": null }),
            json!({ "n": null }),
        ),
        defaulted(
            "the variable default goes first",
            "Int = 3",
            json!({}),
            json!({ "n": 3 }),
        ),
        defaulted(
            "a null default is a value",
            "Int = null",
            json!({}),
            json!({ "n": null }),
        ),
        // 6.1.2: a default is coerced like a value.
        sent(
            "coerced default",
            "Point = {x: 1, y: 2, tags: \"t\"}",
            "point: $v",
            json!({}),
            json!({ "point": { "tags": ["t"], "x": 1, "y": 2 } }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn variables_inside_lists_and_objects() {
    run([
        sent(
            "list item",
            "Int",
            "ints: [1, $v]",
            json!({ "v": 2 }),
            json!({ "ints": [1, 2] }),
        ),
        sent(
            "input field",
            "Int!",
            "point: {x: 1, y: 3, inner: {x: $v, y: 4}}",
            json!({ "v": 2 }),
            json!({ "point": { "inner": { "x": 2, "y": 4 }, "x": 1, "y": 3 } }),
        ),
        // 3.10: an absent variable is an absent field.
        sent(
            "absent in an input field with a default",
            "Int",
            "point: {x: 1, y: $v}",
            json!({}),
            json!({ "point": { "x": 1, "y": 5 } }),
        ),
        sent(
            "absent in an input field without a default",
            "Color",
            "point: {x: 1, y: 2, color: $v}",
            json!({}),
            json!({ "point": { "x": 1, "y": 2 } }),
        ),
        sent(
            "null in an input field",
            "Int",
            "point: {x: 1, y: $v}",
            json!({ "v": null }),
            json!({ "point": { "x": 1, "y": null } }),
        ),
    ])
    .await;
}

#[tokio::test]
async fn non_null_positions() {
    let required = |name, ty: &str, variables, expected| {
        let query = format!("query($v: {ty}) {{ required(n: $v) one }}");
        case(name, &query, variables, None, expected)
    };
    let received = |n: i32| json!({ "data": { "required": { "n": n }, "one": 1 } });
    run([
        // 6.1.2
        required("missing", "Int!", json!({}), request_error()),
        required("null", "Int!", json!({ "v": null }), request_error()),
        required("a non-null type with a default", "Int! = 3", json!({}), received(3)),
        // 5.8.5: a nullable variable is allowed here when it has a default other than null.
        required("nullable without a default", "Int", json!({ "v": 1 }), request_error()),
        required("nullable with a default", "Int = 3", json!({}), received(3)),
        // 6.4.1: null then only shows up while the field runs, so the field fails and the rest does not.
        required(
            "nullable with a default, sent as null",
            "Int = 3",
            json!({ "v": null }),
            json!({ "data": { "required": null, "one": 1 }, "errors": [{ "path": ["required"] }] }),
        )
        .known_failure("the whole request is rejected"),
    ])
    .await;
}

#[tokio::test]
async fn variables_are_checked_before_any_field_runs() {
    run([
        // 6.1.2: also when the only field that uses the variable is skipped.
        case(
            "missing for a skipped field",
            "query($v: Int!, $s: Boolean!) { one required(n: $v) @skip(if: $s) }",
            json!({ "s": true }),
            None,
            request_error(),
        ),
        case(
            "missing for a field after an earlier mutation field",
            "mutation($v: Int!) { slowSave save(x: $v) }",
            json!({}),
            None,
            request_error(),
        ),
        case(
            "null for a non-null variable at a nullable argument after an earlier mutation field",
            "mutation($v: Int!) { slowSave save(x: $v) }",
            json!({ "v": null }),
            None,
            request_error(),
        ),
        case(
            "null for a non-null variable with a default on a skipped field",
            "mutation($v: Int! = 3) { slowSave save(x: $v) @skip(if: true) }",
            json!({ "v": null }),
            None,
            request_error(),
        ),
        case(
            "missing variable in the selected operation",
            "query Needs($v: Int!) { required(n: $v) } query Other { one }",
            json!({}),
            Some("Needs"),
            request_error(),
        ),
        case(
            "missing variable in an unselected operation",
            "query Needs($v: Int!) { required(n: $v) } query Other { one }",
            json!({}),
            Some("Other"),
            json!({ "data": { "one": 1 } }),
        )
        .resolves(&["one"]),
        // 6.1.2: only declared variables are read.
        case(
            "undeclared value",
            "{ one }",
            json!({ "other": 1 }),
            None,
            json!({ "data": { "one": 1 } }),
        ),
        // 5.8.3 and 5.8.4
        case(
            "undefined variable",
            "{ args(int: $v) }",
            json!({ "v": 1 }),
            None,
            request_error(),
        ),
        case(
            "unused variable",
            "query($v: Int) { one }",
            json!({ "v": 1 }),
            None,
            request_error(),
        ),
    ])
    .await;
}

#[tokio::test]
async fn variable_types_must_be_valid_at_each_input_position() {
    let shared = "query A($v: Int!) { ...F } query B($v: Int) { ...F } fragment F on Query { required(n: $v) }";
    run([
        // 5.8.5: matching JSON values do not make different named types or list wrappers compatible.
        rejected("wrong named type", "ID!", "string: $v", json!({ "v": "1" })),
        rejected("scalar in list position", "Int!", "ints: $v", json!({ "v": 1 })),
        rejected("list item position", "Int", "strictInts: [$v]", json!({ "v": 1 })),
        rejected(
            "a default cannot relax item types",
            "[Int] = []",
            "strictInts: $v",
            json!({}),
        ),
        rejected(
            "nested input field",
            "Int",
            "point: {x: 1, inner: {x: $v}}",
            json!({ "v": 1 }),
        ),
        sent(
            "stricter list",
            "[Int!]!",
            "ints: $v",
            json!({ "v": [1] }),
            json!({ "ints": [1] }),
        ),
        case(
            "argument default permits a nullable variable",
            "query($v: Int) { strictDefaulted(n: $v) }",
            json!({}),
            None,
            json!({ "data": { "strictDefaulted": { "n": 7 } } }),
        ),
        case(
            "directive inside introspection",
            "query($v: Boolean) { __schema { queryType @include(if: $v) { name } } }",
            json!({ "v": true }),
            None,
            request_error(),
        ),
        case(
            "introspection argument",
            "query($v: String) { __type(name: $v) { name } }",
            json!({ "v": "Query" }),
            None,
            request_error(),
        ),
        case(
            "shared fragment uses both declarations",
            shared,
            json!({ "v": 1 }),
            Some("A"),
            request_error(),
        ),
        case(
            "a skipped fragment still checks its directive",
            "query A { one } query B($v: Boolean) { ...F @skip(if: $v) } fragment F on Query { two }",
            json!({}),
            Some("A"),
            request_error(),
        ),
    ])
    .await;
}
