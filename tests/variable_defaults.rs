//! `@skip` and `@include` follow the Boolean variable defaults that the operation declares.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, GraphQL, Lighthouse, Location, Mutation, MutationOutput, Request, Result, Row, Variables,
};
use serde_json::{Value, json};

#[cfg(all(feature = "laravel", feature = "search"))]
mod common;

struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("these resolvers must not access a database")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Value, Value)>>> {
        panic!("these resolvers must not access a database")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("these resolvers must not access a database")
    }
}

const SDL: &str = r#"
input In { n: Int m: Int! flag: Boolean }
type Query {
    run: Int @field(resolver: "Count")
    echo(s: String!): String @field(resolver: "Echo")
    fallback(s: String! = "d"): String @field(resolver: "Echo")
    input(i: In!): String @field(resolver: "Echo")
    list(l: [Int!]): String @field(resolver: "Echo")
}
type Mutation { run: Int @field(resolver: "Count") }
"#;

/// The response and how often the `Count` or `Echo` resolver ran.
async fn execute(request: Request) -> (Value, usize) {
    let calls = Arc::new(AtomicUsize::new(0));
    let (count, echo) = (Arc::clone(&calls), Arc::clone(&calls));
    let lighthouse = Lighthouse::new()
        .schema_sdl(SDL)
        .resolver("Count", move |_| {
            count.fetch_add(1, Ordering::SeqCst);
            async { Ok(json!(1)) }
        })
        .resolver("Echo", move |info| {
            echo.fetch_add(1, Ordering::SeqCst);
            async move { Ok(json!(serde_json::to_string(&info.args).unwrap())) }
        });
    let graphql = GraphQL::build(lighthouse).unwrap();
    let response = graphql.execute_json(request, Context::new(Arc::new(NoData))).await;
    (response, calls.load(Ordering::SeqCst))
}

async fn assert_calls(query: &str, variables: Value, expected: usize) {
    let request = Request::new(query).variables(Variables::from_json(variables.clone()));
    let (response, calls) = execute(request).await;
    assert!(response.get("errors").is_none(), "{query} {variables}: {response}");
    assert_eq!(calls, expected, "{query} {variables}");
}

/// Every place a condition can sit, for both operation types, without variables in the request.
async fn assert_conditions(directive: &str, default: bool, expected: usize) {
    for (kind, root) in [("query", "Query"), ("mutation", "Mutation")] {
        for ty in ["Boolean!", "Boolean"] {
            let head = format!("{kind} Q($v: {ty} = {default})");
            let condition = format!("@{directive}(if: $v)");
            for query in [
                format!("{head} {{ run {condition} }}"),
                format!("{head} {{ ...F {condition} }} fragment F on {root} {{ run }}"),
                format!("{head} {{ ... on {root} {condition} {{ run }} }}"),
                format!("{head} {{ ...F }} fragment F on {root} {{ run {condition} }}"),
                format!("{head} {{ ... on {root} {{ run {condition} }} }}"),
            ] {
                assert_calls(&query, json!({}), expected).await;
            }
        }
    }
}

#[tokio::test]
async fn skip_follows_a_true_default() {
    assert_conditions("skip", true, 0).await;
}

#[tokio::test]
async fn skip_follows_a_false_default() {
    assert_conditions("skip", false, 1).await;
}

#[tokio::test]
async fn include_follows_a_true_default() {
    assert_conditions("include", true, 1).await;
}

#[tokio::test]
async fn include_follows_a_false_default() {
    assert_conditions("include", false, 0).await;
}

#[tokio::test]
async fn a_sent_value_overrides_the_default() {
    for (directive, default, sent, expected) in [
        ("skip", true, false, 1),
        ("skip", false, true, 0),
        ("include", true, false, 0),
        ("include", false, true, 1),
    ] {
        let query = format!("mutation($v: Boolean! = {default}) {{ run @{directive}(if: $v) }}");
        assert_calls(&query, json!({ "v": sent }), expected).await;
    }
}

#[tokio::test]
async fn an_explicit_null_is_not_replaced_by_the_default() {
    for directive in ["skip", "include"] {
        let query = format!("mutation($v: Boolean = true) {{ run @{directive}(if: $v) }}");
        let request = Request::new(query.as_str()).variables(Variables::from_json(json!({ "v": null })));
        let (response, calls) = execute(request).await;
        assert_eq!(
            response["errors"][0]["message"], r#"Invalid value for argument "if", expected type "Boolean""#,
            "{query}: {response}"
        );
        assert_eq!(calls, 0, "{query}");
    }
}

