//! Additional native directive regressions; not PHP method ports.
use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, GraphQL, Lighthouse, Mutation, MutationOutput, Result, Row, SchemaError,
};
use serde_json::Value as Json;
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn rejects_executable_resolver_on_interface_fields() {
    let calls = Arc::new(AtomicUsize::new(0));
    let effects = Arc::clone(&calls);
    let result = GraphQL::build(Lighthouse::new()
        .schema_sdl("interface Item { value: Int @deny } type Thing implements Item { value: Int } type Query { thing: Thing @field(resolver: \"Thing\") }")
        .resolver("Thing", |_| async { panic!("schema validation must not execute object resolvers") })
        .directive(laravel_lighthouse::DirectiveExtension::resolver(
            "directive @deny on FIELD_DEFINITION",
            move |_, _| { effects.fetch_add(1, Ordering::SeqCst); async { Err(laravel_lighthouse::Error::client("denied")) } },
        )));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let error = result.expect_err("interface resolver annotation must not be admitted without execution");
    assert!(matches!(error, SchemaError::Definition(_)));
    assert!(error.to_string().contains("interface field [Item.value]"), "{error}");
}

#[test]
fn rejects_executable_middleware_on_interface_fields() {
    let calls = Arc::new(AtomicUsize::new(0));
    let effects = Arc::clone(&calls);
    let result = GraphQL::build(Lighthouse::new()
        .schema_sdl("interface Item { value: Int @deny } type Thing implements Item { value: Int } type Query { thing: Thing @field(resolver: \"Thing\") }")
        .resolver("Thing", |_| async { panic!("schema validation must not execute object resolvers") })
        .directive(laravel_lighthouse::DirectiveExtension::middleware(
            "directive @deny on FIELD_DEFINITION",
            move |_, _, _| { effects.fetch_add(1, Ordering::SeqCst); Box::pin(async { Err(laravel_lighthouse::Error::client("denied")) }) },
        )));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let error = result.expect_err("interface middleware annotation must not be admitted without execution");
    assert!(matches!(error, SchemaError::Definition(_)));
    assert!(error.to_string().contains("interface field [Item.value]"), "{error}");
}

#[test]
fn interface_field_metadata_remains_supported() {
    let graphql = GraphQL::build(Lighthouse::new()
        .schema_sdl("interface Item { value: Int @label } type Thing implements Item { value: Int } type Query { thing: Thing @field(resolver: \"Thing\") }")
        .resolver("Thing", |_| async { Ok(json!({"value":42})) })
        .directive(laravel_lighthouse::DirectiveExtension::metadata("directive @label on FIELD_DEFINITION")))
        .expect("explicit metadata on an interface field is intentional, not an executable callback");
    assert_eq!(graphql.document().types["Item"].fields()[0].directives[0].name, "label");
    assert!(!graphql.sdl().contains("@label"));
}

#[test]
fn schema_annotations_are_not_silently_discarded() {
    for schema in [
        "schema @answer { query: Query }",
        "schema @unknown { query: Query }",
        "extend schema @unknown",
    ] {
        let result = GraphQL::build(
            Lighthouse::new()
                .schema_sdl(format!("{schema} type Query {{ foo: Int @field(resolver: \"Foo\") }}"))
                .resolver("Foo", |_| async { Ok(json!(1)) })
                .directive(laravel_lighthouse::DirectiveExtension::resolver(
                    "directive @answer on FIELD_DEFINITION",
                    |_, _| async { panic!("invalid schema annotation must never execute") },
                )),
        );
        assert!(
            matches!(result, Err(SchemaError::Definition(_))),
            "schema annotation was discarded: {schema}"
        );
    }
    GraphQL::build(
        Lighthouse::new()
            .schema_sdl("schema { query: Query } type Query { foo: Int @field(resolver: \"Foo\") }")
            .resolver("Foo", |_| async { Ok(json!(1)) }),
    )
    .expect("unannotated schema remains supported");
}

#[test]
fn duplicate_directive_use_arguments_are_rejected_before_map_conversion() {
    for sdl in [
        "type Query { foo: Int @answer(amount: 1, amount: 2) }",
        "input Item { value: Int @mark(amount: 1, amount: 2) } type Query { foo(input: Item): Int @answer(amount: 1) }",
    ] {
        let callbacks = Arc::new(AtomicUsize::new(0));
        let effects = callbacks.clone();
        let result = GraphQL::build(
            Lighthouse::new()
                .schema_sdl(sdl)
                .directive(laravel_lighthouse::DirectiveExtension::resolver(
                    "directive @answer(amount: Int) on FIELD_DEFINITION",
                    move |_, _| {
                        effects.fetch_add(1, Ordering::SeqCst);
                        async { Ok(json!(1)) }
                    },
                ))
                .directive(laravel_lighthouse::DirectiveExtension::metadata(
                    "directive @mark(amount: Int) on INPUT_FIELD_DEFINITION",
                )),
        );
        assert!(
            matches!(result, Err(SchemaError::Definition(_))),
            "duplicate use argument lost: {sdl}"
        );
        assert_eq!(callbacks.load(Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn custom_directive_model_does_not_change_native_query_ownership() {
    struct Users;
    impl DataSource for Users {
        fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
            Box::pin(async move {
                assert_eq!(
                    query.table, "native_users",
                    "custom model argument contaminated native planning"
                );
                assert_eq!(query.limit, Some(11), "native User model scope must run");
                Ok(vec![serde_json::from_value(json!({"id":1})).unwrap()])
            })
        }
        fn aggregate(
            &self,
            _: QuerySpec,
            _: Aggregate,
            _: String,
            _: Option<String>,
        ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
            panic!("no aggregate")
        }
        fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
            panic!("no mutation")
        }
    }
    let wrappers = Arc::new(AtomicUsize::new(0));
    let seen = wrappers.clone();
    let graphql = GraphQL::build(Lighthouse::new()
        .schema_sdl(r#"type User { id: ID! } type Query { users: [User!]! @wrap(model: "Other", scopes: ["callback-only"], builder: "callback-only") @all }"#)
        .model_table("User", "native_users", "id")
        .model_table("Other", "other_rows", "id")
        .global_scope("User", "native", |query| query.limit = Some(11))
        .global_scope("Other", "wrong", |_| panic!("custom metadata selected Other model"))
        .directive(laravel_lighthouse::DirectiveExtension::middleware(
            "directive @wrap(model: String, scopes: [String!], builder: String) on FIELD_DEFINITION",
            move |directive, info, next| {
                assert_eq!(directive.string("model"), Some("Other"));
                assert_eq!(directive.strings("scopes"), Some(vec!["callback-only".into()]));
                assert_eq!(directive.string("builder"), Some("callback-only"));
                seen.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move { next.run(info).await })
            }))).unwrap();
    assert_eq!(
        graphql
            .execute_json("{ users { id } }", Context::new(Arc::new(Users)))
            .await,
        json!({"data":{"users":[{"id":"1"}]}})
    );
    assert_eq!(wrappers.load(Ordering::SeqCst), 1);
}
