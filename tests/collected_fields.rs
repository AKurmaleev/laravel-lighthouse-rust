//! Active fields run in collection order, with their selected children completed before the next mutation field.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use futures_util::future::BoxFuture;
use laravel_lighthouse::lifecycle::ExecutionHooks;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, Error, GraphQL, Lighthouse, Location, Mutation, MutationOutput, Request, Result, Row,
};
use serde_json::{Value, json};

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
type Query { unused: Int }
type Mutation {
    save: Int @field(resolver: "Save")
    touch: Box @field(resolver: "Touch")
}
type Box {
    a: Int @field(resolver: "Child")
    b: Int @field(resolver: "Child")
}
"#;

#[tokio::test]
async fn skipped_fragment_does_not_change_the_first_active_mutation_field() {
    for (skip, expected, events) in [
        (
            true,
            json!({ "save": 1, "touch": { "a": 1 } }),
            vec!["save", "touch", "child"],
        ),
        (
            false,
            json!({ "touch": { "a": 1, "b": 1 }, "save": 4 }),
            vec!["touch", "child", "child", "save"],
        ),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let resolver = |name: &'static str, result: fn(usize) -> Value| {
            let calls = Arc::clone(&calls);
            move |_: laravel_lighthouse::ResolveInfo| {
                let index = {
                    let mut events = calls.lock().unwrap();
                    events.push(name);
                    events.len()
                };
                async move { Ok(result(index)) }
            }
        };
        let graphql = GraphQL::build(
            Lighthouse::new()
                .schema_sdl(SDL)
                .resolver("Save", resolver("save", |call| json!(call)))
                .resolver("Touch", resolver("touch", |_| json!({ "a": 1 })))
                .resolver("Child", resolver("child", |_| json!(1))),
        )
        .unwrap();

        let response = graphql
            .execute_json(
                laravel_lighthouse::Request::new(
                    "mutation Run($off: Boolean!) { ...Parts @skip(if: $off) save touch { a } } \
                     fragment Parts on Mutation { touch { b } }",
                )
                .variables(laravel_lighthouse::Variables::from_json(json!({ "off": skip }))),
                Context::new(Arc::new(NoData)),
            )
            .await;

        assert_eq!(*calls.lock().unwrap(), events, "skip={skip}");
        assert_eq!(response, json!({ "data": expected }), "skip={skip}");
    }
}

#[tokio::test]
async fn resolver_sees_merged_children_alias_locations_and_concrete_parent_types() {
    let observed = Arc::new(Mutex::new(None));
    let resolver_observed = Arc::clone(&observed);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { pets: [Pet!]! @field(resolver: "Pets") }
                union Pet = Cat | Dog
                type Cat { meow: String }
                type Dog { bark: String }
                "#,
            )
            .resolver("Pets", move |info| {
                let selection = info.selection();
                let children = selection
                    .selection_set()
                    .iter()
                    .map(|child| {
                        (
                            child.parent_type().to_owned(),
                            child.name().to_owned(),
                            child.alias().map(str::to_owned),
                            child.locations().len(),
                        )
                    })
                    .collect::<Vec<_>>();
                *resolver_observed.lock().unwrap() = Some((
                    selection.name().to_owned(),
                    selection.response_key().to_owned(),
                    selection.locations().to_vec(),
                    children,
                ));
                async {
                    Ok(json!([
                        { "__typename": "Cat", "meow": "mew" },
                        { "__typename": "Dog", "bark": "woof" }
                    ]))
                }
            })
            .field_middleware(|info, next| Box::pin(async move { next.run(info).await })),
    )
    .unwrap();

    let result = graphql
        .execute_json(
            "{ creatures: pets { ... on Cat { sound: meow } } creatures: pets { ... on Cat { sound: meow } ... on Dog { bark } } }",
            Context::new(Arc::new(NoData)),
        )
        .await;
    assert_eq!(
        result,
        json!({ "data": { "creatures": [{ "sound": "mew" }, { "bark": "woof" }] } })
    );

    let (name, response_key, locations, children) = observed.lock().unwrap().take().unwrap();
    assert_eq!(name, "pets");
    assert_eq!(response_key, "creatures");
    assert_eq!(locations.len(), 2);
    assert_eq!(
        children,
        vec![
            ("Cat".to_owned(), "meow".to_owned(), Some("sound".to_owned()), 2),
            ("Dog".to_owned(), "bark".to_owned(), None, 1),
        ]
    );
}

