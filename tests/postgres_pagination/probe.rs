//! Edge cases where a batched page could differ from the page of an individual query.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use laravel::db;
use laravel::testing::prelude::*;
use laravel_lighthouse::query::{Condition, TextPosition};
use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider, MakesGraphQLRequests};
use serde_json::Value as Json;

use super::{app_with_session, reads};

/// Siblings fail in any order, and the debug message quotes the statement that ran.
fn comparable(mut response: Json) -> Json {
    if let Some(errors) = response.get_mut("errors").and_then(Json::as_array_mut) {
        for error in errors.iter_mut() {
            if let Some(error) = error.as_object_mut() {
                error.remove("extensions");
            }
        }
        errors.sort_by_key(|error| error["path"].to_string());
    }
    response
}

/// The same schema with batching on and off, sharing one database.
struct Pair {
    batched: Application,
    individual: Application,
    count: Arc<AtomicUsize>,
}

impl Pair {
    async fn new(provider: impl Fn() -> Lighthouse, pool: u32) -> Self {
        Self::with_session(provider, pool, &[]).await
    }

    async fn with_session(provider: impl Fn() -> Lighthouse, pool: u32, session: &'static [&'static str]) -> Self {
        let batched = app_with_session(LighthouseServiceProvider::new(provider()), "true", pool, session).await;
        let individual = app_with_session(LighthouseServiceProvider::new(provider()), "false", pool, session).await;
        let count = reads(&batched).await;
        Self {
            batched,
            individual,
            count,
        }
    }

    async fn run(&self, statements: &[&'static str]) {
        self.batched
            .scope(async || {
                let connection = db::default_connection()?;
                for sql in statements {
                    connection.query(*sql).unprepared().await?;
                }
                Ok::<_, laravel::Error>(())
            })
            .await
            .unwrap();
    }

    /// Compare whole responses, errors included. Return the batched response and its reads.
    async fn same(&self, query: &str) -> (Json, usize) {
        let expected = comparable(self.individual.graphql(query).await.json());
        // The first request also discovers the columns and keys of each table. After a new index
        // it only notices the change, and the second reads the layout again.
        for _ in 0..2 {
            let warm = comparable(self.batched.graphql(query).await.json());
            assert_eq!(warm, expected, "{query}");
        }
        self.count.store(0, Ordering::Relaxed);
        let actual = comparable(self.batched.graphql(query).await.json());
        let reads = self.count.load(Ordering::Relaxed);
        assert_eq!(actual, expected, "{query}");
        (actual, reads)
    }

    async fn same_data(&self, query: &str) -> usize {
        let (response, reads) = self.same(query).await;
        assert!(response.get("errors").is_none(), "{query}: {response}");
        reads
    }

    /// The root list and one statement for all pages.
    async fn batches(&self, query: &str) {
        let reads = self.same_data(query).await;
        assert_eq!(reads, 2, "{query}");
    }
}

fn keys_schema() -> Lighthouse {
    let relations: String = ["ASC", "DESC"]
        .iter()
        .flat_map(|direction| {
            ["PAGINATOR", "SIMPLE", "CONNECTION"].map(|kind| {
                format!(
                    "{kind}_{direction}(trashed: Trashed @trashed): [Child!]! \
                     @hasMany(foreignKey: \"parent_id\", scopes: [\"listed\"], type: {kind}) \
                     @orderBy(column: \"id\", direction: {direction})\n"
                )
            })
        })
        .collect();
    Lighthouse::new()
        .model_table("Parent", "probe_key_parents", "id")
        .model_table("Child", "groups", "id")
        .scope("Child", "listed", |query, _| {
            query.filter(Condition::is_in("order", vec![1.into(), 2.into(), Json::Null]));
            query.filter(Condition::Null {
                column: "key".into(),
                negate: false,
            });
        })
        .schema_sdl(format!(
            "type Query {{ parents: [Parent!]! @all @orderBy(column: \"id\") }}
             type Parent {{ id: ID! {relations} }}
             type Child {{ id: ID! order: Int }}"
        ))
}

