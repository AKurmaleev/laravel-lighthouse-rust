//! L4b/T4b intake characterization. Uses only inspected current public APIs.
//! Native probes are synthetic adapters, not Lighthouse codec implementation proof.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_graphql::dynamic::{Field, FieldFuture, FieldValue, InputValue, Object, Scalar, Schema, TypeRef};
use async_graphql::extensions::{Extension, ExtensionContext, ExtensionFactory, NextResolve, ResolveInfo};
use async_graphql::{ErrorExtensions, PathSegment, QueryPathSegment, ServerResult, Value};
use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{
    Context, DataSource, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, Variables,
};
use serde_json::{Value as Json, json};

struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("scalar characterization must not read a database")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        panic!("scalar characterization must not aggregate a database")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("scalar characterization must not mutate a database")
    }
}

fn context() -> Context {
    Context::new(Arc::new(NoData))
}

#[tokio::test]
async fn current_predicate_does_not_parse_input_or_serialize_output() {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                scalar Encoded
                type Query {
                    inspect(value: Encoded = "in:0007"): Encoded @field(resolver: "Inspect")
                    sibling: Int! @field(resolver: "Sibling")
                }
                "#,
            )
            .scalar("Encoded", |value| value.is_string() || value.is_i64())
            .resolver("Inspect", |info| async move {
                assert_eq!(info.args["value"], json!("in:0007"));
                Ok(json!(42))
            })
            .resolver("Sibling", |_| async { Ok(json!(1)) }),
    )
    .unwrap();

    for (query, variables) in [
        (r#"{ alias: inspect(value: "in:0007") sibling }"#, json!({})),
        (
            "query($v: Encoded) { alias: inspect(value: $v) sibling }",
            json!({"v":"in:0007"}),
        ),
        (
            r#"query($v: Encoded = "in:0007") { alias: inspect(value: $v) sibling }"#,
            json!({}),
        ),
        ("{ alias: inspect sibling }", json!({})),
    ] {
        let response = graphql
            .execute_json(
                Request::new(query).variables(Variables::from_json(variables)),
                context(),
            )
            .await;
        // A predicate cannot deliver integer 7 to the resolver or encode 42 as "out:42".
        assert_eq!(response, json!({"data":{"alias":42,"sibling":1}}));
    }
}