#[tokio::test]
async fn wide_selections_keep_aliases_separate_at_the_root_and_on_each_concrete_type() {
    let aliases = |field: &str| {
        (0..32)
            .map(|index| format!("s{index}: {field}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let query = format!(
        "{{ {} pets {{ ... on Cat {{ {} }} ... on Dog {{ {} }} }} }}",
        aliases("label"),
        aliases("meow"),
        aliases("bark")
    );
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { label: String @field(resolver: "Field") pets: [Pet!]! @field(resolver: "Pets") }
                union Pet = Cat | Dog
                type Cat { meow: String @field(resolver: "Field") }
                type Dog { bark: String @field(resolver: "Field") }
                "#,
            )
            .resolver("Pets", |info| async move {
                assert_eq!(info.selection().selection_set().len(), 64);
                Ok(json!([{ "__typename": "Cat" }, { "__typename": "Dog" }]))
            })
            .resolver("Field", |info| async move {
                Ok(json!(format!(
                    "{}:{}:{}",
                    info.parent_type(),
                    info.field_name(),
                    info.response_key()
                )))
            }),
    )
    .unwrap();

    let response = graphql.execute(query, Context::new(Arc::new(NoData))).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    let data = response.data;
    for (object, parent, field) in [
        (&data, "Query", "label"),
        (&data["pets"][0], "Cat", "meow"),
        (&data["pets"][1], "Dog", "bark"),
    ] {
        for index in 0..32 {
            let key = format!("s{index}");
            assert_eq!(object[&key], format!("{parent}:{field}:{key}"));
        }
    }
}

#[tokio::test]
async fn middleware_cannot_replace_the_planned_selection_by_forwarding_other_info() {
    let first = Arc::new(Mutex::new(None::<laravel_lighthouse::ResolveInfo>));
    let middleware_first = Arc::clone(&first);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let resolver_seen = Arc::clone(&seen);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"type Query {
                    alpha: String @field(resolver: "Echo")
                    beta: String @field(resolver: "Echo")
                }"#,
            )
            .resolver("Echo", move |info| {
                assert_eq!(json!(info.path()), json!([info.response_key()]));
                resolver_seen.lock().unwrap().push(info.response_key().to_owned());
                async move { Ok(json!(info.response_key())) }
            })
            .field_middleware(move |info, next| {
                let forwarded = {
                    let mut first = middleware_first.lock().unwrap();
                    first.get_or_insert_with(|| info.clone()).clone()
                };
                Box::pin(async move { next.run(forwarded).await })
            })
            .field_middleware(|info, next| {
                assert_eq!(json!(info.path()), json!([info.response_key()]));
                let key = info.response_key().to_owned();
                Box::pin(async move {
                    let result = next.run(info).await?;
                    assert_eq!(result, key);
                    Ok(result)
                })
            }),
    )
    .unwrap();

    assert_eq!(
        graphql
            .execute_json("{ alpha beta }", Context::new(Arc::new(NoData)).with_resolver_paths())
            .await,
        json!({ "data": { "alpha": "alpha", "beta": "beta" } })
    );
    assert_eq!(*seen.lock().unwrap(), vec!["alpha", "beta"]);
}

fn location_of(source: &str, needle: &str, occurrence: usize) -> Location {
    let offset = source.match_indices(needle).nth(occurrence).unwrap().0;
    let before = &source[..offset];
    Location {
        line: before.bytes().filter(|byte| *byte == b'\n').count() + 1,
        column: before.rsplit('\n').next().unwrap().chars().count() + 1,
    }
}