// Negative, zero and 64-bit keys, NULL foreign keys, reserved names, a filter with
// NULL in its list, and every page around the end, with and without the index.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn extreme_keys_and_page_edges_match() {
    let pair = Pair::new(keys_schema, 4).await;
    pair.run(&[
        "CREATE TABLE probe_key_parents (id BIGINT PRIMARY KEY)",
        "INSERT INTO probe_key_parents VALUES (-9223372036854775808),(-5),(0),(1),(2),(3),(4),(5),(6),
            (3000000000),(9223372036854775807)",
        "CREATE TABLE groups (id BIGINT PRIMARY KEY, parent_id BIGINT, \"order\" INT,
            key INT, parent INT, n INT, deleted_at TIMESTAMP)",
        "INSERT INTO groups (id, parent_id, \"order\", key, parent, n, deleted_at) VALUES
            (-3,-5,1,NULL,9,9,NULL),(-2,-5,2,NULL,8,8,NULL),(0,0,1,NULL,7,7,NULL),(1,0,1,NULL,6,6,NULL),
            (2,0,2,NULL,5,5,NULL),(3,1,1,NULL,4,4,NULL),(4,1,3,NULL,3,3,NULL),(5,1,NULL,NULL,2,2,NULL),
            (6,2,1,1,1,1,NULL),(7,3,1,NULL,1,1,'2026-01-01'),(8,3,1,NULL,1,1,NULL),
            (9,NULL,1,NULL,1,1,NULL),(10,NULL,1,NULL,1,1,NULL),
            (11,3000000000,1,NULL,1,1,NULL),(12,3000000000,1,NULL,1,1,NULL),
            (13,3000000000,1,NULL,1,1,NULL),(14,3000000000,2,NULL,1,1,NULL),
            (15,9223372036854775807,1,NULL,1,1,NULL),(16,-9223372036854775808,1,NULL,1,1,NULL),
            (9223372036854775807,-9223372036854775808,1,NULL,1,1,NULL)",
    ])
    .await;
    for change in [
        None,
        Some("CREATE INDEX probe_parent ON groups (parent_id)"),
        // Keys outside the column's range match nothing instead of failing.
        Some("DELETE FROM groups WHERE abs(parent_id::numeric) > 2147483647"),
        Some("ALTER TABLE groups ALTER parent_id TYPE INT"),
    ] {
        if let Some(sql) = change {
            pair.run(&[sql]).await;
        }
        for direction in ["ASC", "DESC"] {
            for trashed in ["WITHOUT", "WITH", "ONLY"] {
                for first in 0..=4 {
                    for page in 1..=3 {
                        for kind in ["PAGINATOR", "SIMPLE"] {
                            let info = if kind == "SIMPLE" { "" } else { "total lastPage" };
                            let reads = pair
                                .same_data(&format!(
                                    "{{ parents {{ id {kind}_{direction}(trashed: {trashed}, first: {first}, page: {page}) {{
                                        data {{ id order }} paginatorInfo {{ count hasMorePages {info} }} }} }} }}"
                                ))
                                .await;
                            assert!(reads <= 2, "{reads} reads, {change:?}");
                        }
                    }
                    pair.batches(&format!(
                        "{{ parents {{ CONNECTION_{direction}(trashed: {trashed}, first: {first}, after: \"MQ==\") {{
                            edges {{ cursor node {{ id }} }} pageInfo {{ total count hasNextPage }} }} }} }}"
                    ))
                    .await;
                }
            }
        }
    }
}

// UUID keys match whatever their case, and text keys need every quoting rule of an array.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn uuid_and_text_keys_match() {
    let schema = || {
        Lighthouse::new()
            .model_table("Parent", "probe_string_parents", "id")
            .model_table("Child", "probe_string_children", "id")
            .schema_sdl(
                r#"type Query { parents: [Parent!]! @all @orderBy(column: "id") }
                type Parent {
                    id: ID!
                    byUuid: [Child!]! @hasMany(localKey: "uuid", foreignKey: "parent_uuid", type: PAGINATOR) @orderBy(column: "id")
                    byText: [Child!]! @hasMany(localKey: "name", foreignKey: "parent_name", type: PAGINATOR) @orderBy(column: "id", direction: DESC)
                    linked: [Child!]! @belongsToMany(table: "probe_string_links", foreignPivotKey: "parent_name", relatedPivotKey: "child_id", parentKey: "name", type: PAGINATOR) @orderBy(column: "id")
                }
                type Child { id: ID! parent_name: String pivot: Link }
                type Link { note: String }"#,
            )
    };
    let pair = Pair::new(schema, 4).await;
    pair.run(&[
        "CREATE TABLE probe_string_parents (id INT PRIMARY KEY, uuid TEXT, name TEXT)",
        r#"INSERT INTO probe_string_parents VALUES
            (1, 'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11', 'plain'), (2, 'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', ''),
            (3, '00000000-0000-0000-0000-000000000000', 'NULL'), (4, NULL, NULL),
            (5, 'ffffffff-ffff-ffff-ffff-ffffffffffff', 'a"b\c,{d}'), (6, NULL, ' padded '), (7, NULL, 'İğne ß'),
            (8, NULL, 'Plain'), (9, NULL, '007'), (10, NULL, E'line\nbreak')"#,
        "CREATE TABLE probe_string_children (id UUID PRIMARY KEY DEFAULT gen_random_uuid(), parent_uuid UUID, parent_name VARCHAR(40))",
        "INSERT INTO probe_string_children (parent_uuid, parent_name)
            SELECT uuid::uuid, name FROM probe_string_parents, generate_series(1, 3)",
        "CREATE TABLE probe_string_links (parent_name TEXT, child_id UUID, note TEXT)",
        "INSERT INTO probe_string_links SELECT parent_name, id, 'note ' || id FROM probe_string_children",
    ])
    .await;
    for index in [false, true] {
        if index {
            pair.run(&[
                "CREATE INDEX probe_uuid ON probe_string_children (parent_uuid)",
                "CREATE INDEX probe_text ON probe_string_children (parent_name)",
                "CREATE INDEX probe_link ON probe_string_links (parent_name)",
            ])
            .await;
        }
        for field in ["byUuid", "byText", "linked"] {
            let pivot = if field == "linked" { "pivot { note }" } else { "" };
            for page in 1..=3 {
                pair.batches(&format!(
                    "{{ parents {{ {field}(first: 2, page: {page}) {{ data {{ id parent_name {pivot} }} paginatorInfo {{ total }} }} }} }}"
                ))
                .await;
            }
        }
    }
    // A text that is no UUID, or an integer for a text column, fails on its own parent only.
    pair.run(&["UPDATE probe_string_parents SET uuid = 'no uuid', name = '7' WHERE id = 6"])
        .await;
    for field in ["byUuid", "byText"] {
        let (response, _) = pair
            .same(&format!("{{ parents {{ {field}(first: 2) {{ data {{ id }} }} }} }}"))
            .await;
        assert!(response.get("errors").is_some());
    }
}

