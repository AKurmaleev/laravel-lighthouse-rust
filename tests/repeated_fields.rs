//! Fields that share a response key in a selection set are merged and resolved once, as the GraphQL specification
//! asks for in `CollectFields` and `ExecuteSelectionSet`.

use std::future::poll_fn;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, Variables,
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
type Query {
    ping(x: Int): Int @field(resolver: "Count")
    pong: Int @field(resolver: "Count")
    obj(x: Int): Obj @field(resolver: "Obj")
    items: [Obj!]! @field(resolver: "Items")
    grid: [[Obj!]!]! @field(resolver: "Grid")
    mixed: [Item!] @field(resolver: "Mixed")
    fail: Int @field(resolver: "Fail")
    failObj: Obj @field(resolver: "Fail")
}
type Mutation {
    save(x: Int): Int @field(resolver: "Count")
    other: Int @field(resolver: "Count")
    fail: Int @field(resolver: "Fail")
    required: Int! @field(resolver: "Fail")
}
type Obj {
    a: Int
    b: Int
    child(x: Int): Child @field(resolver: "Child")
    broken: Int! @field(resolver: "Fail")
    missing: Int!
}
type Child { n: Int m: Int }
union Item = Obj
"#;

#[derive(Clone, Default)]
struct Calls {
    /// Every resolver call. `Count` returns the number, so a response shows which call it came from.
    total: Arc<AtomicUsize>,
    fields: Arc<Mutex<Vec<String>>>,
}

impl Calls {
    fn record(&self, field: &str) -> usize {
        self.fields.lock().unwrap().push(field.to_owned());
        self.total.fetch_add(1, Ordering::SeqCst) + 1
    }
}

