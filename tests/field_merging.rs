//! Fields that share a response key must be mergeable, as the "Field Selection Merging" rule of the GraphQL
//! specification asks for. A request that breaks the rule fails before any resolver runs.

use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, GraphQL, Lighthouse, Mutation, MutationOutput, Request, ResponseError, Result, Row, Variables,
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
    ping(x: Int, in: In): Int @field(resolver: "One")
    pong: Int @field(resolver: "One")
    obj: Obj @field(resolver: "Obj")
    pets: [Pet!]! @field(resolver: "Pets")
    animals: [Animal!]! @field(resolver: "Pets")
}
type Mutation {
    save(x: Int): Int @field(resolver: "One")
    other: Int @field(resolver: "One")
    make: Obj @field(resolver: "Obj")
}
input In { a: Int b: Int }
type Obj {
    a: Int
    b: Int
    child(x: Int): Obj @field(resolver: "Obj")
}
interface Animal { name(x: Int): String owner: Obj friend: Animal }
type Dog implements Animal {
    name(x: Int): String
    owner: Obj
    friend: Animal
    bark: String
    age: Int
    tag: String!
    tags: [String]
    size: Size
    home: Obj
    homes: [Obj]
}
type Cat implements Animal {
    name(x: Int): String
    owner: Obj
    friend: Animal
    meow: String
    lives: Int
    size: Size
    mood: Mood
    basket: Basket
}
type Basket { a: String c: Int }
enum Size { BIG }
enum Mood { BIG }
union Pet = Dog | Cat
"#;

/// The response and the fields whose resolver ran.
async fn execute(request: impl Into<Request>) -> (Value, Vec<String>) {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let resolver = |result: fn() -> Value| {
        let calls = Arc::clone(&calls);
        move |info: laravel_lighthouse::ResolveInfo| {
            calls.lock().unwrap().push(info.field_name().to_owned());
            async move { Ok(result()) }
        }
    };
    let lighthouse = Lighthouse::new()
        .schema_sdl(SDL)
        .resolver("One", resolver(|| json!(1)))
        .resolver("Obj", resolver(|| json!({ "a": 1, "b": 2 })))
        .resolver(
            "Pets",
            resolver(|| {
                json!([
                    { "__typename": "Dog", "name": "Rex", "bark": "Woof", "age": 3, "size": "BIG", "home": { "a": 1 } },
                    { "__typename": "Cat", "name": "Tom", "meow": "Miau", "lives": 9, "size": "BIG", "basket": { "c": 2 } },
                ])
            }),
        );
    let response = GraphQL::build(lighthouse)
        .unwrap()
        .execute_json(request, Context::new(Arc::new(NoData)))
        .await;
    let fields = calls.lock().unwrap().clone();
    (response, fields)
}

/// The message of the only error of a request that no resolver ran for.
async fn rejection(request: impl Into<Request>) -> String {
    let request = request.into();
    let (response, fields) = execute(request.clone()).await;
    let query = &request.query;
    assert!(fields.is_empty(), "{query}: {fields:?} {response}");
    assert_eq!(response["data"], Value::Null, "{query}: {response}");
    let errors = response["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{query}: {response}");
    assert_eq!(
        errors[0]["locations"].as_array().unwrap().len(),
        2,
        "{query}: {response}"
    );
    assert!(errors[0].get("path").is_none(), "{query}: {response}");
    errors[0]["message"].as_str().unwrap().to_owned()
}

async fn assert_rejected(query: &str, reason: &str) {
    let message = rejection(query).await;
    assert!(message.contains(reason), "{query}: {message}");
}

async fn assert_data(query: &str, data: Value) {
    let (response, _) = execute(query).await;
    assert_eq!(response, json!({ "data": data }), "{query}");
}

const ARGUMENTS: &str = "because they have differing arguments";
const FIELDS: &str = "are different fields";
const TYPES: &str = "because they return conflicting types";

