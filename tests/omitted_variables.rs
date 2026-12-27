//! A variable that the request omits leaves out the argument or input field that uses it, in writes and in the
//! arguments of resolvers. The schema default applies if there is one.

use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, Variables,
};
use serde_json::{Value as Json, json};

/// Records the writes and answers each with one row.
#[derive(Default)]
struct Probe {
    writes: Mutex<Vec<(String, Json)>>,
}

impl DataSource for Probe {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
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
        let row = json!({"id": 7}).as_object().cloned();
        let outputs = mutations.iter().map(|_| MutationOutput::One(row.clone())).collect();
        self.writes
            .lock()
            .unwrap()
            .extend(mutations.into_iter().map(|mutation| match mutation {
                Mutation::Create { table, values, .. }
                | Mutation::Update { table, values, .. }
                | Mutation::Upsert { table, values, .. } => (table, Json::Object(values)),
                other => panic!("unexpected write: {other:?}"),
            }));
        Box::pin(async { Ok(outputs) })
    }
}

const SDL: &str = r#"
scalar Mixed
enum Trashed { ONLY WITH WITHOUT }
type Query {
    echo(plain: Int, text: String = "fallback", input: Outer, list: [Int], mode: Trashed = WITH @trashed): Mixed
        @field(resolver: "Echo")
    merged(a: Low @spread, b: High @spread): Mixed @field(resolver: "Echo")
}
type User { id: ID! posts: [Post!]! @hasMany }
type Post { id: ID! user: User @belongsTo comments: [Comment!]! @hasMany }
type Comment { id: ID! }

input Inner { size: Int = 5 note: String }
input Outer { note: String inner: Inner items: [Inner!] }
input Low { token: Int = 1 }
input High { token: Int }

input CommentInput { body: String = "comment" note: String }
input CommentOps { create: [CommentInput!] = [{body: "never"}] }
input PostInput { id: ID title: String = "untitled" note: String comments: CommentOps = {create: [{body: "never"}]} }
input PostOps { create: [PostInput!] update: [PostInput!] connect: [ID!] = [9] }
input UserFields {
    name: String = "nobody"
    bio: String
    city: String @rename(attribute: "town")
    posts: PostOps = {create: [{title: "never"}]}
    visible: Boolean = true @withoutGlobalScopes(names: ["visible"])
}
input UserInput { id: ID name: String = "nobody" bio: String posts: PostOps fields: UserFields @spread }

type Mutation {
    echoWrite(plain: Int, text: String = "fallback", input: Outer): Mixed @field(resolver: "Echo")
    mergedWrite(a: Low @spread, b: High @spread): Mixed @field(resolver: "Echo")
    createUser(id: ID, name: String = "nobody", bio: String, input: UserFields @spread): User @create
    updateUser(id: ID, name: String = "nobody", bio: String, input: UserFields @spread): User @update
    upsertUser(id: ID, name: String = "nobody", bio: String, input: UserFields @spread): User @upsert
    createUsers(inputs: [UserInput!]!): [User!]! @createMany
    updateUsers(inputs: [UserInput!]!): [User!]! @updateMany
    upsertUsers(inputs: [UserInput!]!): [User!]! @upsertMany
    createWithDefault(input: UserFields = {bio: "from the argument"} @spread): User @create
    createPost(user: UserOps): Post @create
}
input UserOps { create: UserFields }
"#;

/// The response and the writes of a request with only the given variables.
async fn execute(query: &str, variables: Json) -> (Json, Vec<(String, Json)>) {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(SDL)
            .resolver("Echo", |info| async move { Ok(Json::Object(info.args)) }),
    )
    .unwrap();
    let probe = Arc::new(Probe::default());
    let request = Request::new(query).variables(Variables::from_json(variables));
    let response = graphql.execute_json(request, Context::new(probe.clone())).await;
    let writes = probe.writes.lock().unwrap().clone();
    (response, writes)
}

