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
    inspect(filter: Pack @spread): Mixed @field(resolver: "Echo")
    check(filter: Filter @spread): Mixed @field(resolver: "Echo")
    post: Post @field(resolver: "Post")
    paged(a: Low @spread, b: High @spread): [Comment!]! @paginate(resolver: "Page")
    merged(a: Low @spread, b: High @spread): Mixed @field(resolver: "Echo")
}
type User { id: ID! posts: [Post!]! @hasMany }
type Post { echo(a: Low @spread): Mixed @method id: ID! user: User @belongsTo comments: [Comment!]! @hasMany }
type Comment { id: ID! }
type Location { id: ID! x: Int y: Int inner: Location }

input Inner { size: Int = 5 note: String }
input Outer { note: String inner: Inner items: [Inner!] }
input Leaf { number: Int = 11 text: String = "leaf" }
input Pack { leaf: Leaf = {number: 7} leaves: [Leaf] = [{}, null] }
input Range { from: Int = 2 to: Int = 3 }
input Filter { range: Range = {} @whereBetween(key: "id") }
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
input UserInput { id: ID name: String = "nobody" bio: String posts: PostOps = {create: [{title: "ghost", comments: null}], connect: null} fields: UserFields @spread }
input Bulk { inputs: [UserInput!]! }
input DefaultBulk { inputs: [UserInput!] = [{id: 42, bio: "default", posts: {create: [{title: "ghost", comments: null}], connect: null}}] }
input WrappedBulk { bulk: DefaultBulk = {inputs: [{id: 43, bio: "wrapped", fields: {city: "Rome", posts: {connect: [9]}}}]} @spread }
input Group { rows: [UserInput!] = [{id: 8, posts: {create: [{title: "ghost-2", comments: null}], connect: null}}] }
input Draft {
    id: ID
    body: String
    alias: String = "renamed-default" @rename(attribute: "title")
    title: String
    fields: Fields = {body: "spread-default"} @spread
    details: Details @spread
}
input Fields { body: String title: String }
input Details { summary: String = "Plain" @rename(attribute: "body") }
input LocationInput { x: Int! y: Int = 5 tags: [String!] = ["tag"] inner: LocationInput }

type Mutation {
    echoWrite(plain: Int, text: String = "fallback", input: Outer): Mixed @field(resolver: "Echo")
    inspectWrite(filter: Pack @spread): Mixed @field(resolver: "Echo")
    mergedWrite(a: Low @spread, b: High @spread): Mixed @field(resolver: "Echo")
    createUser(id: ID, name: String = "nobody", bio: String, input: UserFields @spread): User @create
    updateUser(id: ID, name: String = "nobody", bio: String, input: UserFields @spread): User @update
    upsertUser(id: ID, name: String = "nobody", bio: String, input: UserFields @spread): User @upsert
    createUsers(inputs: [UserInput!]!): [User!]! @createMany
    updateUsers(inputs: [UserInput!]!): [User!]! @updateMany
    upsertUsers(inputs: [UserInput!]!): [User!]! @upsertMany
    createWithDefault(input: UserFields = {bio: "from the argument"} @spread): User @create
    createPost(user: UserOps): Post @create
    createLocation(input: LocationInput! @spread): Location @create
    createPack(input: Pack @spread): User! @create
    createPacks(inputs: [Pack!]!): [User!]! @createMany
    make(input: Bulk @spread): [User!]! @createMany
    makeDefault(input: DefaultBulk @spread): [User!]! @createMany
    makeWrapped(input: WrappedBulk @spread): [User!]! @createMany
    updateWrapped(input: WrappedBulk @spread): [User!]! @updateMany
    updateDefault(input: DefaultBulk @spread): [User!]! @updateMany
    upsertDefault(input: DefaultBulk @spread): [User!]! @upsertMany
    makeNested(group: Group @nest, inputs: [UserInput!]!): [User!]! @createMany
    makeDraft(input: Draft @spread): User! @create
    makeDrafts(inputs: [Draft!]!): [User!]! @createMany
}
input UserOps { create: UserFields }
"#;