// PostgreSQL sorts NULL last in ascending order and first in descending order.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn nulls_and_ties_in_the_sort_columns_match() {
    let relations: String = [("ASC", "ASC"), ("DESC", "ASC"), ("ASC", "DESC"), ("DESC", "DESC")]
        .iter()
        .flat_map(|(rank, id)| {
            ["PAGINATOR", "SIMPLE"].map(|kind| {
                let order = format!(
                    "@orderBy(column: \"rank\", direction: {rank}) @orderBy(column: \"name\", direction: {id}) @orderBy(column: \"id\", direction: {id})"
                );
                format!(
                    "{kind}_{rank}_{id}: [Child!]! @hasMany(foreignKey: \"parent_id\", type: {kind}) {order}
                     via_{kind}_{rank}_{id}: [Child!]! @belongsToMany(table: \"probe_null_links\", foreignPivotKey: \"parent_id\", relatedPivotKey: \"child_id\", type: {kind}) {order}\n"
                )
            })
        })
        .collect();
    let schema = || {
        Lighthouse::new()
            .model_table("Parent", "probe_null_parents", "id")
            .model_table("Child", "probe_null_children", "id")
            .schema_sdl(format!(
                "type Query {{ parents: [Parent!]! @all @orderBy(column: \"id\") }}
                 type Parent {{ id: ID! {relations} }}
                 type Child {{ id: ID! rank: Int name: String }}"
            ))
    };
    let pair = Pair::new(schema, 4).await;
    pair.run(&[
        "CREATE TABLE probe_null_parents (id INT PRIMARY KEY)",
        "INSERT INTO probe_null_parents SELECT generate_series(1, 9)",
        "CREATE TABLE probe_null_children (id INT PRIMARY KEY, parent_id INT, rank INT, name TEXT)",
        "INSERT INTO probe_null_children SELECT g, 1 + g % 8, nullif(g % 5, 0), (ARRAY['b', 'B', 'a', NULL, 'ä', '_'])[1 + g % 6]
            FROM generate_series(1, 80) g",
        "CREATE TABLE probe_null_links (parent_id INT, child_id INT)",
        "INSERT INTO probe_null_links SELECT parent_id, id FROM probe_null_children",
    ])
    .await;
    for index in [false, true] {
        if index {
            pair.run(&[
                "CREATE INDEX probe_null ON probe_null_children (parent_id, rank, name, id)",
                "CREATE INDEX probe_null_link ON probe_null_links (parent_id)",
            ])
            .await;
        }
        for order in ["ASC_ASC", "DESC_ASC", "ASC_DESC", "DESC_DESC"] {
            for page in 1..=4 {
                for field in ["PAGINATOR", "SIMPLE", "via_PAGINATOR", "via_SIMPLE"] {
                    pair.batches(&format!(
                        "{{ parents {{ {field}_{order}(first: 3, page: {page}) {{ data {{ id rank name }} paginatorInfo {{ count hasMorePages }} }} }} }}"
                    ))
                    .await;
                }
            }
        }
    }
}

const PIVOT_COLUMNS: [&str; 22] = [
    "key", "kind", "price", "amount", "ratio", "at", "local", "on", "time", "doc", "docb", "raw", "code", "flag",
    "big", "label", "uuid", "tags", "numbers", "address", "span", "id",
];

fn types_schema() -> Lighthouse {
    let columns = PIVOT_COLUMNS.map(|name| format!("{name}: JSON")).join(" ");
    Lighthouse::new()
        .model_table("Parent", "probe_type_parents", "id")
        .model_table("Page", "page", "id")
        .schema_sdl(format!(
            r#"scalar JSON
            type Query {{ parents: [Parent!]! @all @orderBy(column: "id") }}
            type Parent {{
                id: ID!
                pages: [Page!]! @belongsToMany(table: "links", foreignPivotKey: "parent_id", relatedPivotKey: "page_id", type: PAGINATOR)
                    @orderBy(column: "id")
                simple: [Page!]! @belongsToMany(relation: "pages", table: "links", foreignPivotKey: "parent_id", relatedPivotKey: "page_id", type: SIMPLE)
                    @orderBy(column: "id", direction: DESC)
                owned: [Page!]! @hasMany(foreignKey: "owner_id", type: PAGINATOR) @orderBy(column: "id")
            }}
            type Page {{ id: ID! doc: JSON kind: JSON tags: JSON twice: JSON pivot: Link }}
            type Link {{ {columns} }}"#
        ))
}