#[tokio::test]
async fn legacy_predicate_rejection_prevents_business_callback() {
    let calls = Arc::new(AtomicUsize::new(0));
    let resolved = Arc::clone(&calls);
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(r#"scalar Encoded type Query { inspect(value: Encoded!): Int @field(resolver: "Inspect") }"#)
            .scalar("Encoded", |value| {
                value.as_str().is_some_and(|text| text.starts_with("in:"))
            })
            .resolver("Inspect", move |_| {
                resolved.fetch_add(1, Ordering::SeqCst);
                async { Ok(json!(1)) }
            }),
    )
    .unwrap();

    for request in [
        Request::new("{ inspect(value: 7) }"),
        Request::new("query($v: Encoded!) { inspect(value: $v) }").variables(Variables::from_json(json!({"v":7}))),
    ] {
        let response = graphql.execute_json(request, context()).await;
        assert!(!response["errors"].as_array().unwrap().is_empty(), "{response}");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[derive(Default)]
struct Counts {
    parse: AtomicUsize,
    serialize: AtomicUsize,
}

struct NativeCodecFactory(Arc<Counts>);
struct NativeCodec(Arc<Counts>);

impl ExtensionFactory for NativeCodecFactory {
    fn create(&self) -> Arc<dyn Extension> {
        Arc::new(NativeCodec(Arc::clone(&self.0)))
    }
}

#[async_graphql::async_trait::async_trait]
impl Extension for NativeCodec {
    async fn resolve(
        &self,
        ctx: &ExtensionContext<'_>,
        info: ResolveInfo<'_>,
        next: NextResolve<'_>,
    ) -> ServerResult<Option<Value>> {
        // List containers are not scalar leaves. Opaque scalar JSON must not be walked.
        let encoded = matches!(info.return_type, "Encoded" | "Encoded!");
        let node = info.path_node;
        let position = info.field.alias.as_ref().map_or(info.field.name.pos, |alias| alias.pos);
        let value = next.run(ctx, info).await?;
        if !encoded {
            return Ok(value);
        }
        let Some(value) = value else { return Ok(None) };
        if value == Value::Null {
            return Ok(Some(value));
        }

        self.0.serialize.fetch_add(1, Ordering::SeqCst);
        if let Value::Number(number) = &value
            && let Some(integer) = number.as_i64().filter(|integer| *integer >= 0)
        {
            return Ok(Some(Value::String(format!("out:{integer}"))));
        }

        let mut error = laravel_lighthouse::Error::internal("private_scalar_domain_marker")
            .to_graphql(false)
            .extend_with(|_, extensions| extensions.set("code", "SCALAR_DOMAIN"))
            .into_server_error(position);
        // Derived from the actual indexed callback, not reconstructed from query text.
        error.path = std::iter::once(node)
            .chain(node.parents())
            .map(|node| match node.segment {
                QueryPathSegment::Name(name) => PathSegment::Field(name.to_owned()),
                QueryPathSegment::Index(index) => PathSegment::Index(index),
            })
            .collect();
        error.path.reverse();
        Err(error)
    }
}

fn native_schema(counts: Arc<Counts>) -> Schema {
    let parsing = Arc::clone(&counts);
    let query = Object::new("Query")
        .field(
            Field::new("values", TypeRef::named_list("Encoded"), move |ctx| {
                let parsing = Arc::clone(&parsing);
                FieldFuture::new(async move {
                    let text = ctx.args.try_get("value")?.string()?;
                    parsing.parse.fetch_add(1, Ordering::SeqCst);
                    let integer = text
                        .strip_prefix("in:")
                        .and_then(|text| text.parse::<i64>().ok())
                        .ok_or_else(|| async_graphql::Error::new("Expected in:integer"))?;
                    Ok(Some(FieldValue::list(vec![
                        FieldValue::value(integer),
                        FieldValue::NULL,
                        FieldValue::value(integer + 2),
                    ])))
                })
            })
            .argument(InputValue::new("value", TypeRef::named_nn("Encoded")).default_value(Value::from("in:0007"))),
        )
        .field(Field::new("broken", TypeRef::named_list("Encoded"), |_| {
            FieldFuture::from_value(Some(Value::List(vec![Value::from(7), Value::from(-1), Value::from(9)])))
        }))
        .field(Field::new("sibling", TypeRef::named_nn(TypeRef::INT), |_| {
            FieldFuture::from_value(Some(Value::from(1)))
        }));
    Schema::build("Query", None, None)
        .register(query)
        // Owner-controlled parsing above, serialization in NativeCodec. Never parse in a validator.
        .register(Scalar::new("Encoded"))
        .extension(NativeCodecFactory(counts))
        .finish()
        .unwrap()
}

#[tokio::test]
async fn released_engine_supports_directional_conversion_at_real_scalar_leaf_boundaries() {
    let counts = Arc::new(Counts::default());
    let schema = native_schema(Arc::clone(&counts));
    for (query, variables) in [
        (r#"{ alias: values(value: "in:0007") sibling }"#, json!({})),
        (
            "query($v: Encoded!) { alias: values(value: $v) sibling }",
            json!({"v":"in:0007"}),
        ),
        (
            r#"query($v: Encoded! = "in:0007") { alias: values(value: $v) sibling }"#,
            json!({}),
        ),
        ("{ alias: values sibling }", json!({})),
    ] {
        let before_parse = counts.parse.load(Ordering::SeqCst);
        let before_serialize = counts.serialize.load(Ordering::SeqCst);
        let response = schema
            .execute(Request::new(query).variables(Variables::from_json(variables)))
            .await;
        assert!(response.errors.is_empty(), "{:?}", response.errors);
        assert_eq!(
            response.data.into_json().unwrap(),
            json!({"alias":["out:7",null,"out:9"],"sibling":1})
        );
        assert_eq!(counts.parse.load(Ordering::SeqCst) - before_parse, 1);
        assert_eq!(counts.serialize.load(Ordering::SeqCst) - before_serialize, 2);
    }
}

#[tokio::test]
async fn released_engine_exposes_alias_index_and_safe_extension_error_without_per_value_constructor() {
    let counts = Arc::new(Counts::default());
    let schema = native_schema(Arc::clone(&counts));
    let response = schema.execute("{ sibling alias: broken }").await;
    assert_eq!(response.errors.len(), 1, "{:?}", response.errors);
    let error = &response.errors[0];
    assert_eq!(error.message, "Internal server error");
    assert_eq!(
        error.path,
        vec![PathSegment::Field("alias".into()), PathSegment::Index(1)]
    );
    assert_eq!(error.locations.len(), 1);
    assert_eq!((error.locations[0].line, error.locations[0].column), (1, 11));
    assert_eq!(
        error.extensions.as_ref().unwrap().get("code"),
        Some(&Value::from("SCALAR_DOMAIN"))
    );
    assert_eq!(response.data.clone().into_json().unwrap()["sibling"], json!(1));
    assert!(
        !serde_json::to_string(&response)
            .unwrap()
            .contains("private_scalar_domain_marker")
    );
    // Deliberately no partial-list assertion: stock try_join_all propagates this Err to the list.
    // This probe establishes an indexed seam, not nullable-item recovery or all-sibling conversion.

    let before = counts.serialize.load(Ordering::SeqCst);
    let recovered = schema.execute("{ alias: values }").await;
    assert!(recovered.errors.is_empty(), "{:?}", recovered.errors);
    assert_eq!(
        recovered.data.into_json().unwrap(),
        json!({"alias":["out:7",null,"out:9"]})
    );
    assert_eq!(counts.serialize.load(Ordering::SeqCst) - before, 2);
}
