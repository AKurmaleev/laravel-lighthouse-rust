use std::io;

use laravel::Application;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::config::{Env, database::ConnectionConfig};
use laravel::db;
use laravel::hash::PasswordHash;
use laravel::model::{self, model};
use laravel::search::Searchable;
use laravel::testing::MakesHttpRequests;
use laravel::time::Timestamp;
use laravel_lighthouse::query::QuerySpec;
use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[model(table = "notes", searchable)]
struct Note {
    id: i64,
    #[search]
    title: String,
    label: Option<String>,
    deleted_at: Option<Timestamp>,
}

impl Searchable for Note {}

#[model]
#[derive(Authenticatable)]
struct User {
    id: i64,
    #[auth(username)]
    name: String,
    #[serde(skip)]
    password: PasswordHash,
    #[serde(skip)]
    remember_token: Option<RememberToken>,
}

#[model(table = "writers")]
struct Writer {
    id: i64,
    name: String,
    bio: Option<String>,
}

#[model(table = "profiles")]
struct Profile {
    id: i64,
    writer_id: Option<i64>,
    motto: Option<String>,
}

#[model(table = "badges")]
struct Badge {
    id: i64,
    profile_id: Option<i64>,
    label: String,
}

#[model(table = "articles")]
struct Article {
    id: i64,
    writer_id: Option<i64>,
    title: String,
    summary: Option<String>,
    status: String,
}

#[model(table = "topics")]
struct Topic {
    id: i64,
    name: String,
}

#[model(table = "images")]
struct Image {
    id: i64,
    url: String,
    imageable_id: Option<i64>,
    imageable_type: Option<String>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    query: String,
    #[serde(rename = "operationName")]
    operation_name: Option<String>,
    variables: Value,
    user: Option<i64>,
}

#[derive(db::FromRow, Serialize)]
struct NoteState {
    id: i64,
    title: String,
    label: Option<String>,
    deleted_at: Option<String>,
    tags: String,
}

#[derive(Serialize)]
struct CaseResult {
    id: String,
    status: u16,
    body: Value,
    before: Vec<NoteState>,
    after: Vec<NoteState>,
    tables_before: Value,
    tables_after: Value,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> laravel::Result<()> {
    let cases: Vec<Case> = serde_json::from_reader(io::stdin().lock())?;
    let mut results = Vec::with_capacity(cases.len());

    for case in cases {
        let id = case.id.clone();
        results.push(run_case(case).await.map_err(|error| error.context(id))?);
    }

    serde_json::to_writer(io::stdout().lock(), &results)?;
    println!();
    Ok(())
}

fn application() -> Application {
    let tagged = |query: &mut QuerySpec, value: &Value| {
        query.where_eq("label", value.clone());
    };
    let lighthouse = Lighthouse::new()
        .schema_sdl(include_str!("../schema.graphql"))
        .scope("Note", "tagged", tagged)
        .builder_method("Compatibility\\Note@scopeTagged", tagged)
        .resolver("NoteReport", |info| async move {
            let query = info.enhance_builder(Note::query().order_by(Note::id), &[])?;
            let notes = query.get().await.map_err(laravel_lighthouse::Error::internal)?;
            Ok(serde_json::json!(notes))
        });
    let provider = LighthouseServiceProvider::new(lighthouse)
        .auth::<User>()
        .model::<User>()
        .model::<Note>()
        .model::<Writer>()
        .model::<Profile>()
        .model::<Badge>()
        .model::<Article>()
        .model::<Topic>()
        .model::<Image>()
        .searchable(Note::search)
        // The same abilities as `ArticlePolicy` and the `admin` gate on the PHP side.
        .policy::<User, Article>("view", |user, article| {
            article.is_some_and(|article| {
                article.status == "published" || user.is_some_and(|user| article.writer_id == Some(user.id))
            })
        })
        .policy::<User, Article>("update", |user, article| match (user, article) {
            (Some(user), Some(article)) => article.writer_id == Some(user.id),
            _ => false,
        })
        .policy::<User, Article>("create", |user, _| user.is_some_and(|user| user.id == 1))
        .gate::<User, _, _>(
            "admin",
            |user, _| async move { Ok(user.is_some_and(|user| user.id == 1)) },
        );

    // The test app must never inherit a developer's database settings.
    let env = Env::from_iter([
        ("APP_ENV", "testing"),
        ("APP_BASE_PATH", env!("CARGO_MANIFEST_DIR")),
        ("CACHE_STORE", "memory"),
        ("SESSION_DRIVER", "memory"),
    ]);

    Application::configure()
        .replace_env(env)
        .with_providers(move |providers| {
            providers.add(provider);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_config(|config, _| {
            config.database.default = "app".into();
            config
                .database
                .add_connection("app", ConnectionConfig::new("sqlite::memory:").max_connections(1));
        })
        .create()
}

async fn run_case(case: Case) -> laravel::Result<CaseResult> {
    let app = application();
    let (before, tables_before) = app
        .scope(async || {
            db::default_connection()?
                .query(include_str!("../notes.sql"))
                .unprepared()
                .await?;
            Ok::<_, laravel::Error>((snapshot().await?, tables().await?))
        })
        .await?;

    let mut request = if let Some(operation_name) = case.operation_name {
        app.post(app.graphql_endpoint()).json(serde_json::json!({
            "query": case.query,
            "operationName": operation_name,
            "variables": case.variables,
        }))
    } else {
        app.graphql_with(&case.query, case.variables)
    };
    if let Some(id) = case.user {
        let user = app
            .scope(async || Ok::<_, laravel::Error>(User::find(id).await?.expect("the case names a seeded user")))
            .await?;
        request = request.acting_as(&user);
    }
    let response = request.await;

    Ok(CaseResult {
        id: case.id,
        status: response.status().as_u16(),
        body: serde_json::from_slice(response.bytes())?,
        before,
        after: app.scope(snapshot).await?,
        tables_before,
        tables_after: app.scope(tables).await?,
    })
}

async fn snapshot() -> laravel::Result<Vec<NoteState>> {
    db::table("notes").order_by("id").get().await
}

/// The library tables as one JSON object, read with the same SQL as the PHP side.
async fn tables() -> laravel::Result<Value> {
    let tables = db::default_connection()?
        .query(include_str!("../snapshot.sql"))
        .scalar::<String>()
        .await?
        .expect("the snapshot query returns one row");
    Ok(serde_json::from_str(&tables)?)
}
