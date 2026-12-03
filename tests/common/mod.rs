//! A test application with users, posts and roles on in-memory SQLite, and the schema in `tests/graphql`.
#![allow(dead_code)]

use laravel::auth::{Authenticatable, RememberToken};
use laravel::config::database::ConnectionConfig;
use laravel::db::{self, values};
use laravel::foundation::ApplicationBuilder;
use laravel::hash::PasswordHash;
use laravel::model::{self, model};
use laravel::search::Searchable;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_lighthouse::query::{Condition, Operator};
use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};
use serde_json::json;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

#[model(searchable)]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
    #[search]
    pub title: String,
    pub body: Option<String>,
    #[default]
    pub votes: i64,
    #[default]
    pub published: bool,
    #[default]
    pub status: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl Searchable for Post {}

pub fn lighthouse() -> Lighthouse {
    Lighthouse::new()
        .resolver("Secret", |_| async { Ok(json!("s3cret")) })
        .resolver("App\\GraphQL\\Queries\\Hello", |info| async move {
            Ok(json!(format!(
                "Hello, {}!",
                info.args["name"].as_str().unwrap_or("world")
            )))
        })
        .resolver("Ping", |_| async { Ok(json!("pong")) })
        .scalar("Email", |value| value.as_str().is_some_and(|text| text.contains('@')))
        .method("User", "shout", |row, _| {
            Ok(json!(
                row.get("name")
                    .and_then(|name| name.as_str())
                    .unwrap_or_default()
                    .to_uppercase()
            ))
        })
        .scope("Post", "published", |query, _| {
            query.where_eq("published", true);
        })
        .scope("Post", "status", |query, value| {
            query.where_eq("status", value.clone());
        })
        .builder("MinVotes", |query, args| {
            if let Some(min) = args.get("minVotes").and_then(|value| value.as_i64()) {
                query.filter(Condition::compare("votes", Operator::Ge, min));
            }
            query.order_by("id", false);
        })
}

pub fn provider() -> LighthouseServiceProvider {
    LighthouseServiceProvider::new(lighthouse())
        .auth::<User>()
        .model::<User>()
        .model::<Post>()
        .policy::<User, Post>("update", |user, post| match (user, post) {
            (Some(user), Some(post)) => user.id == post.user_id,
            _ => false,
        })
        .policy::<User, Post>("view", |_, post| post.is_some_and(|post| post.published))
        .gate::<User, _, _>("admin", |user, _| async move {
            Ok(user.is_some_and(|user| user.name == "Admin"))
        })
        .searchable(Post::search)
}

pub fn configure() -> ApplicationBuilder {
    configure_with(provider())
}

pub fn configure_with(provider: LighthouseServiceProvider) -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_config(|config, _| {
            let mut connection = ConnectionConfig::new("sqlite::memory:");
            connection.max_connections = 1;
            config.database.default = "app".into();
            config.database.add_connection("app", connection);
        })
        .with_env("LIGHTHOUSE_SCHEMA_PATH", "tests/graphql/schema.graphql")
}

async fn tables() -> laravel::Result<()> {
    let connection = db::default_connection()?;

    connection
        .schema()
        .create("users", |table| {
            table.id();
            table.string("name");
            table.string("email").unique();
            table.string("password");
            table.string("remember_token").nullable();
            table.timestamps();
        })
        .await?;
    connection
        .schema()
        .create("posts", |table| {
            table.id();
            table.big_integer("user_id");
            table.string("title");
            table.text("body").nullable();
            table.big_integer("votes").default(0);
            table.boolean("published").default(false);
            table.string("status").default("draft");
            table.json("tags").nullable();
            table.timestamps();
        })
        .await?;
    connection
        .schema()
        .create("roles", |table| {
            table.id();
            table.string("name");
        })
        .await?;
    connection
        .schema()
        .create("role_user", |table| {
            table.big_integer("user_id");
            table.big_integer("role_id");
        })
        .await?;

    Ok(())
}

/// Users 1 (Taylor), 2 (Abigail), 3 (Admin); posts 1-4; roles on users 1 and 2.
async fn seed() -> laravel::Result<()> {
    db::table("users")
        .insert([
            values! { name: "Taylor", email: "taylor@example.com", password: "x", created_at: "2025-01-02 03:04:05", updated_at: "2025-01-02 03:04:05" },
            values! { name: "Abigail", email: "abigail@example.com", password: "x", created_at: "2025-01-02 03:04:05", updated_at: "2025-01-02 03:04:05" },
            values! { name: "Admin", email: "admin@example.com", password: "x", created_at: "2025-01-02 03:04:05", updated_at: "2025-01-02 03:04:05" },
        ])
        .await?;
    db::table("posts")
        .insert([
            values! { user_id: 1, title: "Rust tips", body: "Borrow wisely", votes: 10, published: true, status: "published", tags: r#"["rust","tips"]"#, created_at: "2025-03-01 10:00:00", updated_at: "2025-03-01 10:00:00" },
            values! { user_id: 1, title: "Laravel news", body: None::<String>, votes: 5, published: false, status: "draft", tags: None::<String>, created_at: "2025-04-01 10:00:00", updated_at: "2025-04-01 10:00:00" },
            values! { user_id: 2, title: "GraphQL 101", body: "Schemas", votes: 20, published: true, status: "published", tags: r#"["graphql"]"#, created_at: "2026-01-01 10:00:00", updated_at: "2026-01-01 10:00:00" },
            values! { user_id: 2, title: "  Spaced  ", body: "Trim me", votes: 1, published: false, status: "draft", tags: None::<String>, created_at: "2026-02-01 10:00:00", updated_at: "2026-02-01 10:00:00" },
        ])
        .await?;
    db::table("roles")
        .insert([values! { name: "editor" }, values! { name: "author" }])
        .await?;
    db::table("role_user")
        .insert([
            values! { user_id: 1, role_id: 1 },
            values! { user_id: 1, role_id: 2 },
            values! { user_id: 2, role_id: 2 },
        ])
        .await?;

    Ok(())
}

/// A booted application with the tables and seed rows.
pub async fn app() -> Application {
    app_from(configure()).await
}

pub async fn app_from(builder: ApplicationBuilder) -> Application {
    let app = builder.create();

    app.scope(async || {
        tables().await?;
        seed().await
    })
    .await
    .expect("the test database should be created");

    app
}

pub async fn user(app: &Application, id: i64) -> User {
    app.scope(async || Ok::<_, laravel::Error>(User::find(id).await?))
        .await
        .expect("the user query should run")
        .expect("the user should exist")
}