#[tokio::test]
async fn prepared_execution_reuses_strict_validation_for_plain_and_repeated_fields() {
    let validations = Arc::new(AtomicUsize::new(0));
    let resolvers = Arc::new(AtomicUsize::new(0));
    let validation_count = Arc::clone(&validations);
    let resolver_count = Arc::clone(&resolvers);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                scalar Counted @scalar(class: "Counted")
                type Query { ping(value: Counted): Int @field(resolver: "Ping") }
                "#,
            )
            .scalar("Counted", move |value| {
                validation_count.fetch_add(1, Ordering::SeqCst);
                value.as_str().is_some_and(|text| text != "bad")
            })
            .resolver("Ping", move |_| {
                resolver_count.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!(42)) }
            }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));

    let prepared = graphql
        .prepare(Request::new("{ ping(value: \"ok\") }"), context.clone())
        .await
        .unwrap();
    assert_eq!(validations.load(Ordering::SeqCst), 1);
    assert_eq!(resolvers.load(Ordering::SeqCst), 0);
    assert_eq!(prepared.execute().await.data, json!({ "ping": 42 }));
    assert_eq!(validations.load(Ordering::SeqCst), 1);
    assert_eq!(resolvers.load(Ordering::SeqCst), 1);

    let response = graphql
        .execute(
            Request::new("{ ping(value: \"ok\") ping(value: \"ok\") }"),
            context.clone(),
        )
        .await;
    assert!(response.errors.is_empty());
    assert_eq!(validations.load(Ordering::SeqCst), 3);
    assert_eq!(resolvers.load(Ordering::SeqCst), 2);

    let errors = match graphql
        .prepare(Request::new("{ ping(value: \"bad\") }"), context.clone())
        .await
    {
        Ok(_) => panic!("invalid scalar input should fail validation"),
        Err(errors) => errors,
    };
    assert!(!errors.is_empty());
    assert_eq!(validations.load(Ordering::SeqCst), 4);
    assert_eq!(resolvers.load(Ordering::SeqCst), 2);

    let response = graphql
        .execute(Request::new("{ ping(value: \"bad\") }"), context.clone())
        .await;
    assert!(!response.errors.is_empty());
    assert_eq!(validations.load(Ordering::SeqCst), 5);
    assert_eq!(resolvers.load(Ordering::SeqCst), 2);

    let prepared = graphql
        .prepare(
            Request::new(
                r#"query A($v: Boolean!) { ...Shared @include(if: $v) }
                   query B($v: Counted!) { ...F ...Shared }
                   fragment Shared on Query { extra: ping(value: "ok") }
                   fragment F on Query { ping(value: $v) }"#,
            )
            .operation_name("A")
            .variables(laravel_lighthouse::Variables::from_json(json!({ "v": true }))),
            context,
        )
        .await
        .unwrap();
    assert_eq!(validations.load(Ordering::SeqCst), 6);
    assert_eq!(resolvers.load(Ordering::SeqCst), 2);
    assert_eq!(prepared.execute().await.data, json!({ "extra": 42 }));
    assert_eq!(validations.load(Ordering::SeqCst), 6);
    assert_eq!(resolvers.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn concurrent_prepared_requests_keep_their_own_context_and_active_children() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { profile: Profile! @field(resolver: "Profile") }
                type Profile { value: String! @field(resolver: "Value") }
                "#,
            )
            .resolver("Profile", |info| async move {
                tokio::task::yield_now().await;
                let [child] = info.selection().selection_set() else {
                    panic!("expected exactly one active child");
                };
                Ok(json!({ "key": child.response_key() }))
            })
            .resolver("Value", |info| async move {
                assert_eq!(info.root.as_ref().unwrap()["key"], info.response_key());
                Ok(json!(info.context.ip()))
            }),
    )
    .unwrap();
    let prepare = |first, ip: &str| {
        let request = Request::new(
            "query Pick($first: Boolean!) {
                profile { first: value @include(if: $first) }
                profile { ...__Collected0 @skip(if: $first) }
             }
             fragment __Collected0 on Profile { second: value }",
        )
        .variables(laravel_lighthouse::Variables::from_json(json!({ "first": first })));
        graphql.prepare(request, Context::new(Arc::new(NoData)).with_ip(ip))
    };
    let first = prepare(true, "192.0.2.1").await.unwrap();
    let second = prepare(false, "192.0.2.2").await.unwrap();
    let (a, b) = tokio::join!(first.execute(), second.execute());
    assert_eq!(a.data, json!({ "profile": { "first": "192.0.2.1" } }));
    assert_eq!(b.data, json!({ "profile": { "second": "192.0.2.2" } }));
}