// The derived tables keep every column's type, and the tables share their names with the
// aliases of the batch. Repeated links appear on, before and after the visible page.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn pivot_and_model_column_types_match() {
    let pair = Pair::new(types_schema, 4).await;
    pair.run(&[
        "CREATE TYPE probe_kind AS ENUM ('b', 'a')",
        "CREATE DOMAIN probe_price AS NUMERIC(20,4) CHECK (VALUE >= 0)",
        "CREATE TABLE probe_type_parents (id INT PRIMARY KEY)",
        "INSERT INTO probe_type_parents SELECT generate_series(1, 8)",
        "CREATE TABLE page (id SMALLINT PRIMARY KEY, owner_id INT, doc JSONB, kind probe_kind, tags TEXT[],
            twice INT GENERATED ALWAYS AS (id * 2) STORED)",
        r#"INSERT INTO page VALUES (1,1,'{"a": [1, 2.50]}','a','{x,NULL}'),(2,1,'[]','b','{}'),(3,2,NULL,NULL,NULL)"#,
        "CREATE TABLE links (id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, parent_id INT NOT NULL, page_id BIGINT,
            key INT, kind probe_kind, price probe_price, amount NUMERIC, ratio REAL, at TIMESTAMPTZ, local TIMESTAMP(3),
            \"on\" DATE, time TIME(3), doc JSON, docb JSONB, raw BYTEA, code CHAR(4), flag BOOLEAN, big BIGINT,
            label TEXT, uuid UUID, tags TEXT[], numbers INT[], address INET, span INTERVAL)",
        r#"INSERT INTO links (parent_id,page_id,key,kind,price,amount,ratio,at,local,"on",time,doc,docb,raw,code,flag,big,label,uuid,tags,numbers,address,span) VALUES
            (1,1,1,'a',12.34,1e30,0.1,'2026-01-02 03:04:05.123456+03','2026-01-02 03:04:05.12','2026-01-02','03:04:05.120',
             '{"a": 1.50,  "a": 2}','{"b": 1.50, "a": null}','\x00ff','a',TRUE,9223372036854775807,'one',
             'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11','{a,"b,c",NULL}','{{1,2},{3,4}}','10.0.0.1/8','1 day 02:00'),
            (1,2,2,'b',5,'NaN','Infinity','infinity','-infinity',NULL,'23:59:59','[1]','"text"','\x41','b ',FALSE,5,'two',NULL,'{}','{}','::1','0'),
            (2,3,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL)"#,
    ])
    .await;
    let columns = PIVOT_COLUMNS.join(" ");
    for index in [false, true] {
        if index {
            pair.run(&[
                "CREATE INDEX probe_owner ON page (owner_id)",
                "CREATE INDEX probe_links ON links (parent_id)",
            ])
            .await;
        }
        for first in 1..=2 {
            for page in 1..=2 {
                for field in ["pages", "simple"] {
                    pair.batches(&format!(
                        "{{ parents {{ {field}(first: {first}, page: {page}) {{
                            data {{ id doc kind tags twice pivot {{ {columns} }} }} paginatorInfo {{ hasMorePages }} }} }} }}"
                    ))
                    .await;
                }
            }
        }
        pair.batches("{ parents { owned(first: 2) { data { id doc kind tags twice } paginatorInfo { total } } } }")
            .await;
    }

    // A NULL link, links to a missing model, and repeats around each page edge.
    pair.run(&[
        "INSERT INTO page (id) VALUES (4),(5)",
        "INSERT INTO links (parent_id,page_id,label) VALUES (1,NULL,'null'),(1,99,'missing'),(1,99999999999,'large'),(1,2,'two again'),
            (3,1,'a'),(3,2,'b'),(3,2,'b'),(3,3,'c'),(3,4,'d'),(4,5,'e'),(4,5,'e'),(4,5,'e')",
    ])
    .await;
    for index in [true, false] {
        if !index {
            pair.run(&["DROP INDEX probe_links"]).await;
        }
        for first in 1..=4 {
            for page in 1..=4 {
                for field in ["pages", "simple"] {
                    let info = if field == "simple" { "" } else { "total lastPage" };
                    pair.same_data(&format!(
                        "{{ parents {{ {field}(first: {first}, page: {page}) {{
                            data {{ id pivot {{ label }} }} paginatorInfo {{ count hasMorePages {info} }} }} }} }}"
                    ))
                    .await;
                }
            }
        }
    }
}

