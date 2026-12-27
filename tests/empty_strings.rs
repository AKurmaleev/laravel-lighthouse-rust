//! Empty strings become `null` only where PHP Lighthouse converts them: the setting and the field directive reach
//! nullable `String` values, the directive on an argument reaches the argument itself.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, Condition, QuerySpec};
use laravel_lighthouse::{Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Result, Row};
use serde_json::{Value as Json, json};

/// Answers a read with its conditions and orders in an error message.
struct Probe;

impl DataSource for Probe {
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        Box::pin(async move {
            Err(Error::client(format!(
                "{} conditions, {} orders",
                count(&query.conditions),
                query.orders.len()
            )))
        })
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        Box::pin(async { Err(Error::internal("Unexpected aggregate.")) })
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        Box::pin(async { Err(Error::internal("Unexpected write.")) })
    }
}

/// The comparisons in a condition tree.
fn count(conditions: &[Condition]) -> usize {
    conditions
        .iter()
        .map(|condition| match condition {
            Condition::All(inner) | Condition::Any(inner) => count(inner),
            _ => 1,
        })
        .sum()
}

const ARGUMENTS: &str = "
    text: String, required: String!, id: ID, any: Mixed
    list: [String], strict: [String!], matrix: [[String]]
    input: Input, inputs: [Input]
";

async fn execute(directive: &str, setting: bool, trim: bool, query: &str) -> Json {
    let mut lighthouse = Lighthouse::new()
        .schema_sdl(format!(
            r#"
            scalar Mixed
            input Input {{
                text: String
                strict: String!
                forced: String! @convertEmptyStringsToNull
                input: Input
                inputs: [Input]
            }}
            type Query {{
                echo({ARGUMENTS}): Mixed @field(resolver: "Echo") {directive}
                forced(
                    required: String! @convertEmptyStringsToNull
                    id: ID! @convertEmptyStringsToNull
                    strict: [String!] @convertEmptyStringsToNull
                    input: Input @convertEmptyStringsToNull
                    inputs: [Input] @convertEmptyStringsToNull
                ): Mixed @field(resolver: "Echo")
                posts(where: _ @whereConditions, by: _ @orderBy): [Post!]! @all
            }}
            type Post {{ id: ID! }}
            "#
        ))
        .resolver("Echo", |info| async move { Ok(Json::Object(info.args)) });
    lighthouse.settings_mut().convert_empty_strings_to_null = setting;
    lighthouse.settings_mut().trim_strings = trim;
    let graphql = GraphQL::build(lighthouse).unwrap();
    graphql.execute_json(query, Context::new(Arc::new(Probe))).await
}

const QUERY: &str = r#"{ r: echo(
    text: "", required: "", id: "", any: "", list: ["", "a"], strict: ["", "a"], matrix: [[""]]
    input: {text: "", strict: "", forced: "", input: {text: "", strict: "", forced: ""}, inputs: [{text: "", strict: "", forced: ""}]}
    inputs: [{text: "", strict: "", forced: "", input: {text: "", strict: "", forced: ""}}]
) }"#;

#[tokio::test]
async fn the_setting_and_the_field_directive_convert_nullable_strings_only() {
    let expected = json!({"data": {"r": {
        "text": null, "required": "", "id": "", "any": "",
        "list": [null, "a"], "strict": ["", "a"], "matrix": [[null]],
        "input": {
            "text": null, "strict": "", "forced": null,
            "input": {"text": null, "strict": "", "forced": null},
            "inputs": [{"text": "", "strict": "", "forced": null}],
        },
        "inputs": [{"text": "", "strict": "", "forced": null, "input": {"text": "", "strict": "", "forced": null}}],
    }}});
    assert_eq!(execute("", true, true, QUERY).await, expected);
    assert_eq!(
        execute("@convertEmptyStringsToNull", false, true, QUERY).await,
        expected
    );
}

#[tokio::test]
async fn without_the_setting_only_the_argument_directive_converts() {
    let query = r#"{ r: echo(text: "", required: "", input: {text: "", strict: "", forced: ""}) }"#;
    assert_eq!(
        execute("", false, true, query).await,
        json!({"data": {"r": {"text": "", "required": "", "input": {"text": "", "strict": "", "forced": null}}}})
    );
}

#[tokio::test]
async fn the_argument_directive_converts_any_type() {
    let query = r#"{ r: forced(
        required: "", id: "", strict: ["", "a"]
        input: {text: "", strict: "", forced: "x", inputs: [{text: "", strict: "", forced: "x"}]}
        inputs: [{text: "", strict: "", forced: "x"}]
    ) }"#;
    let expected = json!({"data": {"r": {
        "required": null, "id": null, "strict": [null, "a"],
        "input": {"text": null, "strict": "", "forced": "x", "inputs": [{"text": "", "strict": "", "forced": "x"}]},
        "inputs": [{"text": null, "strict": "", "forced": "x"}],
    }}});
    assert_eq!(execute("", false, true, query).await, expected);
}

#[tokio::test]
async fn a_blank_string_is_empty_only_after_trimming() {
    let query = r#"{ r: echo(text: "  ", required: "  ") }"#;
    assert_eq!(
        execute("", true, true, query).await,
        json!({"data": {"r": {"text": null, "required": ""}}})
    );
    assert_eq!(
        execute("", true, false, query).await,
        json!({"data": {"r": {"text": "  ", "required": "  "}}})
    );
}

#[tokio::test]
async fn an_empty_column_still_adds_no_condition_or_order() {
    for query in [
        r#"{ posts(where: {column: "", value: 1}, by: [{column: "", order: ASC}]) { id } }"#,
        r#"{ posts(where: {AND: [{column: "", value: 1}]}, by: [{column: " ", order: ASC}]) { id } }"#,
    ] {
        let response = execute("", true, true, query).await;
        assert_eq!(
            response["errors"][0]["message"], "0 conditions, 0 orders",
            "{query}: {response}"
        );
    }
}