#[tokio::test]
async fn prepared_lifecycle_starts_only_on_execute_and_runs_once() {
    let starts = Arc::new(AtomicUsize::new(0));
    let ends = Arc::new(AtomicUsize::new(0));
    let resolvers = Arc::new(AtomicUsize::new(0));
    let start_count = Arc::clone(&starts);
    let end_count = Arc::clone(&ends);
    let resolver_count = Arc::clone(&resolvers);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl("type Query { ping: Int @field(resolver: \"Ping\") }")
            .resolver("Ping", move |_| {
                resolver_count.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!(42)) }
            })
            .lifecycle(move || {
                let start_count = Arc::clone(&start_count);
                let end_count = Arc::clone(&end_count);
                ExecutionHooks::new()
                    .start_execution(move |_| {
                        start_count.fetch_add(1, Ordering::SeqCst);
                        Box::pin(async { Ok(()) })
                    })
                    .end_execution(move |_| {
                        end_count.fetch_add(1, Ordering::SeqCst);
                        Box::pin(async { Ok(()) })
                    })
            }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));

    drop(
        graphql
            .prepare(Request::new("{ ping }"), context.clone())
            .await
            .unwrap(),
    );
    assert_eq!(resolvers.load(Ordering::SeqCst), 0);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(ends.load(Ordering::SeqCst), 0);

    assert!(
        graphql
            .prepare(Request::new("{ missing }"), context.clone())
            .await
            .is_err()
    );
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(ends.load(Ordering::SeqCst), 0);

    let prepared = graphql
        .prepare(Request::new("{ ping }"), context.clone())
        .await
        .unwrap();
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(ends.load(Ordering::SeqCst), 0);
    assert_eq!(prepared.execute().await.data, json!({ "ping": 42 }));
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(ends.load(Ordering::SeqCst), 1);
    assert_eq!(resolvers.load(Ordering::SeqCst), 1);

    let response = graphql.execute(Request::new("{ ping }"), context).await;
    assert_eq!(response.data, json!({ "ping": 42 }));
    assert_eq!(starts.load(Ordering::SeqCst), 2);
    assert_eq!(ends.load(Ordering::SeqCst), 2);
    assert_eq!(resolvers.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn common_child_type_keeps_each_parent_path_locations_and_active_named_spread() {
    let query = r#"{
      pets {
        ... on Cat {
          child {
            ...Shared @skip(if: true)
            value
            ...Shared @include(if: true)
          }
        }
        ... on Dog {
          child {
            ...Shared @skip(if: true)
            value
            ...Shared @include(if: true)
          }
        }
      }
    }
    fragment Shared on Shared { value }
    "#;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let resolver_seen = Arc::clone(&seen);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { pets: [Pet!]! @field(resolver: "Pets") }
                union Pet = Cat | Dog
                type Cat { child: Shared @field(resolver: "Child") }
                type Dog { child: Shared @field(resolver: "Child") }
                type Shared { value: String @field(resolver: "Value") }
                "#,
            )
            .resolver("Pets", |_| async {
                Ok(json!([
                    { "__typename": "Cat" },
                    { "__typename": "Dog" }
                ]))
            })
            .resolver("Child", move |info| {
                let selection = info.selection();
                let child = selection.selection_set().first().unwrap();
                resolver_seen.lock().unwrap().push((
                    selection.parent_type().to_owned(),
                    selection.locations().to_vec(),
                    child.name().to_owned(),
                    child.locations().to_vec(),
                    selection.selection_set().len(),
                ));
                async { Ok(json!({ "value": "shared" })) }
            })
            .resolver("Value", |_| async { Err(Error::client("value failed")) }),
    )
    .unwrap();

    let result = graphql.execute_json(query, Context::new(Arc::new(NoData))).await;
    assert_eq!(
        result["data"],
        json!({
            "pets": [
                { "child": { "value": null } },
                { "child": { "value": null } }
            ]
        })
    );
    let errors = result["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    let common = location_of(query, "value }", 0);
    let observed = seen.lock().unwrap();
    assert_eq!(observed.len(), 2);
    for (index, parent) in ["Cat", "Dog"].into_iter().enumerate() {
        let active = vec![location_of(query, "value", index), common];
        let error = errors
            .iter()
            .find(|error| error["path"] == json!(["pets", index, "child", "value"]))
            .unwrap();
        assert_eq!(error["locations"], json!(active));
        assert!(observed.contains(&(
            parent.to_owned(),
            vec![location_of(query, "child {", index)],
            "value".to_owned(),
            active,
            1
        )));
    }
}