#[tokio::test]
async fn the_named_operation_supplies_the_default() {
    let query = "mutation Yes($v: Boolean! = true) { run @include(if: $v) }
        mutation No($v: Boolean! = false) { run @include(if: $v) }";
    for (name, expected) in [("Yes", 1), ("No", 0)] {
        let mut request = Request::new(query);
        request.operation_name = Some(name.to_owned());
        let (response, calls) = execute(request).await;
        assert!(response.get("errors").is_none(), "{response}");
        assert_eq!(calls, expected, "{name}");
    }
}

#[tokio::test]
async fn a_null_variable_default_does_not_satisfy_a_required_position() {
    for (query, ty) in [
        ("query($v: String = null) { echo(s: $v) }", "String"),
        ("query($v: Int = null) { input(i: {m: $v}) }", "Int"),
        ("query($v: Int = null) { list(l: [1, $v]) }", "Int"),
    ] {
        let (response, calls) = execute(Request::new(query)).await;
        assert_eq!(
            response["errors"][0]["message"],
            format!(r#"Variable "$v" of type "{ty}" used in position expecting type "{ty}!"."#),
            "{query}"
        );
        assert_eq!(calls, 0, "{query}");
    }
}

/// A default on the argument or a non-null default on the variable makes the position valid.
#[tokio::test]
async fn other_defaults_leave_argument_validation_unchanged() {
    for (query, field, received) in [
        (
            "query($v: String = null) { fallback(s: $v) }",
            "fallback",
            r#"{"s":null}"#,
        ),
        (
            r#"query($v: Int = 1) { input(i: {n: $v, m: "text"}) }"#,
            "input",
            r#"{"i":{"n":1,"m":"text"}}"#,
        ),
        ("query($v: Int = 1) { input(i: {n: $v}) }", "input", r#"{"i":{"n":1}}"#),
    ] {
        let (response, calls) = execute(Request::new(query)).await;
        assert_eq!(response, json!({ "data": { field: received } }), "{query}");
        assert_eq!(calls, 1, "{query}");
    }
}

#[tokio::test]
async fn an_input_field_default_only_relaxes_that_fields_outer_type() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl("input Window { sizes: [Int!]! = [1] } type Query { search(window: Window): Int }"),
    )
    .unwrap();
    graphql
        .validate_request("query($v: [Int!]) { search(window: {sizes: $v}) }")
        .await
        .unwrap();
    let errors = graphql
        .validate_request("query($v: [Int]) { search(window: {sizes: $v}) }")
        .await
        .unwrap_err();
    assert_eq!(
        errors[0].message,
        r#"Variable "$v" of type "[Int]" used in position expecting type "[Int!]!"."#
    );
}

#[tokio::test]
async fn variables_inside_a_scalar_list_literal_keep_the_scalar_type() {
    let graphql =
        GraphQL::build(Lighthouse::new().schema_sdl("scalar JSON type Query { echo(payload: JSON!): Int }")).unwrap();
    graphql
        .validate_request("query($v: JSON) { echo(payload: [[$v]]) }")
        .await
        .unwrap();
    let errors = graphql
        .validate_request("query($v: Int) { echo(payload: [[$v]]) }")
        .await
        .unwrap_err();
    assert_eq!(
        errors[0].message,
        r#"Variable "$v" of type "Int" used in position expecting type "JSON"."#
    );
}

#[tokio::test]
async fn variable_position_errors_stop_at_a_fixed_number() {
    let graphql =
        GraphQL::build(Lighthouse::new().schema_sdl("type Query { echo(s: String!, l: [Int!]): Int }")).unwrap();
    let uses = |count: usize| {
        (0..count)
            .map(|index| format!(" e{index}: echo(s: $v)"))
            .collect::<String>()
    };
    let nested = vec!["$v"; 150].join(", ");
    let operations = |count: usize| {
        (0..count)
            .map(|index| format!("query Q{index}($v: Int) {{ ...F }}\n"))
            .collect::<String>()
    };
    for (query, expected) in [
        (format!("query Q0($v: Int) {{{} }}", uses(99)), 99),
        (format!("query Q0($v: Int) {{{} }}", uses(150)), 100),
        (format!("query Q0($v: Int) {{ echo(s: \"\", l: [{nested}]) }}"), 100),
        (format!("{}fragment F on Query {{{} }}", operations(20), uses(10)), 100),
    ] {
        let errors = graphql
            .validate_request(Request::new(query.clone()).operation_name("Q0"))
            .await
            .unwrap_err();
        assert_eq!(errors.len(), expected, "{query}");
        assert!(
            errors.iter().all(|error| error.message.contains("used in position")),
            "{errors:?}"
        );
        // The first operations fill the limit, in source order.
        assert!(errors.iter().all(|error| error.locations[0].line <= 10), "{errors:?}");
    }
}

