//! Soft-delete, restore and force-delete observations and native contracts over the `default_notes` table.
//! The executable emits nine scenarios for the separately selected PHP comparison.
use std::io;

use laravel::Application;
use laravel::config::{Env, database::ConnectionConfig};
use laravel::db;
use laravel::model::model;
use laravel::time::Timestamp;
use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde::Serialize;

const SCHEMA: &str = r#"
type Query { defaultNotes: [DefaultNote!]! @all }
type DefaultNote { id: ID! title: String! label: String deleted_at: String }
type Mutation {
    archive(ids: [ID!]! @whereKey, label: String @eq): [DefaultNote!]! @delete @orderBy(column: "id")
    restore(ids: [ID!]! @whereKey, label: String @eq): [DefaultNote!]! @restore @orderBy(column: "id")
    purge(ids: [ID!]! @whereKey, label: String @eq): [DefaultNote!]! @forceDelete @orderBy(column: "id")
    archiveOne(ids: [ID!]! @whereKey): DefaultNote @delete @orderBy(column: "id")
    restoreOne(ids: [ID!]! @whereKey): DefaultNote @restore @orderBy(column: "id")
    purgeOne(ids: [ID!]! @whereKey): DefaultNote @forceDelete @orderBy(column: "id")
}
"#;

#[model(table = "default_notes")]
struct DefaultNote {
    id: i64,
    title: String,
    label: Option<String>,
    deleted_at: Option<Timestamp>,
}

#[derive(Clone, Debug, PartialEq, Eq, db::FromRow, Serialize)]
struct NoteState {
    id: i64,
    title: String,
    label: Option<String>,
    deleted_at: Option<String>,
}

#[derive(Serialize)]
struct Step {
    field: &'static str,
    ids: &'static [i64],
    label: Option<&'static str>,
    returned: &'static [i64],
    deleted: &'static [i64],
    removed: &'static [i64],
}

impl Step {
    fn query(&self) -> String {
        let ids = self.ids.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
        let label = self
            .label
            .map_or(String::new(), |label| format!(", label: \"{label}\""));
        format!(
            "mutation {{ notes: {}(ids: [{ids}]{label}) {{ id title label deleted_at }} }}",
            self.field
        )
    }
}

fn step(
    field: &'static str,
    ids: &'static [i64],
    returned: &'static [i64],
    deleted: &'static [i64],
    removed: &'static [i64],
) -> Step {
    Step {
        field,
        ids,
        label: None,
        returned,
        deleted,
        removed,
    }
}

const CASE_IDS: [&str; 9] = [
    "soft_cycle",
    "permanent_cycle",
    "duplicate_mixed_cycle",
    "mixed_restore_retry",
    "mixed_purge_retry",
    "single_delete_selection",
    "single_restore_selection",
    "single_purge_selection",
    "filtered_cycle",
];

fn steps(id: &str) -> Vec<Step> {
    match id {
        "soft_cycle" => vec![
            step("archive", &[11], &[11], &[11, 33], &[]),
            step("archive", &[11], &[], &[11, 33], &[]),
            step("restore", &[11], &[11], &[33], &[]),
            step("restore", &[11], &[], &[33], &[]),
        ],
        "permanent_cycle" => vec![
            step("archive", &[11], &[11], &[11, 33], &[]),
            step("purge", &[11], &[11], &[33], &[11]),
            step("purge", &[11], &[], &[33], &[11]),
            step("restore", &[11], &[], &[33], &[11]),
        ],
        "duplicate_mixed_cycle" => vec![
            step("archive", &[11, 33, 11, 999], &[11], &[11, 33], &[]),
            step("archive", &[11, 33, 11, 999], &[], &[11, 33], &[]),
            step("restore", &[11, 33, 33, 999], &[11, 33], &[], &[]),
            step("restore", &[11, 33, 33, 999], &[], &[], &[]),
        ],
        "mixed_restore_retry" => vec![
            step("restore", &[11, 33, 999], &[33], &[], &[]),
            step("restore", &[11, 33, 999], &[], &[], &[]),
        ],
        "mixed_purge_retry" => vec![
            step("purge", &[11, 33, 33, 999], &[11, 33], &[], &[11, 33]),
            step("purge", &[11, 33, 33, 999], &[], &[], &[11, 33]),
        ],
        "single_delete_selection" => vec![
            step("archiveOne", &[11, 22], &[11], &[11, 22, 33], &[]),
            step("restore", &[11], &[11], &[22, 33], &[]),
        ],
        "single_restore_selection" => vec![
            step("restoreOne", &[11, 33], &[33], &[], &[]),
            step("restoreOne", &[11, 33], &[], &[], &[]),
        ],
        "single_purge_selection" => vec![
            step("purgeOne", &[11, 33], &[11], &[], &[11, 33]),
            step("restore", &[33], &[], &[], &[11, 33]),
        ],
        "filtered_cycle" => [
            step("archive", &[11, 33], &[], &[33], &[]),
            step("restore", &[11, 33], &[33], &[], &[]),
            step("purge", &[11, 33], &[33], &[], &[33]),
        ]
        .into_iter()
        .map(|mut step| {
            step.label = Some("deleted-sentinel");
            step
        })
        .collect(),
        _ => panic!("unknown trusted lifecycle fixture: {id}"),
    }
}

#[derive(Serialize)]
struct Observation {
    query: String,
    status: u16,
    body_bytes: Vec<u8>,
    before: Vec<NoteState>,
    after: Vec<NoteState>,
}

#[derive(Serialize)]
struct Scenario {
    fixture: Vec<Step>,
    id: &'static str,
    steps: Vec<Observation>,
}