#[tokio::test]
async fn prepared_mutation_keeps_each_alias_arguments_and_rejects_conflicts_before_writing() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let writes = Arc::clone(&calls);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"type Query { unused: Int } type Mutation { write(id: Int!): Int! @field(resolver: "Write") }"#,
            )
            .resolver("Write", move |info| {
                let id = info.args["id"].clone();
                writes.lock().unwrap().push((
                    info.response_key().to_owned(),
                    id.clone(),
                    info.selection().locations().len(),
                ));
                async move { Ok(id) }
            }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));
    for missing in [
        "mutation M($must: Int!) { write(id: 1) later: write(id: $must) @skip(if: true) }",
        "mutation M($must: Int!) { write(id: 1) write(id: 1) ... on Mutation { later: write(id: $must) @skip(if: true) } }",
    ] {
        let errors = graphql.prepare(missing, context.clone()).await.err().unwrap();
        assert_eq!(errors, graphql.validate_request(missing).await.unwrap_err());
        assert_eq!(errors, graphql.execute(missing, context.clone()).await.errors);
        assert!(errors[0].message.contains("$must"));
        assert!(calls.lock().unwrap().is_empty());
    }
    for invalid in [
        Request::new("mutation { a: write(id: 1) ... on Mutation @skip(if: true) { a: write(id: 2) } }"),
        Request::new(
            "mutation Save { write(id: 1) }
             mutation Other($hide: Boolean!) { a: write(id: 2) ...Another @skip(if: $hide) }
             fragment Another on Mutation { a: write(id: 1) }",
        )
        .operation_name("Save"),
    ] {
        let errors = graphql.prepare(invalid.clone(), context.clone()).await.err().unwrap();
        assert_eq!(errors, graphql.validate_request(invalid.clone()).await.unwrap_err());
        assert_eq!(errors, graphql.execute(invalid.clone(), context.clone()).await.errors);
        assert_eq!(
            errors[0].locations,
            [
                location_of(&invalid.query, "a:", 0),
                location_of(&invalid.query, "a:", 1)
            ]
        );
        assert!(calls.lock().unwrap().is_empty());
    }

    let query = "mutation Save($id: Int) { write(id: 1)\n later: write(id: $id) }";
    let invalid = Request::new(query).variables(laravel_lighthouse::Variables::from_json(json!({ "id": 2 })));
    let errors = graphql.validate_request(invalid.clone()).await.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].locations,
        [location_of(query, "$id", 0), location_of(query, "$id", 1)]
    );
    assert_eq!(
        errors,
        graphql.prepare(invalid.clone(), context.clone()).await.err().unwrap()
    );
    assert_eq!(errors, graphql.execute(invalid, context.clone()).await.errors);
    assert!(calls.lock().unwrap().is_empty());

    let request = graphql
        .prepare("mutation { a: write(id: 1) a: write(id: 1) b: write(id: 2) }", context)
        .await
        .unwrap();
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(request.execute().await.data, json!({"a": 1, "b": 2}));
    assert_eq!(
        *calls.lock().unwrap(),
        vec![("a".to_owned(), json!(1), 2), ("b".to_owned(), json!(2), 1)]
    );
}