/// The response and the writes of a request with only the given variables.
async fn execute(query: &str, variables: Json) -> (Json, Vec<(String, Json)>) {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(SDL)
            .resolver("Echo", |info| async move { Ok(Json::Object(info.args)) })
            .resolver("Page", |info| async move {
                Ok(json!({"data": [{"id": info.args.get("token")}], "paginatorInfo": {}}))
            })
            .method("Post", "echo", |_, args| Ok(Json::Object(args.clone())))
            .resolver("Post", |_| async { Ok(json!({"id": 1})) }),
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

async fn assert_error_without_write(query: &str, variables: Json) {
    let (response, writes) = execute(query, variables).await;
    assert!(response.get("errors").is_some(), "{query}: {response}");
    assert!(writes.is_empty(), "{query}: {writes:?}");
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
        let query = format!("{kind} {{ r: {field}(input: {{inner: {{}}}}) }}");
        assert_echo(
            &query,
            json!({}),
            args(json!({"text": "fallback", "input": {"inner": {"size": 5}}})),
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
async fn spread_field_defaults_complete_nested_objects_and_lists() {
    let expected = json!({
        "leaf": {"number": 7, "text": "leaf"},
        "leaves": [{"number": 11, "text": "leaf"}, null]
    });
    assert_echo("query { r: inspect(filter: {}) }", json!({}), expected.clone()).await;
    assert_writes(
        "mutation { createPacks(inputs: [{}]) { id } }",
        json!({}),
        &[("users", expected.clone())],
    )
    .await;
    assert_writes(
        "mutation { createPack(input: {}) { id } }",
        json!({}),
        &[("users", expected)],
    )
    .await;
}

#[tokio::test]
async fn custom_resolvers_do_not_receive_model_filter_defaults() {
    for query in [
        "query { r: check(filter: {}) }",
        "query { r: check(filter: {range: {}}) }",
    ] {
        assert_echo(query, json!({}), json!({"range": {}})).await;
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
async fn resolvers_outside_query_receive_defaults_of_absent_spread_fields() {
    for (kind, field) in [("query", "merged"), ("mutation", "mergedWrite")] {
        for (arguments, expected) in [
            ("a: {}", json!({"token": 1})),
            ("a: {}, b: {token: 9}", json!({"token": 9})),
            ("a: {token: null}", json!({"token": null})),
            ("b: {}", json!({})),
        ] {
            assert_echo(&format!("{kind} {{ r: {field}({arguments}) }}"), json!({}), expected).await;
        }
        let query = format!("{kind} ($a: Low) {{ r: {field}(a: $a) }}");
        assert_echo(&query, json!({"a": {}}), json!({"token": 1})).await;
    }
    let expected = json!({
        "leaf": {"number": 7, "text": "leaf"},
        "leaves": [{"number": 11, "text": "leaf"}, null]
    });
    assert_echo("mutation { r: inspectWrite(filter: {}) }", json!({}), expected).await;
    let (response, _) = execute("{ post { echo(a: {}) } }", json!({})).await;
    assert_eq!(response, json!({"data": {"post": {"echo": {"token": 1}}}}));
    for (arguments, expected) in [("a: {}", 1), ("a: {}, b: {token: 9}", 9)] {
        let (response, _) = execute(
            &format!("{{ paged({arguments}, first: 5) {{ data {{ id }} }} }}"),
            json!({}),
        )
        .await;
        assert_eq!(
            response,
            json!({"data": {"paged": {"data": [{"id": expected.to_string()}]}}})
        );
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
async fn an_omitted_create_argument_does_not_add_input_field_defaults() {
    assert_writes(
        "mutation { createWithDefault { id } }",
        json!({}),
        &[("users", json!({"bio": "from the argument"}))],
    )
    .await;
}

#[tokio::test]
async fn create_applies_defaults_inside_the_input_object() {
    let expected = json!({
        "x": 1,
        "y": 5,
        "tags": ["tag"],
        "inner": {"x": 2, "y": 5, "tags": ["tag"]}
    });
    for (query, variables) in [
        (
            "mutation { createLocation(input: {x: 1, inner: {x: 2}}) { id } }",
            json!({}),
        ),
        (
            "mutation ($tags: [String!]) { createLocation(input: {x: 1, tags: $tags, inner: {x: 2}}) { id } }",
            json!({}),
        ),
    ] {
        assert_writes(query, variables, &[("locations", expected.clone())]).await;
    }
}

#[tokio::test]
async fn create_many_does_not_start_omitted_relation_writes() {
    for (query, variables) in [
        ("mutation { make(input: {inputs: [{id: 7}]}) { id } }", json!({})),
        (
            "mutation ($bulk: Bulk) { make(input: $bulk) { id } }",
            json!({"bulk": {"inputs": [{"id": 7}]}}),
        ),
    ] {
        assert_writes(query, variables, &[("users", json!({"id": 7, "name": "nobody"}))]).await;
    }
}

#[tokio::test]
async fn create_many_preserves_values_with_rename_and_spread_defaults() {
    assert_writes(
        "mutation ($missing: String) {
            makeDrafts(inputs: [
                {id: 7, body: \"client\", title: \"custom\"},
                {id: 8, body: null, title: null},
                {id: 9},
                {id: 10, title: $missing},
                {id: 11, fields: {title: $missing}}
            ]) { id }
        }",
        json!({}),
        &[
            ("users", json!({"id": 7, "body": "client", "title": "custom"})),
            ("users", json!({"id": 8, "body": null, "title": null})),
            ("users", json!({"id": 9, "title": "renamed-default"})),
            ("users", json!({"id": 10, "title": "renamed-default"})),
            ("users", json!({"id": 11, "title": "renamed-default"})),
        ],
    )
    .await;
}

/// Only a single create writes the default of a spread object that the client leaves out.
#[tokio::test]
async fn an_absent_spread_object_takes_its_default_in_a_single_create_only() {
    for (query, expected) in [
        (
            "mutation { makeDraft(input: {id: 7}) { id } }",
            json!({"id": 7, "title": "renamed-default", "body": "spread-default"}),
        ),
        (
            "mutation { makeDrafts(inputs: [{id: 7}]) { id } }",
            json!({"id": 7, "title": "renamed-default"}),
        ),
    ] {
        assert_writes(query, json!({}), &[("users", expected)]).await;
    }
}

#[tokio::test]
async fn create_many_defaults_supplied_spread_objects_per_row() {
    let expected = [
        ("users", json!({"title": "T", "body": "Plain"})),
        ("users", json!({"title": "U", "body": null})),
        ("users", json!({"title": "V", "body": "given"})),
        ("users", json!({"title": "W"})),
    ];
    assert_writes(
        r#"mutation { makeDrafts(inputs: [
            {title: "T", details: {}},
            {title: "U", details: {summary: null}},
            {title: "V", details: {summary: "given"}},
            {title: "W"}
        ]) { id } }"#,
        json!({}),
        &expected,
    )
    .await;
    assert_writes(
        "mutation ($rows: [Draft!]!) { makeDrafts(inputs: $rows) { id } }",
        json!({"rows": [
            {"title":"T", "details":{}},
            {"title":"U", "body":null, "details":{}},
            {"title":"V", "fields":{"body":"given"}, "details":{}},
            {"title":"W", "details":null}
        ]}),
        &expected,
    )
    .await;
    assert_writes(
        r#"mutation ($text: String) { makeDrafts(inputs: [
            {title:"T", body:$text, details:{}},
            {title:"U", body:null, details:{summary:$text}},
            {title:"V", fields:{body:"given"}, details:{summary:$text}},
            {title:"W"}
        ]) { id } }"#,
        json!({}),
        &expected,
    )
    .await;
}

#[tokio::test]
async fn restored_spread_objects_do_not_overwrite_supplied_columns() {
    assert_writes(
        r#"mutation ($fields: Fields) { makeDrafts(inputs: [
            {title:"T", body:null, fields:$fields},
            {title:"U", body:"given", fields:$fields},
            {title:"V", fields:$fields}
        ]) { id } }"#,
        json!({}),
        &[
            ("users", json!({"title":"T","body":null})),
            ("users", json!({"title":"U","body":"given"})),
            ("users", json!({"title":"V","body":"spread-default"})),
        ],
    )
    .await;
}

