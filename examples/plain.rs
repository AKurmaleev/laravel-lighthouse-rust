//! The GraphQL engine without Laravel Rust: an SDL schema, a custom resolver and a data source of your own.
//!
//! ```shell
//! cargo run --example plain --no-default-features
//! ```

use std::sync::Arc;

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::{Context, DataSource, GraphQL, Lighthouse, Mutation, MutationOutput, Row};
use serde_json::{Value, json};

/// A data source with one fixed table, `users`.
struct Fixed;

impl DataSource for Fixed {
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, laravel_lighthouse::Result<Vec<Row>>> {
        Box::pin(async move {
            let rows = match query.table.as_str() {
                "users" => vec![
                    json!({ "id": 1, "name": "Taylor" }),
                    json!({ "id": 2, "name": "Abigail" }),
                ],
                _ => Vec::new(),
            };

            Ok(rows.into_iter().filter_map(|row| row.as_object().cloned()).collect())
        })
    }

    fn aggregate(
        &self,
        _query: QuerySpec,
        _function: Aggregate,
        _column: String,
        _group_by: Option<String>,
    ) -> BoxFuture<'_, laravel_lighthouse::Result<Vec<(Value, Value)>>> {
        Box::pin(async { Ok(vec![(Value::Null, json!(2))]) })
    }

    fn mutate(&self, _mutations: Vec<Mutation>) -> BoxFuture<'_, laravel_lighthouse::Result<Vec<MutationOutput>>> {
        Box::pin(async { Err(laravel_lighthouse::Error::client("This store is read-only.")) })
    }
}

#[tokio::main]
async fn main() -> Result<(), laravel_lighthouse::SchemaError> {
    let graphql = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(
                r#"
                type Query {
                    users: [User!]! @all
                    userCount: Int! @count(model: "User")
                    hello(name: String!): String! @field(resolver: "Hello")
                }

                type User {
                    id: ID!
                    name: String!
                }
                "#,
            )
            .resolver("Hello", |info| async move {
                Ok(json!(format!(
                    "Hello, {}!",
                    info.args["name"].as_str().unwrap_or("world")
                )))
            }),
    )?;

    let response = graphql
        .execute_json(
            r#"{ users { id name } userCount hello(name: "Rust") }"#,
            Context::new(Arc::new(Fixed)),
        )
        .await;

    println!("{}", serde_json::to_string_pretty(&response).unwrap_or_default());
    println!("{}", graphql.sdl());

    Ok(())
}