#[tokio::test]
async fn missing_or_null_required_variable_is_reported_once_before_either_alias_runs() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { box: Box @field(resolver: "Box") }
                type Box { value(n: Int!): Int }
            "#,
            )
            .resolver("Box", |_| async {
                panic!("no resolver may run before variable coercion")
            }),
    )
    .unwrap();
    let query = "query M($n: Int!) { ... on Query { a: box { value(n: $n) }\n b: box { value(n: $n) } } }";
    for variables in [json!({}), json!({ "n": null })] {
        let context = Context::new(Arc::new(NoData));
        let request = Request::new(query).variables(laravel_lighthouse::Variables::from_json(variables));
        let errors = graphql.validate_request(request.clone()).await.unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].message.contains("$n"));
        assert_eq!(errors[0].locations, [location_of(query, "$n:", 0)]);
        let prepared = graphql.prepare(request.clone(), context.clone()).await;
        assert_eq!(prepared.err().unwrap(), errors);
        assert_eq!(graphql.execute(request, context).await.errors, errors);
    }
}

#[tokio::test]
async fn every_missing_or_null_required_variable_is_reported_in_declaration_order() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(r#"type Query { sum(a: Int, b: Int, c: Int, d: Int): Int @field(resolver: "Sum") }"#)
            .resolver("Sum", |_| async {
                panic!("no resolver may run before variable coercion")
            }),
    )
    .unwrap();
    let query = "query A($a: Int!, $b: Int!, $c: Int! = 3, $d: Int!) { sum(a: $a, b: $b, c: $c, d: $d) }
        query B($other: Int!) { sum(a: $other) }";
    let request = Request::new(query)
        .operation_name("A")
        .variables(laravel_lighthouse::Variables::from_json(json!({ "b": null })));
    let errors = graphql.validate_request(request.clone()).await.unwrap_err();
    let messages: Vec<_> = errors.iter().map(|error| error.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            r#"Variable "$a" of required type "Int!" was not provided."#,
            r#"Variable "$b" of non-null type "Int!" must not be null."#,
            r#"Variable "$d" of required type "Int!" was not provided."#,
        ]
    );
    for (error, name) in errors.iter().zip(["$a", "$b", "$d"]) {
        assert_eq!(error.locations, [location_of(query, name, 0)]);
    }
    let context = Context::new(Arc::new(NoData));
    assert_eq!(graphql.execute(request, context).await.errors, errors);
}