#[tokio::test]
async fn missing_and_null_required_variables_share_one_error_limit() {
    let graphql = GraphQL::build(Lighthouse::new().schema_sdl("type Query { run(values: [Int!]): Int }")).unwrap();
    let names = (0..102).map(|i| format!("$v{i}")).collect::<Vec<_>>();
    let declarations = names.iter().map(|name| format!("{name}: Int!")).collect::<Vec<_>>();
    let query = format!(
        "query({}) {{ run(values: [{}]) }}",
        declarations.join(", "),
        names.join(", ")
    );

    // The supplied value does not count. The hundredth error is an explicit null.
    let request = Request::new(query).variables(Variables::from_json(json!({ "v0": 1, "v100": null })));
    let errors = graphql.validate_request(request).await.unwrap_err();
    assert_eq!(errors.len(), 100);
    assert_eq!(
        errors[0].message,
        r#"Variable "$v1" of required type "Int!" was not provided."#
    );
    assert_eq!(
        errors[99].message,
        r#"Variable "$v100" of non-null type "Int!" must not be null."#
    );
}

#[tokio::test]
async fn nested_variable_errors_point_at_each_invalid_use_in_the_original_query() {
    let graphql = GraphQL::build(Lighthouse::new().schema_sdl(
        "scalar JSON
         input Inner { ok: Int n: Int! }
         input Outer { text: [String] raw: JSON inner: Inner values: [[Int!]!] }
         type Query { inspect(input: Outer): Int }",
    ))
    .unwrap();
    let query = r#"query($v: Int) {
  inspect(input: {
    text: ["escaped \" $v", """block \""" $v
    $v"""] # $v
    raw: {a: $v}
    inner: {ok: $v, n: $v}
    values: [[$v, $v]]
  })
}"#;
    let errors = graphql.validate_request(query).await.unwrap_err();

    assert_eq!(errors.len(), 3, "{errors:?}");
    let declaration = Location { line: 1, column: 7 };
    for (error, (line, column)) in errors.iter().zip([(6, 24), (7, 15), (7, 19)]) {
        assert_eq!(
            error.message,
            r#"Variable "$v" of type "Int" used in position expecting type "Int!"."#
        );
        assert_eq!(error.locations, [declaration, Location { line, column }]);
    }
}

/// A Boolean default is now part of the request, so the engine checks the whole argument that uses it.
#[tokio::test]
async fn a_boolean_default_validates_the_argument_that_uses_it() {
    for query in [
        r#"query($v: Boolean = true) { input(i: {flag: $v, m: "text"}) }"#,
        "query($v: Boolean = true) { input(i: {flag: $v}) }",
    ] {
        let (response, calls) = execute(Request::new(query)).await;
        assert!(
            response["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("Invalid value for argument")),
            "{query}: {response}"
        );
        assert_eq!(calls, 0, "{query}");
    }
}

#[cfg(all(feature = "laravel", feature = "search"))]
mod model_mutations {
    use super::common;
    use laravel::db::{self, col};
    use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};

    #[laravel::test]
    async fn delete_treats_a_defaulted_variable_as_sent() {
        let provider = LighthouseServiceProvider::new(Lighthouse::new().schema_sdl(
            r#"
            type Post { id: ID! }
            type Query { posts: [Post!]! @all }
            type Mutation { archive(published: Boolean @eq): [Post!]! @delete }
            "#,
        ))
        .model::<common::Post>();
        let app = common::app_from(common::configure_with(provider)).await;

        let response = app
            .graphql("mutation($v: Boolean = true) { archive(published: $v) { id } }")
            .await;

        let body = response.json();
        assert_eq!(body["data"]["archive"].as_array().map(Vec::len), Some(2), "{body}");
        let remaining = app
            .scope(async || db::table("posts").filter(col("deleted_at").is_null()).count().await)
            .await
            .unwrap();
        assert_eq!(remaining, 2);
    }
}
