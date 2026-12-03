//! A Laravel Rust application that serves `graphql/schema.graphql` at `/graphql`.
//!
//! ```shell
//! DB_CONNECTION=sqlite DB_DATABASE=database.sqlite cargo run --example app
//! ```

use laravel::Application;
use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};
use serde_json::json;

#[tokio::main]
async fn main() -> laravel::Result<()> {
    let lighthouse = Lighthouse::new()
        .schema_sdl(
            r#"
            scalar DateTime @scalar(class: "Nuwave\\Lighthouse\\Schema\\Types\\Scalars\\DateTime")

            type Query {
                users(name: String @where(operator: "like")): [User!]! @paginate(defaultCount: 10)
                user(id: ID @eq): User @find
                greeting(name: String!): String! @field(resolver: "Greeting")
            }

            type User {
                id: ID!
                name: String!
                email: String!
                created_at: DateTime!
            }
            "#,
        )
        // `@field(resolver: "Greeting")` calls this function.
        .resolver("Greeting", |info| async move {
            Ok(json!(format!(
                "Hello, {}!",
                info.args["name"].as_str().unwrap_or("world")
            )))
        });

    let app = Application::configure()
        .with_providers(|providers| {
            providers.add(LighthouseServiceProvider::new(lighthouse));
        })
        .create();

    app.boot().await?;
    println!("Application booted; POST GraphQL queries to /graphql.");

    Ok(())
}