// A through key shared by several rows, and soft deletes on both sides of the relation.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn shared_through_keys_and_soft_deletes_match() {
    let schema = || {
        Lighthouse::new()
            .model_table("Parent", "probe_through_parents", "id")
            .model_table("Author", "probe_through_authors", "id")
            .model_table("Post", "probe_through_posts", "id")
            .schema_sdl(
                r#"type Query { parents: [Parent!]! @all @orderBy(column: "id") }
                type Parent {
                    id: ID!
                    posts(trashed: Trashed @trashed): [Post!]! @hasManyThrough(through: "Author", firstKey: "parent_id", secondKey: "code", secondLocalKey: "code", type: PAGINATOR)
                        @orderBy(column: "id")
                }
                type Author { id: ID! }
                type Post { id: ID! }"#,
            )
    };
    let pair = Pair::new(schema, 4).await;
    pair.run(&[
        "CREATE TABLE probe_through_parents (id BIGINT PRIMARY KEY)",
        "INSERT INTO probe_through_parents SELECT generate_series(1, 8)",
        "CREATE TABLE probe_through_authors (id BIGINT PRIMARY KEY, parent_id BIGINT, code TEXT, deleted_at TIMESTAMP)",
        "CREATE TABLE probe_through_posts (id BIGINT PRIMARY KEY, code VARCHAR(8), deleted_at TIMESTAMP)",
        "INSERT INTO probe_through_authors VALUES (1,1,'7',NULL),(2,1,'7',NULL),(3,1,'8',NULL),(4,2,'-1',NULL),
            (5,3,'8','2026-01-01'),(6,3,'1',NULL),(7,4,NULL,NULL),(8,4,'07',NULL),(9,5,'8',NULL),(10,5,'x',NULL)",
        "INSERT INTO probe_through_posts VALUES (1,'7',NULL),(2,'7',NULL),(3,'8',NULL),(4,'8','2026-01-01'),
            (5,'-1',NULL),(6,'1',NULL),(7,'7',NULL),(8,NULL,NULL),(9,'x',NULL)",
    ])
    .await;
    for index in [false, true] {
        if index {
            pair.run(&[
                "CREATE INDEX probe_through_parent ON probe_through_authors (parent_id)",
                "CREATE INDEX probe_through_code ON probe_through_posts (code)",
            ])
            .await;
        }
        for page in 1..=7 {
            for (trashed, first) in [("WITHOUT", 1), ("WITH", 2), ("ONLY", 2)] {
                pair.same_data(&format!(
                    "{{ parents {{ posts(trashed: {trashed}, first: {first}, page: {page}) {{ data {{ id }} paginatorInfo {{ total }} }} }} }}"
                ))
                .await;
            }
        }
    }
}

fn owned_schema(table: &'static str, parents: &'static str) -> impl Fn() -> Lighthouse {
    move || {
        Lighthouse::new()
            .model_table("Parent", parents, "id")
            .model_table("Child", table, "id")
            .schema_sdl(
                r#"type Query { parents: [Parent!]! @all @orderBy(column: "id") }
                type Parent {
                    id: ID!
                    children(since: String @where(key: "on", operator: ">="), like: String @where(key: "body", operator: "like")): [Child!]
                        @hasMany(foreignKey: "parent_id", type: PAGINATOR) @orderBy(column: "id")
                    simple: [Child!]! @hasMany(foreignKey: "parent_id", type: SIMPLE) @orderBy(column: "id", direction: DESC)
                    full: [Child!]! @hasMany(foreignKey: "parent_id", type: PAGINATOR) @orderBy(column: "parent_id") @orderBy(column: "id")
                    missing: [Child!] @hasMany(foreignKey: "parent_id", type: PAGINATOR) @orderBy(column: "nope") @orderBy(column: "id")
                    internal(n: Int @where(key: "__lighthouse_n")): [Child!] @hasMany(foreignKey: "parent_id", type: SIMPLE) @orderBy(column: "id")
                    sorted: [Child!] @hasMany(foreignKey: "parent_id", type: SIMPLE) @orderBy(column: "__lighthouse_key") @orderBy(column: "id")
                }
                type Child { id: ID! body: String }"#,
            )
    }
}

// One pooled connection serves the loader and every retry. All keys are one parameter.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn one_connection_loads_more_than_a_thousand_parents() {
    let pair = Pair::new(owned_schema("probe_many", "probe_many_parents"), 1).await;
    pair.run(&[
        "CREATE TABLE probe_many_parents (id INT PRIMARY KEY)",
        "INSERT INTO probe_many_parents SELECT generate_series(1, 1500)",
        "CREATE TABLE probe_many (id INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, parent_id INT, body TEXT, \"on\" DATE)",
        "INSERT INTO probe_many (parent_id, body) SELECT p.id, b FROM probe_many_parents p, unnest(ARRAY['a', 'b']) b",
    ])
    .await;
    for index in [false, true] {
        if index {
            pair.run(&["CREATE INDEX ON probe_many (parent_id)"]).await;
        }
        for field in [
            "children(first: 1) { data { id body } paginatorInfo { total } }",
            "simple(first: 1) { data { id body } paginatorInfo { hasMorePages } }",
        ] {
            let reads = pair.same_data(&format!("{{ parents {{ {field} }} }}")).await;
            assert_eq!(reads, 3, "{field}");
        }
    }
}