#[tokio::test]
async fn the_error_has_the_form_of_the_engines_own() {
    for (caught, missed) in [
        (
            "mutation { save           save(x: 2) }",
            "mutation { save ... on Mutation { save(x: 2) } }",
        ),
        (
            "mutation { a: save a: other }",
            "mutation { a: save ... on Mutation { a: other } }",
        ),
    ] {
        assert_eq!(rejection(caught).await, rejection(missed).await, "{missed}");
    }

    let (response, _) = execute("mutation {\n  save(x: 1)\n  ... on Mutation { save(x: 2) }\n}").await;
    assert_eq!(
        response,
        json!({
            "data": null,
            "errors": [{
                "message": "Fields \"save\" conflict because they have differing arguments. Use different aliases on \
                            the fields to fetch both if this was intentional.",
                "locations": [{ "line": 2, "column": 3 }, { "line": 3, "column": 21 }],
            }],
        })
    );
}

#[tokio::test]
async fn a_field_conflicts_with_one_inside_a_fragment() {
    for query in [
        "mutation { save(x: 1) ... on Mutation { save(x: 2) } }",
        "mutation { ... on Mutation { save(x: 2) } save(x: 1) }",
        "mutation { save(x: 1) ... { save(x: 2) } }",
        "mutation { save(x: 1) ...F } fragment F on Mutation { save(x: 2) }",
        "mutation { ...F ...G } fragment F on Mutation { save(x: 1) } fragment G on Mutation { ... { save(x: 2) } }",
        "mutation { other save ... on Mutation { save(x: 2) } }",
        "mutation { r: save(x: 1) ... on Mutation { r: save(x: 2) } }",
        "{ ping(x: 1) ... on Query { ping(x: 2) } }",
        "{ ping(in: { a: 1 }) ... on Query { ping(in: { a: 1, b: 2 }) } }",
    ] {
        assert_rejected(query, ARGUMENTS).await;
    }
    for query in [
        "mutation { a: save ... on Mutation { a: other } }",
        "mutation { other: save ... on Mutation { other } }",
        "{ a: ping ...F } fragment F on Query { a: pong }",
    ] {
        assert_rejected(query, FIELDS).await;
    }
}

#[tokio::test]
async fn sub_selections_of_merged_fields_conflict() {
    for query in [
        "{ obj { v: a } obj { v: b } }",
        "mutation { make { v: a } make { v: b } }",
        "{ obj { v: a } ... on Query { obj { ...F } } } fragment F on Obj { v: b }",
        "{ obj { child { child { v: a } } } obj { child { child { v: b } } } }",
        "{ r: obj { child { v: a } child { v: b } } }",
    ] {
        assert_rejected(query, FIELDS).await;
    }
    for query in [
        "{ obj { child(x: 1) { a } } obj { child(x: 2) { a } } }",
        "{ obj { child { child(x: 1) { a } } } obj { child { child { b } } } }",
        // The third occurrence conflicts with the second one.
        "{ obj { a } obj { child(x: 1) { a } } obj { child(x: 2) { a } } }",
    ] {
        assert_rejected(query, ARGUMENTS).await;
    }
}

#[tokio::test]
async fn variables_are_compared_by_name() {
    let request = |query: &str| Request::new(query).variables(Variables::from_json(json!({ "a": 1, "b": 1 })));
    for query in [
        "query($a: Int, $b: Int) { ping(x: $a) ... on Query { ping(x: $b) } }",
        "query($a: Int) { ping(x: $a) ... on Query { ping(x: 1) } }",
    ] {
        assert!(rejection(request(query)).await.contains(ARGUMENTS), "{query}");
    }
    let (response, fields) = execute(request(
        "query($a: Int, $b: Int) { ping(x: $a) ... on Query { ping(x: $a) } other: ping(x: $b) }",
    ))
    .await;
    assert_eq!(response, json!({ "data": { "ping": 1, "other": 1 } }));
    assert_eq!(fields, ["ping", "ping"]);
}

/// The rule looks at the document alone, so `@skip` and `@include` do not hide a conflict.
#[tokio::test]
async fn skipped_fields_still_conflict() {
    assert_rejected(
        "mutation { save(x: 1) @skip(if: true) ... on Mutation { save(x: 2) } }",
        ARGUMENTS,
    )
    .await;
}