async fn assert_echo(query: &str, variables: Json, expected: Json) {
    let (response, _) = execute(query, variables.clone()).await;
    assert_eq!(response, json!({"data": {"r": expected}}), "{query} {variables}");
}

async fn assert_writes(query: &str, variables: Json, expected: &[(&str, Json)]) {
    let (response, writes) = execute(query, variables.clone()).await;
    assert!(response.get("errors").is_none(), "{query} {variables}: {response}");
    let writes: Vec<_> = writes
        .iter()
        .map(|(table, values)| (table.as_str(), values.clone()))
        .collect();
    assert_eq!(writes, expected, "{query} {variables}");
}

#[tokio::test]
async fn resolvers_receive_no_argument_or_its_default() {
    for (kind, field) in [("query", "echo"), ("mutation", "echoWrite")] {
        let mode = if field == "echo" { json!("WITH") } else { Json::Null };
        let args = |mut args: Json| {
            if !mode.is_null() {
                args["mode"] = mode.clone();
            }
            args
        };
        let query = format!("{kind} ($p: Int, $t: String) {{ r: {field}(plain: $p, text: $t) }}");
        assert_echo(&query, json!({}), args(json!({"text": "fallback"}))).await;
        assert_echo(
            &query,
            json!({"p": null, "t": null}),
            args(json!({"plain": null, "text": null})),
        )
        .await;
        let query = format!(
            "{kind} ($n: String, $s: Int) {{ r: {field}(input: {{
                note: $n, inner: {{size: $s, note: $n}}, items: [{{size: $s, note: $n}}, {{size: 1}}]
            }}) }}"
        );
        assert_echo(
            &query,
            json!({}),
            args(json!({"text": "fallback", "input": {"inner": {"size": 5}, "items": [{"size": 5}, {"size": 1}]}})),
        )
        .await;
        assert_echo(
            &query,
            json!({"n": null, "s": null}),
            args(json!({"text": "fallback", "input": {
                "note": null,
                "inner": {"size": null, "note": null},
                "items": [{"size": null, "note": null}, {"size": 1}],
            }})),
        )
        .await;
    }
}

#[tokio::test]
async fn the_default_of_a_builder_argument_reaches_a_resolver() {
    assert_echo(
        "query ($m: Trashed) { r: echo(mode: $m) }",
        json!({}),
        json!({"text": "fallback", "mode": "WITH"}),
    )
    .await;
}

#[tokio::test]
async fn an_omitted_list_item_stays_null() {
    assert_echo(
        "query ($v: Int) { r: echo(list: [1, $v]) }",
        json!({}),
        json!({"text": "fallback", "mode": "WITH", "list": [1, null]}),
    )
    .await;
}

#[tokio::test]
async fn a_restored_spread_default_loses_against_a_sent_value() {
    for (kind, field) in [("query", "merged"), ("mutation", "mergedWrite")] {
        let head = format!("{kind} ($t: Int)");
        for (arguments, expected) in [
            ("a: {token: $t}, b: {token: 9}", 9),
            ("a: {token: $t}, b: {}", 1),
            ("a: {token: $t}", 1),
        ] {
            let query = format!("{head} {{ r: {field}({arguments}) }}");
            assert_echo(&query, json!({}), json!({"token": expected})).await;
        }
    }
}

#[tokio::test]
async fn single_writes_leave_out_omitted_values() {
    for action in ["createUser", "updateUser", "upsertUser"] {
        let id = |mut values: Json| {
            if action != "updateUser" {
                values["id"] = json!(7);
            }
            values
        };
        // Direct arguments.
        let query = format!("mutation ($n: String, $b: String) {{ {action}(id: 7, name: $n, bio: $b) {{ id }} }}");
        assert_writes(&query, json!({}), &[("users", id(json!({"name": "nobody"})))]).await;
        assert_writes(
            &query,
            json!({"n": null, "b": null}),
            &[("users", id(json!({"name": null, "bio": null})))],
        )
        .await;
        // Fields of a spread input. The direct default of `name` wins over the one of the field.
        let query =
            format!("mutation ($b: String, $c: String) {{ {action}(id: 7, input: {{bio: $b, city: $c}}) {{ id }} }}");
        assert_writes(&query, json!({}), &[("users", id(json!({"name": "nobody"})))]).await;
        assert_writes(
            &query,
            json!({"b": "x", "c": null}),
            &[("users", id(json!({"name": "nobody", "bio": "x", "town": null})))],
        )
        .await;
    }
}