#[tokio::test]
async fn document_errors_come_before_a_missing_or_null_variable() {
    let calls = Arc::new(AtomicUsize::new(0));
    let resolver_calls = Arc::clone(&calls);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(r#"type Query { find(id: ID): Int @field(resolver: "Find") other: Int }"#)
            .resolver("Find", move |_| {
                resolver_calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!(1)) }
            }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));
    for (sent, variable) in [
        (json!({}), r#"Variable "$id" of required type "ID!" was not provided."#),
        (
            json!({ "id": null }),
            r#"Variable "$id" of non-null type "ID!" must not be null."#,
        ),
    ] {
        for (query, expected) in [
            ("query($id: ID!) { missing(id: $id) }", r#"Unknown field "missing""#),
            (
                "query($id: ID!) { v: find(id: $id) ... on Query { v: other } }",
                "are different fields",
            ),
            (
                "query A($id: ID!) { find(id: $id) } query B { v: find ... on Query { v: other } }",
                "are different fields",
            ),
            ("query($id: ID!) { find(id: $id) }", variable),
            (
                "query($id: ID!) { find(id: $id) ... on Query { find(id: $id) } }",
                variable,
            ),
            ("query A($id: ID!) { find(id: $id) } query B { other }", variable),
        ] {
            let mut request = Request::new(query).variables(laravel_lighthouse::Variables::from_json(sent.clone()));
            if query.starts_with("query A") {
                request = request.operation_name("A");
            }
            let errors = graphql.validate_request(request.clone()).await.unwrap_err();
            assert_eq!(errors.len(), 1, "{query}: {errors:?}");
            assert!(errors[0].message.contains(expected), "{query}: {errors:?}");
            let prepared = graphql.prepare(request.clone(), context.clone()).await;
            assert_eq!(prepared.err().unwrap(), errors, "{query}");
            assert_eq!(
                graphql.execute(request, context.clone()).await.errors,
                errors,
                "{query}"
            );
        }
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn variable_position_errors_do_not_hide_other_document_errors() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"type Query { unused: Int } type Mutation { write(id: Int!): Int @field(resolver: "Write") }"#,
            )
            .resolver("Write", |_| async { panic!("an invalid document must not write") }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));
    for (fields, expected) in [
        (
            "write(id: $id) unknownOne unknownTwo",
            &["unknownOne", "unknownTwo"][..],
        ),
        (
            "a: write(id: $id) ... on Mutation { a: write(id: 1) }",
            &["differing arguments"][..],
        ),
    ] {
        let request = Request::new(format!("mutation Mixed($id: Int) {{ {fields} }}"))
            .variables(laravel_lighthouse::Variables::from_json(json!({ "id": 7 })));
        let errors = graphql.validate_request(request.clone()).await.unwrap_err();
        assert_eq!(errors.len(), expected.len() + 1, "{errors:?}");
        for message in expected
            .iter()
            .copied()
            .chain([r#"Variable "$id" of type "Int" used in position expecting type "Int!"."#])
        {
            assert!(errors.iter().any(|error| error.message.contains(message)), "{errors:?}");
        }
        assert_eq!(
            errors,
            graphql.prepare(request.clone(), context.clone()).await.err().unwrap()
        );
        assert_eq!(errors, graphql.execute(request, context.clone()).await.errors);
    }
}

#[tokio::test]
async fn direct_and_prepared_resolvers_see_active_fields_in_nested_fragments() {
    let source = "query Read($hide: Boolean! = true) { box {
        hidden: a @skip(if: $hide)
        first: b
        ...More
    } }
    fragment More on Box { ... on Box { nested: child { ...Inner } } }
    fragment Inner on Box { last: a }";
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { box: Box @field(resolver: "Box") }
                type Box { a: Int b: Int child: Box }
            "#,
            )
            .resolver("Box", move |info| {
                let [first, nested] = info.selection().selection_set() else {
                    panic!("expected exactly two active fields");
                };
                assert_eq!(first.response_key(), "first");
                assert_eq!(nested.name(), "child");
                assert_eq!(nested.response_key(), "nested");
                assert_eq!(nested.parent_type(), "Box");
                assert_eq!(nested.locations(), [location_of(source, "nested:", 0)]);
                let [last] = nested.selection_set() else {
                    panic!("missing nested field")
                };
                assert_eq!(last.response_key(), "last");
                assert_eq!(last.locations(), [location_of(source, "last:", 0)]);
                async { Ok(json!({ "a": 0, "b": 1, "child": { "a": 2 } })) }
            }),
    )
    .unwrap();
    let context = Context::new(Arc::new(NoData));
    let expected = json!({ "data": { "box": { "first": 1, "nested": { "last": 2 } } } });
    assert_eq!(graphql.execute_json(source, context.clone()).await, expected);
    let response = graphql.prepare(source, context).await.unwrap().execute().await;
    assert_eq!(serde_json::to_value(response).unwrap(), expected);
}

#[tokio::test]
async fn a_merged_concrete_child_reports_every_aliased_location_once() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { box: Box @field(resolver: "Box") }
                type Box { value: Int @field(resolver: "Value") }
            "#,
            )
            .resolver("Box", |_| async { Ok(json!({})) })
            .resolver("Value", |_| async { Err(Error::client("value failed")) }),
    )
    .unwrap();
    let source = "{ one: box { x: value }\n  one: box { x: value } }";
    let response = graphql.execute_json(source, Context::new(Arc::new(NoData))).await;
    assert_eq!(response["data"], json!({ "one": { "x": null } }));
    let [error] = response["errors"].as_array().unwrap().as_slice() else {
        panic!("{response}")
    };
    assert_eq!(error["path"], json!(["one", "x"]));
    assert_eq!(
        error["locations"],
        json!([location_of(source, "x:", 0), location_of(source, "x:", 1)])
    );
}