#[tokio::test]
async fn different_objects_may_use_one_key_for_different_fields_of_the_same_shape() {
    for field in ["pets", "animals"] {
        for (dog, cat, values) in [
            ("v: bark", "v: meow", json!(["Woof", "Miau"])),
            ("v: age", "v: lives", json!([3, 9])),
            ("v: name(x: 1)", "v: name(x: 2)", json!(["Rex", "Tom"])),
            ("v: size", "v: size", json!(["BIG", "BIG"])),
            ("v: home { a }", "v: basket { c }", json!([{ "a": 1 }, { "c": 2 }])),
        ] {
            assert_data(
                &format!("{{ {field} {{ ... on Dog {{ {dog} }} ... on Cat {{ {cat} }} }} }}"),
                json!({ field: [{ "v": values[0] }, { "v": values[1] }] }),
            )
            .await;
        }
    }
}

#[tokio::test]
async fn different_objects_may_not_use_one_key_for_different_shapes() {
    for (dog, cat) in [
        ("v: bark", "v: lives"),
        ("v: tag", "v: meow"),
        ("v: tags", "v: meow"),
        ("v: size", "v: mood"),
        ("v: home { a }", "v: meow"),
        ("v: homes { a }", "v: basket { c }"),
        ("v: __typename", "v: meow"),
        // Int and String, one level down.
        ("v: home { a }", "v: basket { a }"),
    ] {
        for query in [
            format!("{{ pets {{ ... on Dog {{ {dog} }} ... on Cat {{ {cat} }} }} }}"),
            format!("{{ animals {{ ... on Dog {{ {dog} }} }} animals {{ ... on Cat {{ {cat} }} }} }}"),
        ] {
            assert_rejected(&query, TYPES).await;
        }
    }
    let message = rejection("{ pets { ... on Dog { v: tag } ... on Cat { v: meow } } }").await;
    assert_eq!(
        message,
        "Fields \"v\" conflict because they return conflicting types \"String!\" and \"String\". Use different aliases \
         on the fields to fetch both if this was intentional."
    );
}

/// A field of an interface applies to every object that implements it.
#[tokio::test]
async fn interface_fields_conflict_with_the_fields_of_an_object() {
    assert_rejected("{ animals { v: name ... on Dog { v: bark } } }", FIELDS).await;
    assert_rejected("{ animals { name(x: 1) ... on Dog { name(x: 2) } } }", ARGUMENTS).await;
    assert_rejected("{ pets { ... on Animal { v: name } ... on Cat { v: meow } } }", FIELDS).await;
    assert_rejected(
        "{ animals { ... on Dog { owner { v: a } } ... on Cat { owner { v: b } } owner { v: a } } }",
        FIELDS,
    )
    .await;
    assert_data(
        "{ animals { name ... on Dog { name } ... on Cat { name } } }",
        json!({ "animals": [{ "name": "Rex" }, { "name": "Tom" }] }),
    )
    .await;
}

#[tokio::test]
async fn introspection_fields_follow_the_rule() {
    assert_rejected(
        "{ __schema { v: queryType { name } } __schema { v: mutationType { name } } }",
        FIELDS,
    )
    .await;
    assert_rejected(
        r#"{ __type(name: "Dog") { name } ... on Query { __type(name: "Cat") { name } } }"#,
        ARGUMENTS,
    )
    .await;
    assert_data(
        r#"{ __typename __type(name: "Dog") { name } ... on Query { __typename __type(name: "Dog") { kind } } }"#,
        json!({ "__typename": "Query", "__type": { "name": "Dog", "kind": "OBJECT" } }),
    )
    .await;
}