#[tokio::test]
async fn bulk_writes_leave_out_omitted_values_per_item() {
    for action in ["createUsers", "updateUsers", "upsertUsers"] {
        let id = |mut values: Json| {
            if action != "updateUsers" {
                values["id"] = json!(7);
            }
            values
        };
        let query = format!(
            r#"mutation ($n: String, $b: String, $p: PostOps) {{ {action}(inputs: [
                {{id: 7, name: $n, bio: $b, posts: $p}}, {{id: 7, name: "Dee", bio: null}}
            ]) {{ id }} }}"#
        );
        assert_writes(
            &query,
            json!({}),
            &[
                ("users", id(json!({"name": "nobody"}))),
                ("users", id(json!({"name": "Dee", "bio": null}))),
            ],
        )
        .await;
    }
}

#[tokio::test]
async fn an_omitted_input_takes_the_argument_default() {
    let query = "mutation ($i: UserFields) { createWithDefault(input: $i) { id } }";
    assert_writes(query, json!({}), &[("users", json!({"bio": "from the argument"}))]).await;
    assert_writes(query, json!({"i": null}), &[("users", json!({}))]).await;
}

#[tokio::test]
async fn nested_writes_leave_out_omitted_values() {
    assert_writes(
        "mutation ($n: String, $t: String) {
            createUser(name: \"Dee\", input: {posts: {create: [
                {title: $t, note: $n, comments: {create: [{body: $t, note: $n}]}}
            ]}}) { id }
        }",
        json!({}),
        &[
            ("users", json!({"name": "Dee"})),
            ("posts", json!({"title": "untitled", "user_id": 7})),
            ("comments", json!({"body": "comment", "post_id": 7})),
        ],
    )
    .await;
    assert_writes(
        "mutation ($n: String) { createPost(user: {create: {name: $n, bio: $n}}) { id } }",
        json!({}),
        &[("users", json!({"name": "nobody"})), ("posts", json!({"user_id": 7}))],
    )
    .await;
}

/// A field default can fill a column, but it must not write other rows or lift a scope.
#[tokio::test]
async fn an_omitted_operation_starts_no_nested_write() {
    for input in [
        "{posts: $ops, visible: $flag}",
        "{posts: {connect: $ids}, visible: $flag}",
        "{posts: {create: $posts}, visible: $flag}",
    ] {
        let mut declared = vec!["$flag: Boolean"];
        for (name, definition) in [
            ("$ops", "$ops: PostOps"),
            ("$ids", "$ids: [ID!]"),
            ("$posts", "$posts: [PostInput!]"),
        ] {
            if input.contains(name) {
                declared.push(definition);
            }
        }
        let query = format!(
            "mutation ({}) {{ createUser(name: \"Dee\", input: {input}) {{ id }} }}",
            declared.join(", ")
        );
        assert_writes(&query, json!({}), &[("users", json!({"name": "Dee"}))]).await;
    }
    assert_writes(
        "mutation ($c: CommentOps, $n: [CommentInput!]) {
            createUser(name: \"Dee\", input: {posts: {create: [{comments: $c}, {comments: {create: $n}}]}}) { id }
        }",
        json!({}),
        &[
            ("users", json!({"name": "Dee"})),
            ("posts", json!({"user_id": 7})),
            ("posts", json!({"user_id": 7})),
        ],
    )
    .await;
}