// Ranking spills to disk with little memory. If the server forbids that, each parent's own
// queries still succeed.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn rows_larger_than_work_mem_match() {
    let schema = owned_schema("probe_large", "probe_large_parents");
    let small = Pair::with_session(&schema, 2, &["SET work_mem = '64kB'"]).await;
    small
        .run(&[
            "CREATE TABLE probe_large_parents (id INT PRIMARY KEY)",
            "INSERT INTO probe_large_parents SELECT generate_series(1, 10)",
            "CREATE TABLE probe_large (id INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, parent_id INT, body TEXT, doc JSONB, \"on\" DATE)",
            "INSERT INTO probe_large (parent_id, body, doc)
                SELECT id, repeat('x', 1000000), to_jsonb(repeat('y', 1000000)) FROM probe_large_parents, generate_series(1, 2)",
            // Rows below the TOAST threshold stay inline and fill the sort itself.
            "INSERT INTO probe_large (parent_id, body) SELECT id, repeat('z', 1500) FROM probe_large_parents, generate_series(1, 200)",
        ])
        .await;
    for index in [false, true] {
        if index {
            small
                .run(&["CREATE INDEX probe_large_parent ON probe_large (parent_id)"])
                .await;
        }
        for field in ["children", "simple"] {
            for page in [1, 100] {
                small
                    .batches(&format!(
                        "{{ parents {{ {field}(first: 2, page: {page}) {{ data {{ id body }} }} }} }}"
                    ))
                    .await;
            }
        }
    }
    small.run(&["DROP INDEX probe_large_parent"]).await;
    let limited = Pair::with_session(&schema, 2, &["SET work_mem = '64kB'", "SET temp_file_limit = '256kB'"]).await;
    let reads = limited
        .same_data("{ parents { children(first: 2) { data { id body } paginatorInfo { total } } } }")
        .await;
    assert!(reads > 20, "{reads} reads");
}

// Each layout breaks one assumption of the batch, so every parent keeps its own queries.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn unsupported_layouts_keep_individual_queries() {
    let setup = Pair::new(owned_schema("probe_layout_base", "probe_layout_parents"), 4).await;
    setup
        .run(&[
            "CREATE TABLE probe_layout_parents (id INT PRIMARY KEY)",
            "INSERT INTO probe_layout_parents SELECT generate_series(1, 8)",
            "CREATE TABLE probe_layout_base (id INT PRIMARY KEY, parent_id INT, body TEXT, \"on\" DATE)",
            "INSERT INTO probe_layout_base VALUES (1,1,'a',NULL),(2,1,'b',NULL),(3,2,'c',NULL)",
            "CREATE VIEW probe_layout_view AS SELECT * FROM probe_layout_base",
            "CREATE TABLE probe_layout_unkeyed AS SELECT * FROM probe_layout_base",
            "CREATE TABLE probe_layout_deferred (id INT PRIMARY KEY DEFERRABLE, parent_id INT, body TEXT, \"on\" DATE)",
            "INSERT INTO probe_layout_deferred SELECT * FROM probe_layout_base",
            "CREATE TABLE probe_layout_numeric (id INT PRIMARY KEY, parent_id NUMERIC, body TEXT, \"on\" DATE)",
            "INSERT INTO probe_layout_numeric VALUES (1,1.0,'a',NULL),(2,1.5,'b',NULL),(3,2,'c',NULL)",
            "CREATE TABLE probe_layout_inherited (LIKE probe_layout_base INCLUDING ALL)",
            "CREATE TABLE probe_layout_child () INHERITS (probe_layout_inherited)",
            "INSERT INTO probe_layout_inherited SELECT * FROM probe_layout_base",
            "INSERT INTO probe_layout_child VALUES (1,2,'same id',NULL)",
            "CREATE TABLE probe_layout_composite (id INT, parent_id INT, body TEXT, \"on\" DATE, PRIMARY KEY (id, parent_id))",
            "INSERT INTO probe_layout_composite SELECT * FROM probe_layout_base",
            "CREATE TABLE probe_layout_parts (LIKE probe_layout_composite INCLUDING ALL) PARTITION BY HASH (parent_id)",
            "CREATE TABLE probe_layout_part0 PARTITION OF probe_layout_parts FOR VALUES WITH (MODULUS 2, REMAINDER 0)",
            "CREATE TABLE probe_layout_part1 PARTITION OF probe_layout_parts FOR VALUES WITH (MODULUS 2, REMAINDER 1)",
            "INSERT INTO probe_layout_parts SELECT * FROM probe_layout_base",
        ])
        .await;
    for table in [
        "probe_layout_view",
        "probe_layout_unkeyed",
        "probe_layout_deferred",
        "probe_layout_numeric",
        "probe_layout_inherited",
        "probe_layout_composite",
        "probe_layout_parts",
    ] {
        let pair = Pair::new(owned_schema(table, "probe_layout_parents"), 4).await;
        let reads = pair
            .same_data("{ parents { children(first: 1) { data { id body } paginatorInfo { total } } } }")
            .await;
        assert_eq!(reads, 17, "{table}");
        // The whole composite key makes the order unique again.
        if matches!(table, "probe_layout_composite" | "probe_layout_parts") {
            pair.batches("{ parents { full(first: 1) { data { id body } paginatorInfo { total } } } }")
                .await;
        }
    }
}