#[tokio::test]
async fn resolver_paths_include_merged_aliases_and_nested_list_indices() {
    let escaped = Arc::new(Mutex::new(Vec::new()));
    let middleware_escaped = Arc::clone(&escaped);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                scalar JSON
                type Query { feed: [[Post!]!]! @field(resolver: "Feed") }
                type Post { author: JSON @field(resolver: "Author") }
                "#,
            )
            .resolver("Feed", |_| async {
                Ok(json!([[{"id": 7}, {"id": 7}], [{"id": 7}, {"id": 7}]]))
            })
            .resolver("Author", |info| async move {
                tokio::task::yield_now().await;
                Ok(json!(info.path()))
            })
            .field_middleware(move |info, next| {
                if info.field_name() == "author" {
                    middleware_escaped.lock().unwrap().push(info.clone());
                }
                Box::pin(async move { next.run(info).await })
            }),
    )
    .unwrap();
    let query = r#"
        query Paths { news: feed { ...Authors ... on Post { by: author } } }
        fragment Authors on Post { by: author }
    "#;
    let prepared = graphql
        .prepare(query, Context::new(Arc::new(NoData)).with_resolver_paths())
        .await
        .unwrap();
    let response = prepared.execute().await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    assert_eq!(
        response.data,
        json!({"news": [
            [{"by": ["news", 0, 0, "by"]}, {"by": ["news", 0, 1, "by"]}],
            [{"by": ["news", 1, 0, "by"]}, {"by": ["news", 1, 1, "by"]}]
        ]})
    );

    // A second execution on the same schema does not inherit path capture.
    let first = std::mem::take(&mut *escaped.lock().unwrap());
    assert_eq!(
        graphql.execute_json(query, Context::new(Arc::new(NoData))).await,
        json!({"data": {"news": [[{"by": null}, {"by": null}], [{"by": null}, {"by": null}]]}})
    );
    let second = escaped.lock().unwrap();
    assert_eq!(second.len(), 4);
    assert!(second.iter().all(|info| info.path().is_none()));

    // The middleware's cloned infos still identify each individual list item.
    let mut paths: Vec<_> = first.iter().map(|info| json!(info.path())).collect();
    paths.sort_by_key(Value::to_string);
    assert_eq!(
        paths,
        [
            json!(["news", 0, 0, "by"]),
            json!(["news", 0, 1, "by"]),
            json!(["news", 1, 0, "by"]),
            json!(["news", 1, 1, "by"]),
        ]
    );
}

#[tokio::test]
async fn resolver_paths_match_error_paths_when_aliases_finish_out_of_order() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let resolver_observed = Arc::clone(&observed);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query { feed: [[Post!]!]! @field(resolver: "Feed") }
                type Post { fail: String @field(resolver: "Fail") }
                "#,
            )
            .resolver("Feed", |info| async move {
                if info.response_key() == "first" {
                    tokio::task::yield_now().await;
                }
                assert_eq!(json!(info.path()), json!([info.response_key()]));
                Ok(json!([[{}]]))
            })
            .resolver("Fail", move |info| {
                let observed = Arc::clone(&resolver_observed);
                async move {
                    observed.lock().unwrap().push(json!(info.path()));
                    Err(Error::client("failed"))
                }
            }),
    )
    .unwrap();

    let response = graphql
        .execute_json(
            "{ first: feed { by: fail } second: feed { by: fail skipped: fail @skip(if: true) } }",
            Context::new(Arc::new(NoData)).with_resolver_paths(),
        )
        .await;
    let mut errors: Vec<_> = response["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|error| error["path"].clone())
        .collect();
    errors.sort_by_key(Value::to_string);
    assert_eq!(errors, [json!(["first", 0, 0, "by"]), json!(["second", 0, 0, "by"])]);
    assert_eq!(
        *observed.lock().unwrap(),
        [json!(["second", 0, 0, "by"]), json!(["first", 0, 0, "by"])]
    );
}