fn application() -> Application {
    let provider = LighthouseServiceProvider::new(Lighthouse::new().schema_sdl(SCHEMA)).model::<DefaultNote>();
    let env = Env::from_iter([
        ("APP_ENV", "testing"),
        ("APP_DEBUG", "false"),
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

async fn snapshot() -> laravel::Result<Vec<NoteState>> {
    db::table("default_notes").order_by("id").get().await
}

async fn observe(id: &'static str) -> laravel::Result<Scenario> {
    let app = application();
    app.scope(async || {
        db::default_connection()?
            .query(include_str!("../lifecycle.sql"))
            .unprepared()
            .await
    })
    .await?;
    let mut observations = Vec::new();
    for step in steps(id) {
        let before = app.scope(snapshot).await?;
        let query = step.query();
        let response = app.graphql(&query).await;
        observations.push(Observation {
            query,
            status: response.status().as_u16(),
            body_bytes: response.bytes().to_vec(),
            before,
            after: app.scope(snapshot).await?,
        });
    }
    Ok(Scenario {
        fixture: steps(id),
        id,
        steps: observations,
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> laravel::Result<()> {
    let mut scenarios = Vec::with_capacity(CASE_IDS.len());
    for id in CASE_IDS {
        scenarios.push(observe(id).await.map_err(|error| error.context(id))?);
    }
    serde_json::to_writer(io::stdout().lock(), &scenarios)?;
    println!();
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn assert_rows(rows: &[NoteState], deleted: &[i64], removed: &[i64]) {
        let expected = [
            (11, "Existing target", "existing-label"),
            (22, "Active sentinel", "active-sentinel"),
            (33, "Deleted sentinel", "deleted-sentinel"),
        ];
        assert_eq!(rows.len(), expected.len() - removed.len());
        for (row, (id, title, label)) in rows
            .iter()
            .zip(expected.into_iter().filter(|(id, _, _)| !removed.contains(id)))
        {
            assert_eq!(row.id, id);
            assert_eq!(row.title, title);
            assert_eq!(row.label.as_deref(), Some(label));
            assert_eq!(row.deleted_at.is_some(), deleted.contains(&id));
            if let Some(stamp) = &row.deleted_at {
                assert!(!stamp.is_empty());
            }
        }
    }

    async fn check(id: &'static str) {
        let scenario = observe(id).await.unwrap();
        let expected = steps(id);
        assert_eq!(scenario.steps.len(), expected.len());
        assert_rows(&scenario.steps[0].before, &[33], &[]);
        assert_eq!(
            scenario.steps[0].before[2].deleted_at.as_deref(),
            Some("2025-03-01 09:00:00")
        );
        let mut previous: Option<&[NoteState]> = None;
        for (observation, step) in scenario.steps.iter().zip(expected) {
            assert_eq!(observation.query, step.query());
            assert_eq!(observation.status, 200);
            if let Some(previous) = previous {
                assert_eq!(observation.before.as_slice(), previous);
            }
            assert_rows(&observation.after, step.deleted, step.removed);
            for before in &observation.before {
                if let Some(after) = observation.after.iter().find(|row| row.id == before.id) {
                    if before.deleted_at.is_some() == after.deleted_at.is_some() {
                        assert_eq!(before, after, "unchanged lifecycle state must retain all bytes");
                    }
                }
            }
            let body: Value = serde_json::from_slice(&observation.body_bytes).unwrap();
            assert!(body.get("errors").is_none(), "{id}: {body}");
            let data = body["data"].as_object().unwrap();
            assert_eq!(data.len(), 1);
            assert!(data.contains_key("notes"));
            let notes = &data["notes"];
            let returned = if step.field.ends_with("One") {
                if step.returned.is_empty() {
                    assert_eq!(notes, &Value::Null);
                    Vec::new()
                } else {
                    vec![notes]
                }
            } else {
                notes.as_array().unwrap().iter().collect::<Vec<_>>()
            };
            assert_eq!(returned.len(), step.returned.len());
            for (row, expected_id) in returned.iter().zip(step.returned) {
                assert_eq!(row["id"], expected_id.to_string());
                let persisted = if step.field.starts_with("purge") {
                    &observation.before
                } else {
                    &observation.after
                };
                let persisted = persisted.iter().find(|row| row.id == *expected_id).unwrap();
                let fields = row.as_object().unwrap();
                assert_eq!(fields.len(), 4);
                for field in ["id", "title", "label", "deleted_at"] {
                    assert!(fields.contains_key(field));
                }
                assert_eq!(row["title"], persisted.title);
                assert_eq!(row["label"], json!(persisted.label));
                assert_eq!(row["deleted_at"].is_null(), persisted.deleted_at.is_none());
                if persisted.deleted_at.is_some() {
                    assert!(!row["deleted_at"].as_str().unwrap().is_empty());
                }
            }
            previous = Some(&observation.after);
        }
    }

    macro_rules! lifecycle_test {
        ($name:ident) => {
            #[tokio::test]
            async fn $name() {
                check(stringify!($name)).await;
            }
        };
    }
    lifecycle_test!(soft_cycle);
    lifecycle_test!(permanent_cycle);
    lifecycle_test!(duplicate_mixed_cycle);
    lifecycle_test!(mixed_restore_retry);
    lifecycle_test!(mixed_purge_retry);
    lifecycle_test!(single_delete_selection);
    lifecycle_test!(single_restore_selection);
    lifecycle_test!(single_purge_selection);
    lifecycle_test!(filtered_cycle);
}