// A nondeterministic collation and char(n) treat different texts as equal.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn inexact_text_keys_keep_individual_queries() {
    let pair = Pair::new(
        || {
            Lighthouse::new()
                .model_table("Parent", "probe_inexact_parents", "id")
                .model_table("Child", "probe_inexact_children", "id")
                .schema_sdl(
                    r#"type Query { parents: [Parent!]! @all @orderBy(column: "id") }
                    type Parent {
                        folded: [Child!]! @hasMany(localKey: "name", foreignKey: "folded", type: PAGINATOR) @orderBy(column: "id")
                        fixed: [Child!]! @hasMany(localKey: "name", foreignKey: "fixed", type: PAGINATOR) @orderBy(column: "id")
                        exact: [Child!]! @hasMany(localKey: "name", foreignKey: "exact", type: PAGINATOR) @orderBy(column: "id")
                    }
                    type Child { id: ID! }"#,
                )
        },
        4,
    )
    .await;
    pair.run(&[
        "CREATE COLLATION probe_folded (provider = icu, locale = 'und-u-ks-level2', deterministic = false)",
        "CREATE TABLE probe_inexact_parents (id INT PRIMARY KEY, name TEXT)",
        "INSERT INTO probe_inexact_parents VALUES (1,'a'),(2,'A'),(3,'a '),(4,'b')",
        "CREATE TABLE probe_inexact_children (id INT PRIMARY KEY, folded TEXT COLLATE probe_folded, fixed CHAR(4), exact TEXT COLLATE \"C\")",
        "INSERT INTO probe_inexact_children VALUES (1,'a','a','a'),(2,'A','A','A'),(3,'b','b','b')",
    ])
    .await;
    for (field, expected) in [("folded", 9), ("fixed", 9), ("exact", 2)] {
        let reads = pair
            .same_data(&format!(
                "{{ parents {{ {field}(first: 5) {{ data {{ id }} paginatorInfo {{ total }} }} }} }}"
            ))
            .await;
        assert_eq!(reads, expected, "{field}");
    }
}

// Grouped conditions, ranges and text matches keep their meaning next to the parent key.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn grouped_filters_match() {
    let range = |low: i64, high: i64, negate: bool| Condition::Between {
        column: "id".into(),
        low: low.into(),
        high: high.into(),
        negate,
    };
    let text = |position: TextPosition, value: &str| Condition::Text {
        column: "body".into(),
        position,
        value: value.into(),
    };
    let filters = [
        Condition::Any(vec![range(1, 5, false), text(TextPosition::Contains, "%")]),
        Condition::Not(Box::new(Condition::Any(vec![
            range(10, 20, false),
            text(TextPosition::StartsWith, "b"),
        ]))),
        Condition::All(vec![range(5, 9, true), text(TextPosition::EndsWith, "\\")]),
        Condition::Any(vec![]),
    ];
    for filter in filters {
        let schema = || {
            let filter = filter.clone();
            Lighthouse::new()
                .model_table("Parent", "probe_filter_parents", "id")
                .model_table("Child", "probe_filters", "id")
                .scope("Child", "listed", move |query, _| {
                    query.filter(filter.clone());
                })
                .schema_sdl(FILTERED)
        };
        let pair = Pair::new(schema, 4).await;
        pair.run(&[
            "CREATE TABLE IF NOT EXISTS probe_filter_parents (id INT PRIMARY KEY)",
            "INSERT INTO probe_filter_parents SELECT generate_series(1, 6) ON CONFLICT DO NOTHING",
            "CREATE TABLE IF NOT EXISTS probe_filters (id INT PRIMARY KEY, parent_id INT, body TEXT)",
            r"INSERT INTO probe_filters SELECT g, 1 + g % 5, (ARRAY['100%', 'bA', E'c\\', NULL])[1 + g % 4]
                FROM generate_series(1, 60) g ON CONFLICT DO NOTHING",
        ])
        .await;
        for field in ["children", "simple"] {
            for page in 1..=2 {
                pair.batches(&format!(
                    "{{ parents {{ {field}(first: 2, page: {page}) {{ data {{ id body }} paginatorInfo {{ hasMorePages }} }} }} }}"
                ))
                .await;
            }
        }
    }
}

const FILTERED: &str = r#"type Query { parents: [Parent!]! @all @orderBy(column: "id") }
    type Parent {
        children: [Child!]! @hasMany(foreignKey: "parent_id", scopes: ["listed"], type: PAGINATOR) @orderBy(column: "id")
        simple: [Child!]! @hasMany(foreignKey: "parent_id", scopes: ["listed"], type: SIMPLE) @orderBy(column: "id")
    }
    type Child { id: ID! body: String }"#;

