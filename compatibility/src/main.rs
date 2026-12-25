use std::io;

use laravel::Application;
use laravel::config::{Env, database::ConnectionConfig};
use laravel::db;
use laravel::model::model;
use laravel::search::Searchable;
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

#[derive(Deserialize)]
struct Case {
    id: String,
    query: String,
    variables: Value,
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
        .model::<Note>()
        .searchable(Note::search);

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
    let before = app
        .scope(async || {
            db::default_connection()?
                .query(include_str!("../notes.sql"))
                .unprepared()
                .await?;
            snapshot().await
        })
        .await?;

    let response = app.graphql_with(&case.query, case.variables).await;

    Ok(CaseResult {
        id: case.id,
        status: response.status().as_u16(),
        body: serde_json::from_slice(response.bytes())?,
        before,
        after: app.scope(snapshot).await?,
    })
}

async fn snapshot() -> laravel::Result<Vec<NoteState>> {
    db::table("notes").order_by("id").get().await
}