#[tokio::test]
async fn each_operation_must_merge_even_when_another_is_selected() {
    let query = "query A { obj { v: a } obj { v: b } } query B { ping ... on Query { ping } }";
    for selected in ["A", "B"] {
        assert!(
            rejection(Request::new(query).operation_name(selected))
                .await
                .contains(FIELDS)
        );
    }

    // The same key belongs to a different group in each operation. Only the selected operation needs variable values.
    let valid = "mutation A { v: save } query B($x: Int!) { v: ping(x: $x) v: ping(x: $x) }";
    let (response, fields) = execute(Request::new(valid).operation_name("A")).await;
    assert_eq!(response, json!({ "data": { "v": 1 } }));
    assert_eq!(fields, ["save"]);
}

#[tokio::test]
async fn conflicts_in_both_operations_are_reported_in_source_order() {
    let query = "mutation Change { make { x: a } make { x: b } } query Other { obj { y: a } obj { y: b } }";
    for selected in ["Change", "Other"] {
        let (response, fields) = execute(Request::new(query).operation_name(selected)).await;
        assert!(fields.is_empty(), "{fields:?}");
        let errors = response["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 2, "{response}");
        for (error, key) in errors.iter().zip(["x", "y"]) {
            let message = error["message"].as_str().unwrap();
            assert!(message.starts_with(&format!(r#"Fields "{key}" conflict"#)), "{message}");
        }
    }

    let shared = "query A { ...F } query B { ...F } fragment F on Query { obj { x: a } obj { x: b } }";
    assert!(
        rejection(Request::new(shared).operation_name("A"))
            .await
            .contains(FIELDS)
    );
}

/// The engine's own errors come first. The check never sees a fragment that spreads itself or an unknown name.
#[tokio::test]
async fn invalid_documents_are_reported_by_the_engine() {
    for query in [
        "{ obj { ...F } obj { ...F } } fragment F on Obj { child { ...F } }",
        "{ obj { v: a } obj { v: nope } }",
        "{ obj { v: a } obj { ...Missing } }",
        "{ obj { v: a } obj { ... on Missing { v: b } } }",
    ] {
        let (response, fields) = execute(query).await;
        assert!(fields.is_empty(), "{query}: {fields:?}");
        let errors = response["errors"].as_array().unwrap();
        assert!(
            errors
                .iter()
                .all(|error| !error["message"].as_str().unwrap().contains("conflict")),
            "{query}: {response}"
        );
    }
}

/// Merging the fields of an interface into those of each object would double the selection sets on every level.
#[tokio::test]
async fn nested_overlaps_do_not_multiply() {
    let mut chain = "name".to_owned();
    let mut set = "name".to_owned();
    for _ in 0..25 {
        chain = format!("friend {{ {chain} }}");
        set = format!("... on Dog {{ {chain} }} ... on Cat {{ {chain} }} friend {{ {set} }}");
    }
    let started = std::time::Instant::now();
    let (response, _) = execute(format!("{{ animals {{ {set} }} }}")).await;
    assert_eq!(
        response,
        json!({ "data": { "animals": [{ "friend": null }, { "friend": null }] } })
    );
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

/// Every level selects the next one four times, so ten short fragments need more than a million visits.
#[tokio::test]
async fn fragment_expansion_is_bounded_before_engine_validation() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let validations = Arc::new(AtomicUsize::new(0));
    let resolvers = Arc::new(AtomicUsize::new(0));
    let validation_count = Arc::clone(&validations);
    let resolver_count = Arc::clone(&resolvers);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                scalar Counted @scalar(class: "Counted")
                type Query {
                    ping(value: Counted): Int @field(resolver: "Ping")
                    obj: Obj @field(resolver: "Obj")
                }
                type Obj { a: Int child: Obj }
                "#,
            )
            .scalar("Counted", move |value| {
                validation_count.fetch_add(1, Ordering::SeqCst);
                value.as_str().is_some()
            })
            .resolver("Ping", move |_| {
                resolver_count.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!(42)) }
            })
            .resolver("Obj", |_| async {
                panic!("oversized documents must not run resolvers")
            }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));

    let mut fragments = "fragment F9 on Obj { a }".to_owned();
    for level in 0..9 {
        let next = level + 1;
        let fields = ["a", "b", "c", "d"]
            .map(|key| format!("{key}: child {{ ...F{next} }}"))
            .join(" ");
        fragments += &format!(" fragment F{level} on Obj {{ {fields} }}");
    }
    let selected = format!(r#"query B {{ ping(value: "ok") obj {{ ...F0 ...F0 }} }} {fragments}"#);
    let unselected = format!("query A {{ ping }} {selected}");
    // Validation also visits each definition independently of the operations that use it.
    let unused = format!(r#"query A {{ ping(value: "ok") }} {fragments}"#);
    let expected = vec![ResponseError::new("Fragment expansion limit exceeded.")];

    for (query, name) in [(&selected, "B"), (&unselected, "A"), (&unused, "A")] {
        let request = Request::new(query).operation_name(name);
        let errors = graphql.validate_request(request.clone()).await.unwrap_err();
        assert_eq!(validations.load(Ordering::SeqCst), 0);
        assert_eq!(errors, expected);
        assert_eq!(
            graphql.prepare(request.clone(), context.clone()).await.err().unwrap(),
            expected
        );
        assert_eq!(graphql.execute(request, context.clone()).await.errors, expected);
        assert!(graphql.cache_control(query, Some(name)).is_none());
    }
    for request in [
        Request::new(&unselected),
        Request::new(&unselected).operation_name("missing"),
    ] {
        assert_eq!(graphql.validate_request(request).await.unwrap_err(), expected);
    }
    assert_eq!(validations.load(Ordering::SeqCst), 0);
    assert_eq!(resolvers.load(Ordering::SeqCst), 0);

    let control = r#"{ ...Ping } fragment Ping on Query { ping(value: "ok") }"#;
    assert!(graphql.cache_control(control, None).is_some());
    assert_eq!(graphql.execute(control, context).await.data, json!({ "ping": 42 }));
    assert_eq!(validations.load(Ordering::SeqCst), 1);
    assert_eq!(resolvers.load(Ordering::SeqCst), 1);
}

/// No single operation is too large here, only all of them together.
#[tokio::test]
async fn all_operations_share_one_merging_limit() {
    let fields: String = (0..1000).map(|index| format!(" f{index}: a")).collect();
    let document = |count: usize| {
        let operations: String = (0..count)
            .map(|index| format!(" query Q{index} {{ obj {{ ...F ...F }} }}"))
            .collect();
        format!("query A {{ ping }}{operations} fragment F on Obj {{{fields} }}")
    };
    let (response, _) = execute(Request::new(document(10)).operation_name("A")).await;
    assert_eq!(response, json!({ "data": { "ping": 1 } }));
    let (response, fields) = execute(Request::new(document(200)).operation_name("A")).await;
    assert!(fields.is_empty(), "{fields:?}");
    assert_eq!(
        response["errors"],
        json!([{ "message": "Field merging validation limit exceeded." }])
    );
}

#[cfg(all(feature = "laravel", feature = "search"))]
#[laravel::test]
async fn a_conflicting_mutation_writes_nothing() {
    use laravel::db;
    use laravel_lighthouse::MakesGraphQLRequests;

    let app = common::app().await;
    let user = common::user(&app, 1).await;
    let rows = async || app.scope(async || db::table("posts").count().await).await.unwrap();
    let before = rows().await;

    for query in [
        r#"mutation { createPost(title: "A") { id } ... on Mutation { createPost(title: "B") { id } } }"#,
        r#"mutation { createPost(title: "A") { v: id } createPost(title: "A") { v: title } }"#,
        r#"mutation { p: createPost(title: "A") { id } ...F } fragment F on Mutation { p: forceDeletePost(id: 1) { id } }"#,
    ] {
        let body = app.graphql(query).acting_as(&user).await.json();
        assert_eq!(body["errors"].as_array().unwrap().len(), 1, "{query}: {body}");
        assert!(
            body["errors"][0]["message"].as_str().unwrap().contains("conflict"),
            "{query}: {body}"
        );
        assert_eq!(rows().await, before, "{query}");
    }
}