#[tokio::test]
async fn nested_create_many_does_not_start_defaulted_group_or_item_writes() {
    for group in ["group: {rows: [{id: 8}]}", "group: {}"] {
        let query = format!("mutation {{ makeNested({group}, inputs: [{{id: 7}}]) {{ id }} }}");
        assert_writes(&query, json!({}), &[("users", json!({"id": 7, "name": "nobody"}))]).await;
    }
}

#[tokio::test]
async fn bulk_writes_require_inputs_without_starting_defaulted_writes() {
    for query in [
        "mutation { make(input: {}) { id } }",
        "mutation { makeDefault(input: {}) { id } }",
        "mutation { updateDefault(input: {}) { id } }",
        "mutation { upsertDefault(input: {}) { id } }",
        "mutation { updateWrapped(input: {}) { id } }",
    ] {
        assert_error_without_write(query, json!({})).await;
    }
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

/// The rows of a bulk write take their default like any other field, but only as attributes.
#[tokio::test]
async fn an_omitted_variable_restores_the_default_rows_of_a_bulk_write() {
    let rows = "($missing: [UserInput!])";
    for (declared, query, id, values) in [
        (
            rows,
            "makeDefault(input: {inputs: $missing})",
            Some(42),
            json!({"bio": "default"}),
        ),
        (
            rows,
            "upsertDefault(input: {inputs: $missing})",
            Some(42),
            json!({"bio": "default"}),
        ),
        (
            rows,
            "updateDefault(input: {inputs: $missing})",
            None,
            json!({"bio": "default"}),
        ),
        (
            rows,
            "updateWrapped(input: {bulk: {inputs: $missing}})",
            None,
            json!({"bio": "default"}),
        ),
        (
            "($missing: DefaultBulk)",
            "makeWrapped(input: {bulk: $missing})",
            Some(43),
            json!({"bio": "wrapped", "town": "Rome"}),
        ),
        (
            "($missing: DefaultBulk)",
            "updateWrapped(input: {bulk: $missing})",
            None,
            json!({"bio": "wrapped", "town": "Rome"}),
        ),
    ] {
        let mut expected = values;
        if let Some(id) = id {
            expected["id"] = json!(id);
        }
        let query = format!("mutation {declared} {{ {query} {{ id }} }}");
        assert_writes(&query, json!({}), &[("users", expected)]).await;
    }
}
