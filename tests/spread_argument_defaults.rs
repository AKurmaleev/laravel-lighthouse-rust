//! Precedence between direct arguments and `@spread` fields with the same name: a sent direct value, then the
//! direct argument's default, then a sent spread value, then the spread argument's default, then an input field
//! default.

use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, Condition, QuerySpec, Trashed};
use laravel_lighthouse::rules::FieldRules;
use laravel_lighthouse::schema::Value;
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, ScalarCodec,
    Variables,
};
use serde_json::{Value as Json, json};

/// Records the queries and writes. Writes stop with an error once recorded.
#[derive(Default)]
struct Probe {
    args: Mutex<Vec<Row>>,
    selects: Mutex<Vec<QuerySpec>>,
    writes: Mutex<Vec<Mutation>>,
}

impl DataSource for Probe {
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        self.selects.lock().unwrap().push(query);
        Box::pin(async { Ok(Vec::new()) })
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

    fn mutate(&self, mutations: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        self.writes.lock().unwrap().extend(mutations);
        Box::pin(async { Err(Error::client("stop")) })
    }

    fn validate(&self, _: Vec<FieldRules>, _: Row) -> BoxFuture<'_, Result<()>> {
        Box::pin(async { Ok(()) })
    }
}

async fn execute(schema: &str, codec: bool, request: Request) -> (Json, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let seen = probe.clone();
    let mut builder = Lighthouse::new()
        .schema_sdl(schema.to_owned())
        .resolver("Echo", move |info| {
            seen.args.lock().unwrap().push(info.args.clone());
            async { Ok(Json::Null) }
        });
    if codec {
        // Rejects 3, the value of the spread argument's default.
        builder = builder.scalar_codec(
            "Token",
            ScalarCodec::new(
                |wire| match wire {
                    Value::Number(number) if number.as_i64() != Some(3) => Ok(json!(number.as_i64())),
                    _ => Err(Error::client("codec rejected")),
                },
                |value| Ok(Value::from_json(value.clone())),
            ),
        );
    }
    let graph = GraphQL::build(builder).unwrap();
    let response = graph.execute_json(request, Context::new(probe.clone())).await;
    (response, probe)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    CustomQuery,
    CustomMutation,
    Create,
    Update,
    All,
}

const KINDS: [Kind; 5] = [
    Kind::CustomQuery,
    Kind::CustomMutation,
    Kind::Create,
    Kind::Update,
    Kind::All,
];

