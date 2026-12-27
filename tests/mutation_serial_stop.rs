//! Root mutation fields run in order and stop once a required one has failed, as the GraphQL specification and
//! Lighthouse do. No later field runs, so nothing it would write is written.

use std::sync::{Arc, Mutex, PoisonError};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Result, Row};
use serde_json::{Value, json};

struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("these fields must not access a database")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Value, Value)>>> {
        panic!("these fields must not access a database")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("these fields must not access a database")
    }
}

const SDL: &str = r#"
type Query {
    required(name: String!): String! @field(resolver: "Write")
}

type Mutation {
    required(name: String!): String! @field(resolver: "Write")
    nullable(name: String!): String @field(resolver: "Write")
    note(name: String!): Note! @field(resolver: "Note")
    maybeNote(name: String!): Note @field(resolver: "Note")
    notes(name: String!): [Note!]! @field(resolver: "Notes")
}

type Note {
    id: ID!
    required: String! @field(resolver: "Child")
    nullable: String @field(resolver: "Child")
}
"#;

/// The names of the root fields that ran. A name that starts with `fail` fails after it is recorded.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, info_args: &Row) -> String {
        let name = info_args["name"].as_str().unwrap_or_default().to_owned();
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(name.clone());
        name
    }

    fn entries(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

async fn run(query: &str) -> (Value, Vec<String>) {
    let log = Log::default();
    let (writes, notes, lists) = (log.clone(), log.clone(), log.clone());
    let lighthouse = Lighthouse::new()
        .schema_sdl(SDL)
        .resolver("Write", move |info| {
            let name = writes.push(&info.args);
            async move {
                if name.starts_with("fail") {
                    return Err(Error::internal("failed"));
                }
                Ok(json!(name))
            }
        })
        .resolver("Note", move |info| {
            let name = notes.push(&info.args);
            async move { Ok(json!({ "id": name })) }
        })
        .resolver("Notes", move |info| {
            let name = lists.push(&info.args);
            async move { Ok(json!([{ "id": name }])) }
        })
        .resolver("Child", |_| async { Err(Error::internal("failed")) });
    let response = GraphQL::build(lighthouse)
        .unwrap()
        .execute_json(query, Context::new(Arc::new(NoData)))
        .await;

    (response, log.entries())
}

fn paths(response: &Value) -> Vec<Value> {
    response["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|error| error["path"].clone())
        .collect()
}

/// `data` is null, only the fields named in `ran` ran and the one error is at `path`.
async fn assert_stops(query: &str, ran: &[&str], path: Value) {
    let (response, log) = run(query).await;

    assert_eq!(log, ran, "{response}");
    assert_eq!(response["data"], Value::Null, "{response}");
    assert_eq!(paths(&response), [path], "{response}");
}

#[tokio::test]
async fn a_failed_required_field_stops_the_mutation() {
    assert_stops(
        r#"mutation { required(name: "fail") nullable(name: "after") }"#,
        &["fail"],
        json!(["required"]),
    )
    .await;
}

#[tokio::test]
async fn aliases_after_a_failed_required_field_do_not_run() {
    assert_stops(
        r#"mutation { a: required(name: "kept") b: required(name: "fail") c: required(name: "after") }"#,
        &["kept", "fail"],
        json!(["b"]),
    )
    .await;
}

#[tokio::test]
async fn a_null_from_a_required_child_stops_the_mutation() {
    assert_stops(
        r#"mutation { a: note(name: "one") { required } b: required(name: "after") }"#,
        &["one"],
        json!(["a", "required"]),
    )
    .await;
    assert_stops(
        r#"mutation { a: notes(name: "one") { required } b: required(name: "after") }"#,
        &["one"],
        json!(["a", 0, "required"]),
    )
    .await;
}

#[tokio::test]
async fn fragments_on_the_mutation_type_stop_too() {
    assert_stops(
        r#"mutation { ...Writes c: required(name: "after") }
        fragment Writes on Mutation { a: required(name: "fail") b: required(name: "inside") }"#,
        &["fail"],
        json!(["a"]),
    )
    .await;
    assert_stops(
        r#"mutation { ... on Mutation { a: required(name: "fail") b: required(name: "inside") } c: required(name: "after") }"#,
        &["fail"],
        json!(["a"]),
    )
    .await;
}

#[tokio::test]
async fn a_failed_nullable_field_does_not_stop_the_mutation() {
    let (response, log) = run(r#"mutation { a: nullable(name: "fail") b: required(name: "after") }"#).await;

    assert_eq!(log, ["fail", "after"], "{response}");
    assert_eq!(response["data"], json!({ "a": null, "b": "after" }), "{response}");
    assert_eq!(paths(&response), [json!(["a"])], "{response}");
}

#[tokio::test]
async fn a_nullable_field_keeps_the_null_of_its_required_child() {
    let (response, log) =
        run(r#"mutation { a: maybeNote(name: "one") { required } b: required(name: "after") }"#).await;

    assert_eq!(log, ["one", "after"], "{response}");
    assert_eq!(response["data"], json!({ "a": null, "b": "after" }), "{response}");
}

#[tokio::test]
async fn a_repeated_field_completes_every_selection_and_runs_once() {
    // PHP merges both occurrences of `a` and runs them before `b`.
    let (response, log) = run(r#"mutation {
        a: note(name: "one") { required }
        b: required(name: "after")
        a: note(name: "one") { nullable }
    }"#)
    .await;

    assert_eq!(log, ["one"], "{response}");
    assert_eq!(response["data"], Value::Null, "{response}");
    assert_eq!(
        paths(&response),
        [json!(["a", "required"]), json!(["a", "nullable"])],
        "{response}"
    );
}

#[tokio::test]
async fn queries_resolve_every_field() {
    let (response, mut log) = run(r#"{ a: required(name: "fail") b: required(name: "after") }"#).await;

    log.sort();
    assert_eq!(log, ["after", "fail"], "{response}");
    assert_eq!(response["data"], Value::Null, "{response}");
}