// PostgreSQL rejects an invalid date and an unknown column. The batch must report the errors
// that the individual queries do.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn invalid_queries_report_the_same_errors() {
    let pair = Pair::new(owned_schema("probe_dates", "probe_date_parents"), 4).await;
    pair.run(&[
        "CREATE TABLE probe_date_parents (id INT PRIMARY KEY)",
        "INSERT INTO probe_date_parents SELECT generate_series(1, 8)",
        "CREATE TABLE probe_dates (id INT PRIMARY KEY, parent_id INT, body TEXT, \"on\" DATE)",
        "INSERT INTO probe_dates VALUES (1,1,'a','2026-01-01'),(2,1,'b','2026-02-01'),(3,2,'c',NULL)",
    ])
    .await;
    for index in [false, true] {
        if index {
            pair.run(&["CREATE INDEX probe_dates_parent ON probe_dates (parent_id)"])
                .await;
        }
        pair.batches(
            "{ parents { children(since: \"2026-01-15\", like: \"%B\", first: 1) { data { id } paginatorInfo { total } } } }",
        )
        .await;
        for field in [
            "children(since: \"not a date\", first: 1)",
            "children(like: \"\\\\\", first: 1)",
            "missing(first: 1)",
            "internal(n: 1, first: 1)",
            "sorted(first: 1)",
        ] {
            let (response, _) = pair
                .same(&format!("{{ parents {{ {field} {{ data {{ id }} }} }} }}"))
                .await;
            assert!(response.get("errors").is_some(), "{field}: {response}");
        }
    }
}

// Both a schema in the table name and one found through the search path.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn tables_in_another_schema_match() {
    let setup = Pair::new(owned_schema("probe_schema.children", "probe_schema.parents"), 4).await;
    setup
        .run(&[
            "CREATE SCHEMA probe_schema",
            "CREATE TABLE probe_schema.parents (id INT PRIMARY KEY)",
            "INSERT INTO probe_schema.parents SELECT generate_series(1, 8)",
            "CREATE TABLE probe_schema.children (id INT PRIMARY KEY, parent_id INT, body TEXT, \"on\" DATE, deleted_at TIMESTAMP)",
            "INSERT INTO probe_schema.children VALUES (1,1,'a',NULL,NULL),(2,1,'b',NULL,NULL),(3,2,'c',NULL,now())",
            // The same name in the default schema has other rows and no key.
            "CREATE TABLE public.children (id INT, parent_id INT, body TEXT, \"on\" DATE)",
            "INSERT INTO public.children SELECT 9, g, 'public', NULL FROM generate_series(1, 8) g",
        ])
        .await;
    let found = Pair::with_session(
        owned_schema("children", "parents"),
        4,
        &["SET search_path = probe_schema"],
    )
    .await;
    for pair in [&setup, &found] {
        for field in ["children", "simple"] {
            pair.batches(&format!(
                "{{ parents {{ {field}(first: 1) {{ data {{ id body }} paginatorInfo {{ hasMorePages }} }} }} }}"
            ))
            .await;
        }
    }
}

// Seconds to load 100 parents with 10,000 children each.
#[laravel::test]
#[ignore = "requires a fresh disposable PostgreSQL database named lighthouse_test"]
async fn large_groups_match_and_report_their_time() {
    let pair = Pair::new(owned_schema("probe_dense", "probe_dense_parents"), 10).await;
    pair.run(&[
        "CREATE TABLE probe_dense_parents (id INT PRIMARY KEY)",
        "INSERT INTO probe_dense_parents SELECT generate_series(1, 100)",
        "CREATE TABLE probe_dense (id INT GENERATED ALWAYS AS IDENTITY PRIMARY KEY, parent_id INT, body TEXT, \"on\" DATE)",
        "INSERT INTO probe_dense (parent_id, body) SELECT 1 + g % 100, repeat('x', 100) FROM generate_series(1, 1000000) g",
        "VACUUM ANALYZE probe_dense",
    ])
    .await;
    for index in [false, true] {
        if index {
            pair.run(&[
                "CREATE INDEX probe_dense_parent ON probe_dense (parent_id, id)",
                "VACUUM ANALYZE probe_dense",
            ])
            .await;
        }
        for field in ["children", "simple"] {
            let query = format!("{{ parents {{ {field}(first: 2) {{ data {{ id body }} }} }} }}");
            pair.batches(&query).await;
            let mut best = [std::time::Duration::MAX; 2];
            for _ in 0..3 {
                for (app, best) in [&pair.batched, &pair.individual].into_iter().zip(&mut best) {
                    let start = std::time::Instant::now();
                    app.graphql(&query).await;
                    *best = start.elapsed().min(*best);
                }
            }
            println!(
                "{field}, index: {index}: batched {:?}, per parent {:?}",
                best[0], best[1]
            );
        }
    }
}
