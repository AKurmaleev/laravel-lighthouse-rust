//! Rows returned through directives: JSON where operators, eager loads with counts, SQL NULL behind
//! `@rename` and registered JSON key operators.
#![cfg(all(feature = "laravel", feature = "sqlite", feature = "search"))]

mod common;

use std::sync::{Arc, Mutex};

use laravel::db::{self, values};
use laravel_lighthouse::query::{Condition, Operator};
use laravel_lighthouse::{AssertsGraphQL, LighthouseServiceProvider, MakesGraphQLRequests};
use serde_json::{Value, json};

#[laravel::test]
async fn sqlite_json_operators_keep_scoped_rows_and_page_totals() {
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query {
                posts(where: _ @whereConditions): [Post!]!
                    @paginate(defaultCount: 2) @where(key: "user_id", value: 1)
                    @orderBy(column: "id", direction: ASC)
            }
            type Post { id: ID! }"#,
        )
        .global_scope("Post", "visible", |query| {
            query.filter(Condition::compare("status", Operator::Ne, "hidden"));
        });
    let app = common::app_from(common::configure_with(
        LighthouseServiceProvider::new(lighthouse).model::<common::Post>(),
    ))
    .await;
    app.scope(async || {
        db::table("posts").filter(db::col("id").eq(1)).update(values! {
            tags: r#"{"flag":null,"items":["rust","tips"]}"#
        }).await?;
        db::table("posts").filter(db::col("id").eq(2)).update(values! { tags: r#"{"items":[]}"# }).await?;
        for row in [
            values! { id: 5, user_id: 1, title: "SQL NULL", tags: None::<String> },
            values! { id: 6, user_id: 1, title: "Present key", tags: r#"{"flag":"set","items":["rust"]}"# },
            values! { id: 7, user_id: 1, title: "Other item", tags: r#"{"items":["graphql"]}"# },
            values! { id: 8, user_id: 1, title: "Missing paths", tags: "{}" },
            values! { id: 9, user_id: 1, title: "Hidden match", status: "hidden", tags: r#"{"flag":null,"items":["rust","tips"]}"# },
            values! { id: 10, user_id: 1, title: "Deleted match", deleted_at: "2026-01-01 00:00:00", tags: r#"{"flag":null,"items":["rust","tips"]}"# },
            values! { id: 11, user_id: 2, title: "Other parent", tags: r#"{"flag":null,"items":["rust","tips"]}"# },
            values! { id: 12, user_id: 1, title: "Hidden negative", status: "hidden", tags: r#"{"items":[]}"# },
            values! { id: 13, user_id: 1, title: "Deleted negative", deleted_at: "2026-01-01 00:00:00", tags: r#"{"items":[]}"# },
        ] {
            db::table("posts").insert(row).await?;
        }
        Ok::<_, laravel::Error>(())
    }).await.unwrap();

    // Fixed row oracles distinguish JSON null, an absent path, SQL NULL, and empty arrays.
    // Negated membership is NOT EXISTS on SQLite; a SQL-NULL document has no matching item.
    let cases: [(&str, &str, Value, &[&str]); 12] = [
        ("tags->flag", "JSON_CONTAINS_KEY", Value::Null, &["1", "6"]),
        (
            "tags->flag",
            "JSON_DOESNT_CONTAIN_KEY",
            Value::Null,
            &["2", "5", "7", "8"],
        ),
        ("tags->items", "JSON_LENGTH_EQ", json!(0), &["2"]),
        ("tags->items", "JSON_LENGTH_NEQ", json!(0), &["1", "6", "7"]),
        ("tags->items", "JSON_LENGTH_LT", json!(2), &["2", "6", "7"]),
        ("tags->items", "JSON_LENGTH_GT", json!(1), &["1"]),
        ("tags->items", "JSON_LENGTH_LTE", json!(1), &["2", "6", "7"]),
        ("tags->items", "JSON_LENGTH_GTE", json!(2), &["1"]),
        ("tags->items", "JSON_CONTAINS", json!("rust"), &["1", "6"]),
        (
            "tags->items",
            "JSON_DOESNT_CONTAIN",
            json!("rust"),
            &["2", "5", "7", "8"],
        ),
        ("tags->items", "JSON_CONTAINS", json!(["rust", "tips"]), &["1"]),
        (
            "tags->items",
            "JSON_DOESNT_CONTAIN",
            json!(["rust", "tips"]),
            &["2", "5", "6", "7", "8"],
        ),
    ];
    for (column, operator, value, expected_ids) in cases {
        let mut filter = json!({"column": column, "operator": operator});
        if !value.is_null() {
            filter["value"] = value.clone();
        }
        let literal = if value.is_null() {
            format!("{{column: {column:?}, operator: {operator}}}")
        } else {
            format!("{{column: {column:?}, operator: {operator}, value: {value}}}")
        };
        // Include a page beyond every result: totals must survive an empty data page.
        for page in [1_usize, 2, 4] {
            for variables in [false, true] {
                let response = if variables {
                    app.graphql_with(
                        "query ($where: WhereConditions, $page: Int!) { posts(where: $where, first: 2, page: $page) { data { id } paginatorInfo { total count currentPage } } }",
                        json!({"where": filter, "page": page}),
                    ).await
                } else {
                    app.graphql(&format!(
                        "{{ posts(where: {literal}, first: 2, page: {page}) {{ data {{ id }} paginatorInfo {{ total count currentPage }} }} }}"
                    )).await
                };
                response.assert_ok().assert_graphql_ok();
                let rows: Vec<_> = expected_ids
                    .iter()
                    .skip((page - 1) * 2)
                    .take(2)
                    .map(|id| json!({"id": id}))
                    .collect();
                assert_eq!(
                    response.json()["data"]["posts"],
                    json!({"data": rows, "paginatorInfo": {
                        "total": expected_ids.len(), "count": rows.len(), "currentPage": page
                    }}),
                    "{operator} {column}, variables={variables}, page={page}"
                );
            }
        }
    }
}

#[laravel::test]
async fn same_parent_eager_rows_and_count_have_independent_sql_predicates() {
    for batching in ["true", "false"] {
        let lighthouse = common::lighthouse()
            .schema_sdl(
                r#"type Query { user(id: ID! @eq): User @find }
                type User {
                    id: ID!
                    posts: [Post!]! @hasMany
                    summary: Summary! @with(relation: "posts", scopes: ["publishedOnly"])
                        @withCount(relation: "posts") @method(name: "postSummary")
                }
                type Summary { ids: [ID!]! total: Int! }
                type Post { id: ID! }"#,
            )
            .global_scope("Post", "visible", |query| {
                query.filter(Condition::compare("status", Operator::Ne, "hidden"));
            })
            .scope("Post", "publishedOnly", |query, _| {
                query.where_eq("published", true);
                query.order_by("id", false);
            })
            .method("User", "postSummary", |row, _| {
                let ids: Vec<_> = row["posts"]
                    .as_array()
                    .expect("eager rows precede the method")
                    .iter()
                    .map(|post| post["id"].clone())
                    .collect();
                let total = row["posts_count"]
                    .as_u64()
                    .expect("independent count precedes the method");
                Ok(json!({"ids": ids, "total": total}))
            });
        let app = common::app_from(
            common::configure_with(
                LighthouseServiceProvider::new(lighthouse)
                    .model::<common::User>()
                    .model::<common::Post>(),
            )
            .with_env("LIGHTHOUSE_BATCHLOAD_RELATIONS", batching),
        )
        .await;
        app.scope(async || {
            for row in [
                values! { user_id: 1, title: "Hidden", published: true, status: "hidden" },
                values! { user_id: 1, title: "Deleted", published: true, deleted_at: "2026-01-01 00:00:00" },
            ] {
                db::table("posts").insert(row).await?;
            }
            Ok::<_, laravel::Error>(())
        })
        .await
        .unwrap();
        app.graphql("{ __typename }").await.assert_graphql_ok();
        let reads = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&reads);
        app.scope(async || {
            db::listen(move |info| {
                if info.read {
                    recorded.lock().unwrap().push(info.sql.clone());
                }
            });
        })
        .await;

        // An empty parent must still load both relations, with its own foreign-key predicate.
        for (parent, ids, total) in [(1, json!(["1"]), 2), (3, json!([]), 0)] {
            reads.lock().unwrap().clear();
            let response = app
                .graphql(&format!("{{ user(id: {parent}) {{ summary {{ ids total }} }} }}"))
                .await;
            response.assert_ok().assert_graphql_ok();
            assert_eq!(
                response.json()["data"]["user"]["summary"],
                json!({"ids": ids, "total": total})
            );
            let sql = std::mem::take(&mut *reads.lock().unwrap());
            assert_eq!(
                sql.len(),
                3,
                "one parent read plus two independent eager reads: batching={batching}: {sql:?}"
            );
            let posts: Vec<_> = sql.iter().filter(|sql| sql.contains("posts")).collect();
            assert_eq!(posts.len(), 2, "{sql:?}");
            assert_eq!(
                posts.iter().filter(|sql| sql.contains("published")).count(),
                1,
                "row scope must not leak into the count: {sql:?}"
            );
            for statement in posts {
                assert!(statement.contains("user_id"), "parent fence: {statement}");
                assert!(statement.contains("status"), "global scope: {statement}");
                assert!(statement.contains("deleted_at"), "soft-delete scope: {statement}");
            }
        }
    }
}

#[laravel::test]
async fn native_sql_null_through_rename_uses_the_declared_list_boundary() {
    for (list_type, expected_items) in [
        ("[Post]!", json!([{"id": "1", "text": "Borrow wisely"}, null])),
        ("[Post!]", Value::Null),
    ] {
        let lighthouse = common::lighthouse().schema_sdl(format!(
            r#"type Query {{
                posts: {list_type} @all @where(key: "user_id", value: 1) @orderBy(column: "id", direction: ASC)
                total: Int! @count(model: "Post") @where(key: "user_id", value: 1)
            }}
            type Post {{ id: ID! body: String requiredBody: String! @rename(attribute: "body") }}"#
        ));
        let app = common::app_from(common::configure_with(
            LighthouseServiceProvider::new(lighthouse).model::<common::Post>(),
        ))
        .await;
        let response = app.graphql("{ items: posts { id text: requiredBody } total }").await;
        response.assert_ok();
        let body = response.json();
        assert_eq!(
            body["data"],
            json!({"items": expected_items, "total": 2}),
            "{list_type}: {body}"
        );
        let errors = body["errors"].as_array().expect("a SQL NULL cannot complete String!");
        assert_eq!(errors.len(), 1, "{list_type}: {body}");
        assert_eq!(errors[0]["path"], json!(["items", 1, "text"]), "{list_type}: {body}");
        // The same stored SQL NULL is valid through the nullable field; no fixture repair or schema rebuild.
        app.graphql("{ items: posts { id body } total }")
            .await
            .assert_graphql_ok()
            .assert_json_path(
                "data",
                json!({"items": [{"id": "1", "body": "Borrow wisely"}, {"id": "2", "body": null}], "total": 2}),
            );
    }
}

#[laravel::test]
async fn native_sql_null_rename_root_failure_and_skipped_leaf_recover_on_same_schema() {
    let lighthouse = common::lighthouse().schema_sdl(
        r#"type Query {
            posts: [Post!]! @all @where(key: "user_id", value: 1) @orderBy(column: "id", direction: ASC)
            total: Int! @count(model: "Post") @where(key: "user_id", value: 1)
        }
        type Post { id: ID! body: String requiredBody: String! @rename(attribute: "body") }"#,
    );
    let app = common::app_from(common::configure_with(
        LighthouseServiceProvider::new(lighthouse).model::<common::Post>(),
    ))
    .await;
    let query = r#"query ($show: Boolean!) {
        items: posts { id text: requiredBody @include(if: $show) }
        total
    }"#;

    for show in [false, true, false] {
        let response = app.graphql_with(query, json!({"show": show})).await;
        response.assert_ok();
        if show {
            let body = response.json();
            assert_eq!(body.get("data"), Some(&Value::Null), "{body}");
            let errors = body["errors"]
                .as_array()
                .expect("the included SQL NULL cannot complete String!");
            assert_eq!(errors.len(), 1, "{body}");
            assert_eq!(errors[0]["path"], json!(["items", 1, "text"]), "{body}");
        } else {
            response
                .assert_graphql_ok()
                .assert_json_path("data", json!({"items": [{"id": "1"}, {"id": "2"}], "total": 2}));
        }
    }

    // A failed required completion must not poison later requests on the same schema.
    app.graphql("{ items: posts { id body } total }")
        .await
        .assert_ok()
        .assert_graphql_ok()
        .assert_json_path(
            "data",
            json!({
                "items": [
                    {"id": "1", "body": "Borrow wisely"},
                    {"id": "2", "body": null}
                ],
                "total": 2
            }),
        );
}

#[laravel::test]
async fn registered_json_key_and_negation_keep_scoped_page_totals() {
    let lighthouse = common::lighthouse()
        .schema_sdl(
            r#"type Query {
                rows(where: _ @whereConditions): [Post!]! @all
                    @where(key: "user_id", value: 1) @orderBy(column: "id", direction: ASC)
                total(where: _ @whereConditions): Int! @count(model: "Post")
                    @where(key: "user_id", value: 1)
                posts(where: _ @whereConditions): [Post!]! @paginate(defaultCount: 1)
                    @where(key: "user_id", value: 1) @orderBy(column: "id", direction: ASC)
            }
            type Post { id: ID! }"#,
        )
        .where_operator("FLAG_KEY", |column, value| {
            if column != "tags->flag" {
                return Err(laravel_lighthouse::Error::client("FLAG_KEY requires tags->flag."));
            }
            let negate = value
                .and_then(Value::as_bool)
                .ok_or_else(|| laravel_lighthouse::Error::client("FLAG_KEY requires a Boolean value."))?;
            let condition = Condition::JsonHasKey { column: column.into() };
            Ok(if negate {
                Condition::Not(Box::new(condition))
            } else {
                condition
            })
        })
        .global_scope("Post", "visible", |query| {
            query.filter(Condition::compare("status", Operator::Ne, "hidden"));
        });
    let app = common::app_from(common::configure_with(
        LighthouseServiceProvider::new(lighthouse).model::<common::Post>(),
    ))
    .await;
    app.scope(async || {
        db::table("posts").filter(db::col("id").eq(1)).update(values! { tags: r#"{"flag":null}"# }).await?;
        db::table("posts").filter(db::col("id").eq(2)).update(values! { tags: "{}" }).await?;
        for row in [
            values! { id: 5, user_id: 1, title: "SQL NULL", tags: None::<String> },
            values! { id: 6, user_id: 1, title: "Present value", tags: r#"{"flag":"set"}"# },
            values! { id: 9, user_id: 1, title: "Hidden positive", status: "hidden", tags: r#"{"flag":null}"# },
            values! { id: 10, user_id: 1, title: "Deleted positive", deleted_at: "2026-01-01 00:00:00", tags: r#"{"flag":null}"# },
            values! { id: 11, user_id: 2, title: "Other parent positive", tags: r#"{"flag":null}"# },
            values! { id: 12, user_id: 1, title: "Hidden negative", status: "hidden", tags: "{}" },
            values! { id: 13, user_id: 1, title: "Deleted negative", deleted_at: "2026-01-01 00:00:00", tags: "{}" },
            values! { id: 14, user_id: 2, title: "Other parent negative", tags: "{}" },
        ] {
            db::table("posts").insert(row).await?;
        }
        Ok::<_, laravel::Error>(())
    }).await.unwrap();

    // Key existence is two-valued: JSON-null is present; missing and SQL-NULL documents are not.
    for (negate, expected_rows, first, second) in [
        (
            false,
            json!([{"id":"1"},{"id":"6"}]),
            json!([{"id":"1"}]),
            json!([{"id":"6"}]),
        ),
        (
            true,
            json!([{"id":"2"},{"id":"5"}]),
            json!([{"id":"2"}]),
            json!([{"id":"5"}]),
        ),
    ] {
        for (page, expected_page, count) in [(1, first, 1), (2, second, 1), (4, json!([]), 0)] {
            for variable in [false, true] {
                let response = if variable {
                    app.graphql_with(
                        r#"query($where: WhereConditions, $page: Int!) {
                            rows(where: $where) { id }
                            total(where: $where)
                            posts(where: $where, first: 1, page: $page) {
                                data { id } paginatorInfo { total count currentPage }
                            }
                        }"#,
                        json!({"where":{"column":"tags->flag","operator":"FLAG_KEY","value":negate},"page":page}),
                    )
                    .await
                } else {
                    let filter = format!("{{column: \"tags->flag\", operator: FLAG_KEY, value: {negate}}}");
                    app.graphql(&format!(
                        "{{ rows(where: {filter}) {{ id }} total(where: {filter}) \
                         posts(where: {filter}, first: 1, page: {page}) \
                         {{ data {{ id }} paginatorInfo {{ total count currentPage }} }} }}"
                    ))
                    .await
                };
                response.assert_ok().assert_graphql_ok();
                assert_eq!(
                    response.json(),
                    json!({"data":{
                        "rows":expected_rows,
                        "total":2,
                        "posts":{"data":expected_page,"paginatorInfo":{"total":2,"count":count,"currentPage":page}}
                    }}),
                    "negate={negate}, variable={variable}, page={page}"
                );
            }
        }
    }
}