fn schema(kind: Kind, scalar: &str, direct_default: bool, spread_first: bool) -> String {
    let (direct_filter, spread_filter) = if kind == Kind::All {
        (r#"@eq(key: "direct")"#, r#"@eq(key: "spread")"#)
    } else {
        ("", "")
    };
    let default = if direct_default { "= 4" } else { "" };
    let direct = format!("token: {scalar} {default} {direct_filter}");
    let spread = "input: Options = {token: 3} @spread";
    let args = if spread_first {
        format!("{spread}, {direct}")
    } else {
        format!("{direct}, {spread}")
    };
    let field = match kind {
        Kind::CustomQuery => format!(r#"type Query {{ f({args}): Mixed @field(resolver: "Echo") }}"#),
        Kind::CustomMutation => {
            format!(r#"type Query {{ d: Int }} type Mutation {{ f({args}): Mixed @field(resolver: "Echo") }}"#)
        }
        Kind::Create => format!("type Query {{ d: Int }} type Mutation {{ f({args}): Post @create }}"),
        Kind::Update => format!("type Query {{ d: Int }} type Mutation {{ f(id: ID!, {args}): Post @update }}"),
        Kind::All => format!("type Query {{ f({args}): [Post!]! @all }}"),
    };
    format!(
        "scalar Mixed scalar Token input Options {{ token: {scalar} {spread_filter} }} type Post {{ id: ID }} {field}"
    )
}

/// The `token` values that reach the resolver, the write or the query, as `(origin, value)`. The origin only
/// differs for queries, where the direct and the spread argument filter their own columns.
async fn observe(kind: Kind, schema: &str, codec: bool, call: &(&str, &str, Json)) -> Result<Vec<(String, Json)>> {
    let (declarations, arguments, variables) = call;
    let scalar = if codec { "Token" } else { "Int" };
    let declarations = declarations.replace("TY", scalar);
    let operation = match kind {
        Kind::CustomQuery | Kind::All => "query",
        _ => "mutation",
    };
    let arguments = match kind {
        Kind::Update if arguments.is_empty() => "(id: 1)".to_owned(),
        Kind::Update => format!("(id: 1, {arguments})"),
        _ if arguments.is_empty() => String::new(),
        _ => format!("({arguments})"),
    };
    let selection = if matches!(kind, Kind::CustomQuery | Kind::CustomMutation) {
        ""
    } else {
        "{ id }"
    };
    let request = Request::new(format!("{operation} {declarations} {{ f{arguments} {selection} }}"))
        .variables(Variables::from_json(variables.clone()));
    let (response, probe) = execute(schema, codec, request).await;

    if let Some(message) = response["errors"][0]["message"].as_str()
        && message != "stop"
    {
        return Err(Error::client(message));
    }

    let token = |row: &Row| {
        row.get("token")
            .map(|value| ("token".to_owned(), value.clone()))
            .into_iter()
            .collect::<Vec<_>>()
    };
    Ok(match kind {
        Kind::CustomQuery | Kind::CustomMutation => token(&probe.args.lock().unwrap()[0]),
        Kind::Create | Kind::Update => match &probe.writes.lock().unwrap()[0] {
            Mutation::Create { values, .. } | Mutation::Update { values, .. } => token(values),
            other => panic!("unexpected write: {other:?}"),
        },
        Kind::All => {
            let mut filters: Vec<_> = probe.selects.lock().unwrap()[0]
                .conditions
                .iter()
                .map(|condition| match condition {
                    Condition::Compare { column, value, .. } => (column.clone(), value.clone()),
                    other => panic!("unexpected condition: {other:?}"),
                })
                .collect();
            filters.sort_by(|a, b| a.0.cmp(&b.0));
            filters
        }
    })
}

#[derive(Clone, Copy, Debug)]
enum Expect {
    Nothing,
    Direct(Option<i64>),
    Spread(i64),
}

impl Expect {
    fn values(self, kind: Kind) -> Vec<(String, Json)> {
        let (column, value) = match self {
            Self::Nothing => return Vec::new(),
            Self::Direct(value) => ("direct", json!(value)),
            Self::Spread(value) => ("spread", json!(value)),
        };
        let column = if kind == Kind::All { column } else { "token" };
        vec![(column.to_owned(), value)]
    }
}

async fn check(direct_default: bool, cases: &[(&str, &str, Json, Expect)], kinds: &[Kind]) {
    let mut failures = Vec::new();
    for &kind in kinds {
        for codec in [false, true] {
            let scalar = if codec { "Token" } else { "Int" };
            for spread_first in [false, true] {
                let schema = schema(kind, scalar, direct_default, spread_first);
                for (declarations, arguments, variables, expect) in cases {
                    let call = (*declarations, *arguments, variables.clone());
                    let got = observe(kind, &schema, codec, &call).await;
                    // The default is parsed only when it is the value that applies.
                    let rejected = codec && matches!(expect, Expect::Spread(3));
                    let matches = match &got {
                        Ok(values) => !rejected && *values == expect.values(kind),
                        Err(error) => rejected && error.to_string() == "codec rejected",
                    };
                    if !matches {
                        failures.push(format!(
                            "{kind:?} codec={codec} spread_first={spread_first} ({arguments}) {variables}: \
                             expected {expect:?}, got {got:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}\n{}", failures.len(), failures.join("\n"));
}

#[tokio::test]
async fn sent_values_beat_the_spread_argument_default() {
    let cases = [
        ("", "", json!({}), Expect::Spread(3)),
        ("", "token: 7", json!({}), Expect::Direct(Some(7))),
        ("($t: TY)", "token: $t", json!({"t": 7}), Expect::Direct(Some(7))),
        ("", "token: null", json!({}), Expect::Direct(None)),
        ("($t: TY)", "token: $t", json!({"t": null}), Expect::Direct(None)),
        ("($t: TY)", "token: $t", json!({}), Expect::Spread(3)),
        ("($t: TY = 8)", "token: $t", json!({}), Expect::Direct(Some(8))),
        ("", "input: {token: 5}", json!({}), Expect::Spread(5)),
        (
            "($i: Options)",
            "input: $i",
            json!({"i": {"token": 5}}),
            Expect::Spread(5),
        ),
        ("", "input: null", json!({}), Expect::Nothing),
        ("", "token: 7, input: {}", json!({}), Expect::Direct(Some(7))),
        (
            "($i: Options)",
            "token: 7, input: $i",
            json!({}),
            Expect::Direct(Some(7)),
        ),
    ];
    check(false, &cases, &KINDS).await;
}

#[tokio::test]
async fn a_direct_default_beats_sent_and_default_spread_values() {
    let cases = [
        ("", "", json!({}), Expect::Direct(Some(4))),
        ("", "token: 7", json!({}), Expect::Direct(Some(7))),
        ("", "token: null", json!({}), Expect::Direct(None)),
        ("", "input: {token: 5}", json!({}), Expect::Direct(Some(4))),
        (
            "($i: Options)",
            "input: $i",
            json!({"i": {"token": 5}}),
            Expect::Direct(Some(4)),
        ),
        ("", "input: {token: null}", json!({}), Expect::Direct(Some(4))),
        ("", "input: {}", json!({}), Expect::Direct(Some(4))),
    ];
    check(true, &cases, &KINDS).await;
    // An omitted variable takes the direct default when a spread value competes for the name.
    let omitted = [
        ("($t: TY)", "token: $t", json!({}), Expect::Direct(Some(4))),
        (
            "($t: TY)",
            "token: $t, input: {token: 5}",
            json!({}),
            Expect::Direct(Some(4)),
        ),
    ];
    check(true, &omitted, &KINDS).await;
}

#[tokio::test]
async fn a_sent_direct_value_beats_a_sent_spread_value() {
    // A query keeps both filters, as the client asked for both.
    let cases = [("", "token: 7, input: {token: 5}", json!({}), Expect::Direct(Some(7)))];
    let merged = [Kind::CustomQuery, Kind::CustomMutation, Kind::Create, Kind::Update];
    for direct_default in [false, true] {
        check(direct_default, &cases, &merged).await;
        for spread_first in [false, true] {
            let schema = schema(Kind::All, "Int", direct_default, spread_first);
            let call = ("", "token: 7, input: {token: 5}", json!({}));
            assert_eq!(
                observe(Kind::All, &schema, false, &call).await.unwrap(),
                [("direct".to_owned(), json!(7)), ("spread".to_owned(), json!(5))],
                "spread_first={spread_first}"
            );
        }
    }
}

// PHP Lighthouse 6.79.0 stores "direct" here in both declaration orders.
#[tokio::test]
async fn a_direct_string_default_beats_a_sent_spread_title() {
    let direct = r#"title: String = "direct" @eq"#;
    let spread = "input: Options @spread";
    let call = r#"f(input: {title: "inner"})"#;
    for args in [format!("{direct}, {spread}"), format!("{spread}, {direct}")] {
        let types = "scalar Mixed input Options { title: String @eq } type Post { id: ID }";
        for (operation, schema) in [
            (
                "query",
                format!(r#"{types} type Query {{ f({args}): Mixed @field(resolver: "Echo") }}"#),
            ),
            ("query", format!("{types} type Query {{ f({args}): [Post!]! @all }}")),
            (
                "mutation",
                format!("{types} type Query {{ d: Int }} type Mutation {{ f({args}): Post @create }}"),
            ),
        ] {
            let selection = if schema.contains("@field") { "" } else { "{ id }" };
            let request = Request::new(format!("{operation} {{ {call} {selection} }}"));
            let (_, probe) = execute(&schema, false, request).await;
            if schema.contains("@field") {
                assert_eq!(
                    Json::Object(probe.args.lock().unwrap()[0].clone()),
                    json!({"title": "direct"}),
                    "{args}"
                );
            } else if schema.contains("@all") {
                let selects = probe.selects.lock().unwrap();
                assert_eq!(filters(&selects[0]), [("title".to_owned(), json!("direct"))], "{args}");
            } else {
                match &probe.writes.lock().unwrap()[0] {
                    Mutation::Create { values, .. } => assert_eq!(values["title"], "direct", "{args}"),
                    other => panic!("unexpected write: {other:?}"),
                }
            }
        }
    }
}

#[tokio::test]
async fn a_replaced_sent_value_is_still_parsed() {
    for spread_first in [false, true] {
        let schema = schema(Kind::CustomQuery, "Token", true, spread_first);
        let call = ("", "input: {token: 3}", json!({}));
        let error = observe(Kind::CustomQuery, &schema, true, &call).await.unwrap_err();
        assert_eq!(error.to_string(), "codec rejected");
    }
}

#[tokio::test]
async fn null_and_dropped_direct_defaults() {
    let types = "input O { token: Int }";
    for (direct, expected) in [
        // A null default is a default too.
        ("token: Int = null", json!({"token": null})),
        // A dropped argument never reaches the resolver, so it replaces nothing.
        ("token: Int = 4 @drop", json!({"token": 5})),
    ] {
        for field in [format!("{direct}, a: O @spread"), format!("a: O @spread, {direct}")] {
            let got = arguments(types, &field, "{ f(a: {token: 5}) }").await;
            assert_eq!(got, expected, "{field}");
        }
    }
}

/// The resolver arguments of a custom query, for schemas with several spread arguments.
async fn arguments(types: &str, field: &str, query: &str) -> Json {
    let schema = format!(r#"scalar Mixed {types} type Query {{ f({field}): Mixed @field(resolver: "Echo") }}"#);
    let (response, probe) = execute(&schema, false, Request::new(query)).await;
    assert!(response.get("errors").is_none(), "{response}");
    let args = probe.args.lock().unwrap();
    Json::Object(args[0].clone())
}

#[tokio::test]
async fn defaults_of_several_spread_arguments_are_ranked() {
    let types = "input A { token: Int } input B { token: Int = 5 }";
    for field in [
        "a: A = {token: 3} @spread, b: B @spread",
        "b: B @spread, a: A = {token: 3} @spread",
    ] {
        // An argument default beats a field default.
        assert_eq!(arguments(types, field, "{ f(b: {}) }").await, json!({"token": 3}));
        // A sent value beats an argument default.
        assert_eq!(
            arguments(types, field, "{ f(b: {token: 9}) }").await,
            json!({"token": 9})
        );
    }
    // Between two argument defaults the first declared wins.
    let first = "a: A = {token: 3} @spread, b: A = {token: 4} @spread";
    assert_eq!(arguments(types, first, "{ f }").await, json!({"token": 3}));
}

#[tokio::test]
async fn nested_and_renamed_fields_of_the_argument_default_are_ranked() {
    let types = r#"
        input Inner { token: Int }
        input Outer { inner: Inner @spread }
        input Renamed { value: Int @rename(attribute: "token") }
    "#;
    for field in [
        "token: Int, a: Outer = {inner: {token: 3}} @spread",
        "a: Outer = {inner: {token: 3}} @spread, token: Int",
        "token: Int, a: Renamed = {value: 3} @spread",
        "a: Renamed = {value: 3} @spread, token: Int",
    ] {
        assert_eq!(arguments(types, field, "{ f }").await, json!({"token": 3}), "{field}");
        assert_eq!(
            arguments(types, field, "{ f(token: 7) }").await,
            json!({"token": 7}),
            "{field}"
        );
    }
}

#[tokio::test]
async fn a_validated_field_still_returns_the_sent_value() {
    let schema = r#"scalar Mixed input O { token: Int }
        type Query {
            f(token: Int @rules(apply: ["nullable"]), input: O = {token: 3} @spread): Mixed @field(resolver: "Echo")
        }"#;
    let (response, probe) = execute(schema, false, Request::new("{ f(token: 7) }")).await;
    assert!(response.get("errors").is_none(), "{response}");
    assert_eq!(Json::Object(probe.args.lock().unwrap()[0].clone()), json!({"token": 7}));
}

/// The one `@delete`, `@restore` or `@forceDelete` query of a mutation.
async fn removal(field: &str, call: &str) -> Vec<QuerySpec> {
    let schema = format!(
        r#"
        enum Trashed {{ ONLY WITH WITHOUT }}
        input Options {{ label: String @eq trashed: Trashed @trashed }}
        type Post {{ id: ID }}
        type Query {{ d: Int }}
        type Mutation {{ {field} }}
        "#
    );
    let (_, probe) = execute(&schema, false, Request::new(format!("mutation {{ {call} {{ id }} }}"))).await;
    let writes = probe.writes.lock().unwrap();
    writes
        .iter()
        .map(|write| match write {
            Mutation::Delete { query, .. } | Mutation::Restore { query } => query.clone(),
            other => panic!("unexpected write: {other:?}"),
        })
        .collect()
}

fn filters(query: &QuerySpec) -> Vec<(String, Json)> {
    let mut filters: Vec<_> = query
        .conditions
        .iter()
        .filter_map(|condition| match condition {
            Condition::Compare { column, value, .. } => Some((column.clone(), value.clone())),
            _ => None,
        })
        .collect();
    filters.sort_by_key(|filter| filter.to_owned().0 + &filter.1.to_string());
    filters
}

fn label(value: &str) -> (String, Json) {
    ("label".to_owned(), json!(value))
}

// Removals keep their own rule: defaults only narrow, so a same-named argument does not drop the default's filter.
#[tokio::test]
async fn removals_keep_the_spread_argument_default_next_to_a_direct_argument() {
    for directive in ["delete", "restore", "forceDelete"] {
        for key in [r#"@in(key: "id")"#, "@whereKey"] {
            let field = format!(
                r#"f(ids: [ID!] {key}, label: String @eq, options: Options = {{label: "blue"}} @spread): [Post!]! @{directive}"#
            );
            let queries = removal(&field, r#"f(ids: [1], label: "green")"#).await;
            assert_eq!(queries.len(), 1, "{directive} {key}");
            let found = filters(&queries[0]);
            assert!(
                found.contains(&label("blue")) && found.contains(&label("green")),
                "{directive} {key}: {found:?}"
            );
        }

        // Without @whereKey, the defaults alone select nothing.
        let field =
            format!(r#"f(label: String @eq, options: Options = {{label: "blue"}} @spread): [Post!]! @{directive}"#);
        for query in removal(&field, "f").await {
            assert!(
                query
                    .conditions
                    .iter()
                    .any(|condition| matches!(condition, Condition::In { values, .. } if values.is_empty())),
                "{directive}: {query:?}"
            );
        }
    }
}

#[tokio::test]
async fn force_delete_keeps_the_trashed_default_next_to_a_direct_argument() {
    for key in [r#"@in(key: "id")"#, "@whereKey"] {
        for direct in ["trashed: String", "trashed: Trashed @trashed"] {
            let field = format!(
                "f(ids: [ID!] {key}, {direct}, options: Options = {{trashed: ONLY}} @spread): [Post!]! @forceDelete"
            );
            let value = if direct.contains("String") { "\"x\"" } else { "WITH" };
            for call in ["f(ids: [1])".to_owned(), format!("f(ids: [1], trashed: {value})")] {
                let queries = removal(&field, &call).await;
                assert_eq!(queries.len(), 1, "{field} {call}");
                assert_eq!(queries[0].trashed, Trashed::Only, "{field} {call}");
            }
        }
    }
}
