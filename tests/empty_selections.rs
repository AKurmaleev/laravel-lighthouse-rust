//! An object without a selected field is `{}`, as `ExecuteSelectionSet` in the GraphQL specification asks for. Only a
//! real null is `null`.

use std::sync::Arc;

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
    ping(x: Int): Int @field(resolver: "One")
    obj: Obj @field(resolver: "Obj")
    required: Obj! @field(resolver: "Obj")
    none: Obj @field(resolver: "None")
    failed: Obj @field(resolver: "Fail")
    items: [Obj!]! @field(resolver: "Items")
    sparse: [Obj] @field(resolver: "Sparse")
    grid: [[Obj!]!]! @field(resolver: "Grid")
    pets: [Pet!]! @field(resolver: "Pets")
    animals: [Animal!]! @field(resolver: "Pets")
    pet: Pet @field(resolver: "Dog")
}
type Mutation { save: Obj @field(resolver: "Obj") }
type Obj {
    a: Int
    b: Int
    child(x: Int): Obj @field(resolver: "Obj")
    nothing: Obj
    broken: Int! @field(resolver: "Fail")
}
interface Animal { name: String }
type Dog implements Animal { name: String bark: String }
type Cat implements Animal { name: String meow: String }
union Pet = Dog | Cat
"#;

async fn execute(request: impl Into<Request>) -> Value {
    let mut lighthouse = Lighthouse::new()
        .schema_sdl(SDL)
        .resolver("One", |_| async { Ok(json!(1)) })
        .resolver("None", |_| async { Ok(Value::Null) })
        .resolver("Fail", |_| async { Err(Error::client("It failed.")) })
        .resolver("Obj", |_| async { Ok(json!({ "a": 1, "b": 2 })) })
        .resolver("Items", |_| async {
            Ok(json!([{ "a": 1, "b": 2 }, { "a": 3, "b": 4 }]))
        })
        .resolver("Sparse", |_| async { Ok(json!([{ "a": 1 }, null])) })
        .resolver("Grid", |_| async { Ok(json!([[{ "a": 1 }], [{ "a": 3 }]])) })
        .resolver("Dog", |_| async { Ok(json!({ "__typename": "Dog", "bark": "Woof" })) })
        .resolver("Pets", |_| async {
            Ok(json!([
                { "__typename": "Dog", "name": "Rex", "bark": "Woof" },
                { "__typename": "Cat", "name": "Tom", "meow": "Miau" },
            ]))
        });
    lighthouse.settings_mut().debug = false;
    GraphQL::build(lighthouse)
        .unwrap()
        .execute_json(request, Context::new(Arc::new(NoData)))
        .await
}

async fn assert_data(query: &str, data: Value) {
    assert_eq!(execute(query).await, json!({ "data": data }), "{query}");
}

#[tokio::test]
async fn an_object_with_only_skipped_fields_is_empty() {
    for (query, data) in [
        ("{ obj { a @skip(if: true) } }", json!({ "obj": {} })),
        ("{ obj { a @include(if: false) } }", json!({ "obj": {} })),
        ("{ required { a @skip(if: true) } }", json!({ "required": {} })),
        ("mutation { save { a @skip(if: true) } }", json!({ "save": {} })),
        ("{ obj { ... @skip(if: true) { a } } }", json!({ "obj": {} })),
        ("{ obj { ... { a @skip(if: true) } } }", json!({ "obj": {} })),
        (
            "{ obj { ...F } } fragment F on Obj { a @skip(if: true) }",
            json!({ "obj": {} }),
        ),
        (
            "{ obj { a child { a @skip(if: true) } } }",
            json!({ "obj": { "a": 1, "child": {} } }),
        ),
        ("{ items { a @skip(if: true) } }", json!({ "items": [{}, {}] })),
        ("{ grid { a @skip(if: true) } }", json!({ "grid": [[{}], [{}]] })),
        ("{ pet { ... on Cat { name } } }", json!({ "pet": {} })),
    ] {
        assert_data(query, data).await;
    }
}

#[tokio::test]
async fn an_empty_occurrence_keeps_the_fields_of_the_others() {
    for (query, data) in [
        ("{ obj { a @skip(if: true) } obj { b } }", json!({ "obj": { "b": 2 } })),
        ("{ obj { b } obj { a @skip(if: true) } }", json!({ "obj": { "b": 2 } })),
        (
            "{ obj { child { a @skip(if: true) } } obj { child { b } } }",
            json!({ "obj": { "child": { "b": 2 } } }),
        ),
        (
            "{ items { a @skip(if: true) } items { b } }",
            json!({ "items": [{ "b": 2 }, { "b": 4 }] }),
        ),
    ] {
        assert_data(query, data).await;
    }
}