/// Give the other futures of the request a turn, without a Tokio runtime.
async fn yield_once() {
    let mut yielded = false;
    poll_fn(|cx| {
        if std::mem::replace(&mut yielded, true) {
            return Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

fn graphql(calls: &Calls) -> GraphQL {
    let resolver = |result: fn(usize) -> Result<Value>| {
        let calls = calls.clone();
        move |info: laravel_lighthouse::ResolveInfo| {
            let call = calls.record(info.field_name());
            async move {
                yield_once().await;
                result(call)
            }
        }
    };
    let mut lighthouse = Lighthouse::new()
        .schema_sdl(SDL)
        .resolver("Count", resolver(|call| Ok(json!(call))))
        .resolver("Obj", resolver(|_| Ok(json!({ "a": 1, "b": 2 }))))
        .resolver("Child", resolver(|_| Ok(json!({ "n": 3, "m": 4 }))))
        .resolver(
            "Items",
            resolver(|_| Ok(json!([{ "a": 1, "b": 2 }, { "a": 3, "b": 4 }]))),
        )
        .resolver(
            "Grid",
            resolver(|_| Ok(json!([[{ "a": 1, "b": 2 }], [{ "a": 3, "b": 4 }]]))),
        )
        .resolver(
            "Mixed",
            resolver(|_| Ok(json!([{ "__typename": "Obj" }, { "__typename": "Child" }]))),
        )
        .resolver("Fail", resolver(|_| Err(Error::client("It failed."))));
    lighthouse.settings_mut().debug = false;
    GraphQL::build(lighthouse).unwrap()
}

/// The response and the fields whose resolver ran.
async fn execute(request: impl Into<Request>) -> (Value, Vec<String>) {
    let calls = Calls::default();
    let response = graphql(&calls)
        .execute_json(request, Context::new(Arc::new(NoData)))
        .await;
    let fields = calls.fields.lock().unwrap().clone();
    assert_eq!(calls.total.load(Ordering::SeqCst), fields.len());
    (response, fields)
}

async fn assert_data(query: &str, data: Value, resolved: &[&str]) {
    let (response, fields) = execute(query).await;
    assert_eq!(response, json!({ "data": data }), "{query}");
    assert_eq!(fields, resolved, "{query}");
}

#[tokio::test]
async fn a_repeated_root_field_resolves_once() {
    for query in [
        "mutation { save save }",
        "mutation { save save save }",
        "mutation { save ... on Mutation { save } }",
        "mutation { save ... { save } }",
        "mutation { ...F save } fragment F on Mutation { save }",
        "mutation { ...F ...G } fragment F on Mutation { save } fragment G on Mutation { ...F }",
        "mutation { save(x: 1) save(x: 1) }",
    ] {
        assert_data(query, json!({ "save": 1 }), &["save"]).await;
    }
    assert_data(
        "mutation { ...F result: save } fragment F on Mutation { result: save }",
        json!({ "result": 1 }),
        &["save"],
    )
    .await;
    for query in [
        "{ ping ping }",
        "{ ping ... on Query { ping } }",
        "{ ...F ping } fragment F on Query { ping }",
    ] {
        assert_data(query, json!({ "ping": 1 }), &["ping"]).await;
    }
}

#[tokio::test]
async fn distinct_response_keys_resolve_separately() {
    assert_data(
        "mutation { a: save b: save }",
        json!({ "a": 1, "b": 2 }),
        &["save", "save"],
    )
    .await;
    // The repeated key does not change the order of the others, which run one after another.
    assert_data(
        "mutation { a: save other a: save b: save }",
        json!({ "a": 1, "other": 2, "b": 3 }),
        &["save", "other", "save"],
    )
    .await;
    assert_data(
        "{ first: obj { child { n } } second: obj { child { n } } first: obj { child { n } } }",
        json!({ "first": { "child": { "n": 3 } }, "second": { "child": { "n": 3 } } }),
        &["obj", "obj", "child", "child"],
    )
    .await;
}

#[tokio::test]
async fn sub_selections_of_repeated_objects_are_merged() {
    assert_data(
        "{ obj { a } obj { b } }",
        json!({ "obj": { "a": 1, "b": 2 } }),
        &["obj"],
    )
    .await;
    assert_data(
        "{ obj { child { n } } obj { child { m } } }",
        json!({ "obj": { "child": { "n": 3, "m": 4 } } }),
        &["obj", "child"],
    )
    .await;
}

#[tokio::test]
async fn list_items_keep_their_own_paths() {
    assert_data(
        "{ items { a child { n } } items { b child { m } } }",
        json!({ "items": [
            { "a": 1, "b": 2, "child": { "n": 3, "m": 4 } },
            { "a": 3, "b": 4, "child": { "n": 3, "m": 4 } },
        ] }),
        &["items", "child", "child"],
    )
    .await;
    assert_data(
        "{ grid { child { n } child { n } } }",
        json!({ "grid": [[{ "child": { "n": 3 } }], [{ "child": { "n": 3 } }]] }),
        &["grid", "child", "child"],
    )
    .await;
}

#[tokio::test]
async fn skipped_occurrences_do_not_count() {
    for (query, resolved) in [
        ("mutation($on: Boolean!) { save @include(if: $on) save }", 1),
        ("mutation($on: Boolean!) { save save @skip(if: $on) }", 1),
        (
            "mutation($on: Boolean!) { save @include(if: $on) save @include(if: $on) }",
            1,
        ),
        (
            "mutation($on: Boolean!) { save @include(if: $on) save @skip(if: $on) }",
            1,
        ),
    ] {
        for on in [true, false] {
            let request = Request::new(query).variables(Variables::from_json(json!({ "on": on })));
            let (response, fields) = execute(request).await;
            let none = !on && query.matches("@include").count() == 2;
            assert_eq!(
                fields.len(),
                if none { 0 } else { resolved },
                "{query} {on}: {response}"
            );
            assert!(response.get("errors").is_none(), "{query} {on}: {response}");
        }
    }
}

#[tokio::test]
async fn validation_rejects_conflicting_fields_before_any_resolver_runs() {
    for query in [
        "mutation { save(x: 1) save(x: 2) }",
        "mutation { save save(x: 2) }",
        "mutation { a: save a: other }",
        "{ a: ping a: pong }",
    ] {
        let (response, fields) = execute(query).await;
        assert!(fields.is_empty(), "{query}: {fields:?}");
        assert!(
            response["errors"][0]["message"].as_str().unwrap().contains("conflict"),
            "{query}: {response}"
        );
    }
}

/// The engine's validation misses these. The second field is refused instead of answered with the first one's result.
#[tokio::test]
async fn a_conflict_that_validation_misses_is_an_error() {
    for (query, path, resolved) in [
        (
            "mutation { save(x: 1) ... on Mutation { save(x: 2) } }",
            json!(["save"]),
            1,
        ),
        ("mutation { a: save ... on Mutation { a: other } }", json!(["a"]), 1),
        (
            "{ obj { child(x: 1) { n } } obj { child(x: 2) { n } } }",
            json!(["obj", "child"]),
            2,
        ),
    ] {
        let (response, fields) = execute(query).await;
        assert_eq!(fields.len(), resolved, "{query}: {fields:?}");
        let errors = response["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{query}: {response}");
        assert_eq!(errors[0]["path"], path, "{query}: {response}");
        assert!(
            errors[0]["message"].as_str().unwrap().contains("conflict"),
            "{response}"
        );
    }
}

#[tokio::test]
async fn a_repeated_failure_runs_once_and_is_reported_once() {
    for (query, data, paths, resolved) in [
        (
            "mutation { fail fail }",
            json!({ "fail": null }),
            vec![json!(["fail"])],
            1,
        ),
        (
            "{ failObj { a } failObj { b } }",
            json!({ "failObj": null }),
            vec![json!(["failObj"])],
            1,
        ),
        (
            "mutation { required required }",
            Value::Null,
            vec![json!(["required"])],
            1,
        ),
        (
            "{ obj { a broken } obj { b broken } }",
            json!({ "obj": null }),
            vec![json!(["obj", "broken"])],
            2,
        ),
        (
            "{ items { broken } items { broken } }",
            Value::Null,
            vec![json!(["items", 0, "broken"]), json!(["items", 1, "broken"])],
            3,
        ),
    ] {
        let (response, fields) = execute(query).await;
        assert_eq!(fields.len(), resolved, "{query}: {fields:?}");
        assert_eq!(response["data"], data, "{query}: {response}");
        let reported: Vec<_> = response["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|error| {
                assert_eq!(error["message"], "It failed.");
                error["path"].clone()
            })
            .collect();
        assert_eq!(reported, paths, "{query}: {response}");
    }
}

/// The first item nulls the list, and the second one then fails on its own.
#[tokio::test]
async fn different_failures_below_one_null_are_all_reported() {
    let (response, _) = execute("{ mixed { ... on Obj { missing } } }").await;
    assert_eq!(response["data"], json!({ "mixed": null }), "{response}");
    assert_eq!(response["errors"].as_array().unwrap().len(), 2, "{response}");
}

#[tokio::test]
async fn every_request_resolves_its_own_fields() {
    let calls = Calls::default();
    let graphql = graphql(&calls);
    let run = || graphql.execute_json("{ ping ping }", Context::new(Arc::new(NoData)));

    let (first, second) = futures_util::join!(run(), run());

    assert_eq!(calls.total.load(Ordering::SeqCst), 2);
    assert_ne!(first["data"]["ping"], second["data"]["ping"]);
}

#[test]
fn waiting_for_the_first_occurrence_needs_no_tokio_runtime() {
    let calls = Calls::default();
    let graphql = graphql(&calls);
    let mut request = std::pin::pin!(graphql.execute_json("{ ping ping }", Context::new(Arc::new(NoData))));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());

    let response = (0..100).find_map(|_| match request.as_mut().poll(&mut cx) {
        Poll::Ready(response) => Some(response),
        Poll::Pending => None,
    });

    assert_eq!(response, Some(json!({ "data": { "ping": 1 } })));
    assert_eq!(calls.total.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn fragments_that_spread_themselves_are_still_rejected() {
    for query in [
        "{ ...F } fragment F on Query { ...F }",
        "{ obj { ...F } } fragment F on Obj { child { n } ...G } fragment G on Obj { ...F }",
    ] {
        let (response, fields) = execute(query).await;
        assert!(
            fields.is_empty() && response["errors"].is_array(),
            "{query}: {response}"
        );
    }
}

#[cfg(all(feature = "laravel", feature = "search"))]
mod models {
    use std::sync::atomic::Ordering;

    use super::common::{self, query_event_counter, read_query_counter};
    use laravel::db;
    use laravel::testing::prelude::*;
    use laravel_lighthouse::MakesGraphQLRequests;
    use serde_json::{Value, json};

    async fn rows(app: &Application, table: &'static str) -> i64 {
        app.scope(async || db::table(table).count().await)
            .await
            .unwrap()
            .try_into()
            .unwrap()
    }

    /// The data of a query, and how many statements it ran.
    async fn read(query: &str) -> (Value, usize) {
        let app = common::app().await;
        let queries = read_query_counter(&app).await;
        let body = app.graphql(query).await.json();
        assert!(body.get("errors").is_none(), "{query}: {body}");
        (body["data"].clone(), queries.load(Ordering::SeqCst))
    }

    /// A query with repeated fields returns the same data as its merged form, with as many statements.
    async fn assert_same_read(repeated: &str, merged: &str) {
        let (data, queries) = read(repeated).await;
        let (expected, expected_queries) = read(merged).await;
        assert_eq!(data, expected, "{repeated}");
        assert_eq!(queries, expected_queries, "{repeated}");
    }

    #[laravel::test]
    async fn a_repeated_create_writes_one_row() {
        let app = common::app().await;
        let user = common::user(&app, 1).await;
        let before = rows(&app, "posts").await;

        let body = app
            .graphql(
                r#"mutation { createPost(title: "Once") { id } createPost(title: "Once") { title author { name } } }"#,
            )
            .acting_as(&user)
            .await
            .json();

        assert_eq!(
            body,
            json!({ "data": { "createPost": { "id": "5", "title": "Once", "author": { "name": "Taylor" } } } })
        );
        assert_eq!(rows(&app, "posts").await, before + 1);
    }

    #[laravel::test]
    async fn aliased_creates_still_write_two_rows() {
        let app = common::app().await;
        let user = common::user(&app, 1).await;
        let before = rows(&app, "posts").await;

        let body = app
            .graphql(r#"mutation { a: createPost(title: "Twice") { id } b: createPost(title: "Twice") { id } }"#)
            .acting_as(&user)
            .await
            .json();

        assert_eq!(body, json!({ "data": { "a": { "id": "5" }, "b": { "id": "6" } } }));
        assert_eq!(rows(&app, "posts").await, before + 2);
    }

    /// The statements of a mutation, which must succeed.
    async fn write(query: &str) -> (Value, usize) {
        let app = common::app().await;
        let user = common::user(&app, 1).await;
        let queries = query_event_counter(&app).await;
        let body = app.graphql(query).acting_as(&user).await.json();
        assert!(body.get("errors").is_none(), "{query}: {body}");
        (body["data"].clone(), queries.load(Ordering::SeqCst))
    }

    #[laravel::test]
    async fn a_repeated_update_or_delete_touches_the_rows_once() {
        for (repeated, once) in [
            (
                r#"mutation { updatePost(id: 1, title: "New") { id } updatePost(id: 1, title: "New") { title } }"#,
                r#"mutation { updatePost(id: 1, title: "New") { id title } }"#,
            ),
            (
                "mutation { deleteUser(id: 3) { id } deleteUser(id: 3) { name } }",
                "mutation { deleteUser(id: 3) { id name } }",
            ),
            (
                "mutation { forceDeletePost(id: 1) { id } ... on Mutation { forceDeletePost(id: 1) { title } } }",
                "mutation { forceDeletePost(id: 1) { id title } }",
            ),
        ] {
            let (data, queries) = write(repeated).await;
            let (expected, expected_queries) = write(once).await;
            assert_eq!(data, expected, "{repeated}");
            assert_eq!(queries, expected_queries, "{repeated}");
        }
    }

    #[laravel::test]
    async fn model_fields_return_every_selected_column_and_relation() {
        assert_same_read(
            "{ allUsers { id } allUsers { name posts { title } } }",
            "{ allUsers { id name posts { title } } }",
        )
        .await;
    }

    #[laravel::test]
    async fn paginated_fields_return_the_data_and_the_page_info() {
        assert_same_read(
            "{ users(first: 2) { data { id } } users(first: 2) { paginatorInfo { total lastPage } data { name } } }",
            "{ users(first: 2) { data { id name } paginatorInfo { total lastPage } } }",
        )
        .await;
        assert_same_read(
            "{ usersConnection(first: 2) { edges { cursor } } usersConnection(first: 2) { edges { node { name } } pageInfo { total } } }",
            "{ usersConnection(first: 2) { edges { cursor node { name } } pageInfo { total } } }",
        )
        .await;
    }

    #[laravel::test]
    async fn a_repeated_relation_is_loaded_once() {
        for (repeated, merged) in [
            (
                "{ user(id: 1) { posts { id } posts { title author { name } } } }",
                "{ user(id: 1) { posts { id title author { name } } } }",
            ),
            (
                "{ user(id: 1) { posts { id } } user(id: 1) { posts { title } } }",
                "{ user(id: 1) { posts { id title } } }",
            ),
            (
                "{ allUsers { pagedPosts { data { id } } pagedPosts { data { title } paginatorInfo { total } } } }",
                "{ allUsers { pagedPosts { data { id title } paginatorInfo { total } } } }",
            ),
            (
                "{ allUsers { postTitles postsTotal } allUsers { postTitles name } }",
                "{ allUsers { postTitles postsTotal name } }",
            ),
            (
                "{ searchAll { ... on Post { id } ... on User { id } } searchAll { ... on Post { title } ... on User { name } } }",
                "{ searchAll { ... on Post { id title } ... on User { id name } } }",
            ),
        ] {
            assert_same_read(repeated, merged).await;
        }
    }
}