#[tokio::test]
async fn items_of_a_type_that_nothing_is_selected_for_are_empty() {
    for field in ["pets", "animals"] {
        for (selection, items) in [
            ("{ ... on Dog { bark } }", json!([{ "bark": "Woof" }, {}])),
            ("{ ...F } fragment F on Cat { meow }", json!([{}, { "meow": "Miau" }])),
            (
                "{ ... on Animal { ... on Dog { bark } } }",
                json!([{ "bark": "Woof" }, {}]),
            ),
            (
                "{ ... on Animal { name } }",
                json!([{ "name": "Rex" }, { "name": "Tom" }]),
            ),
        ] {
            let query = match selection.split_once(" fragment") {
                Some((selection, fragment)) => format!("{{ {field} {selection} }} fragment{fragment}"),
                None => format!("{{ {field} {selection} }}"),
            };
            assert_data(&query, json!({ field: items })).await;
        }
        assert_data(
            &format!("{{ {field} {{ ... on Dog {{ bark }} }} {field} {{ ... on Cat {{ meow }} }} }}"),
            json!({ field: [{ "bark": "Woof" }, { "meow": "Miau" }] }),
        )
        .await;
    }
}

#[tokio::test]
async fn data_is_empty_when_every_root_field_is_skipped() {
    for query in [
        "{ ping @skip(if: true) }",
        "{ ping @include(if: false) obj @skip(if: true) { a } }",
        "{ ... @skip(if: true) { ping } }",
        "mutation { save @skip(if: true) { a } }",
    ] {
        assert_data(query, json!({})).await;
    }
}

#[tokio::test]
async fn real_nulls_stay_null() {
    for (query, data) in [
        ("{ none { a } }", json!({ "none": null })),
        ("{ none { a @skip(if: true) } }", json!({ "none": null })),
        ("{ none { a @skip(if: true) } none { b } }", json!({ "none": null })),
        (
            "{ obj { nothing { a @skip(if: true) } } }",
            json!({ "obj": { "nothing": null } }),
        ),
        ("{ sparse { a @skip(if: true) } }", json!({ "sparse": [{}, null] })),
    ] {
        assert_data(query, data).await;
    }
}

#[tokio::test]
async fn failures_still_become_null() {
    for (query, data, path) in [
        (
            "{ failed { a @skip(if: true) } }",
            json!({ "failed": null }),
            json!(["failed"]),
        ),
        ("{ obj { broken } }", json!({ "obj": null }), json!(["obj", "broken"])),
        (
            "{ obj { a @skip(if: true) } obj { broken } }",
            json!({ "obj": null }),
            json!(["obj", "broken"]),
        ),
        ("{ required { broken } }", Value::Null, json!(["required", "broken"])),
    ] {
        let response = execute(query).await;
        assert_eq!(response["data"], data, "{query}: {response}");
        assert_eq!(response["errors"].as_array().unwrap().len(), 1, "{query}: {response}");
        assert_eq!(response["errors"][0]["path"], path, "{query}: {response}");
    }
}

/// The engine drops a field whose variable is missing. Its parent selected a field, so it is not empty.
#[tokio::test]
async fn an_object_that_lost_its_only_field_to_an_error_stays_null() {
    for (query, data) in [
        ("query($x: Int!) { ping(x: $x) }", Value::Null),
        ("query($x: Int!) { obj { child(x: $x) { a } } }", json!({ "obj": null })),
        (
            "query($x: Int!) { obj { ... on Obj { child(x: $x) { a } } } }",
            json!({ "obj": null }),
        ),
    ] {
        let response = execute(query).await;
        assert_eq!(response["data"], data, "{query}: {response}");
        assert_eq!(response["errors"].as_array().unwrap().len(), 1, "{query}: {response}");
    }
}

#[tokio::test]
async fn variables_decide_per_request() {
    let query = "query($skip: Boolean!) { obj { a @skip(if: $skip) } }";
    for (skip, data) in [(true, json!({ "obj": {} })), (false, json!({ "obj": { "a": 1 } }))] {
        let request = Request::new(query).variables(Variables::from_json(json!({ "skip": skip })));
        assert_eq!(execute(request).await, json!({ "data": data }));
    }
}

#[cfg(all(feature = "laravel", feature = "search"))]
#[laravel::test]
async fn models_without_a_selected_field_are_empty() {
    use laravel_lighthouse::MakesGraphQLRequests;

    let app = common::app().await;
    for (query, data) in [
        (
            "{ searchAll { ... on Post { id } } searchAll { ... on User { name } } }",
            json!({ "searchAll": [{ "id": "9" }, { "name": "Found user" }] }),
        ),
        (
            "{ searchAll { ... on Post { id } } }",
            json!({ "searchAll": [{ "id": "9" }, {}] }),
        ),
        (
            "{ user(id: 1) { id @skip(if: true) } user(id: 1) { name } }",
            json!({ "user": { "name": "Taylor" } }),
        ),
        ("{ user(id: 1) { id @skip(if: true) } }", json!({ "user": {} })),
        ("{ user(id: 999) { id @skip(if: true) } }", json!({ "user": null })),
    ] {
        let body = app.graphql(query).await.json();
        assert_eq!(body, json!({ "data": data }), "{query}");
    }
}
