# laravel-lighthouse

> Part of **OzSuite**, open-source packages for Laravel Rust by Özkan Özcan. A community package, not an official Laravel package. See [all OzSuite packages](https://github.com/ozkanozcan/laravel-rust-packages).

An SDL-first GraphQL server for [Laravel Rust](https://laravel.com/rust): write `graphql/schema.graphql`, add
directives such as `@paginate`, `@create` or `@belongsTo`, and the crate serves it at `/graphql` against your
database.

This is the Laravel Rust counterpart of [nuwave/lighthouse](https://github.com/nuwave/lighthouse) (created by
Christopher Moore and Benedikt Franke, MIT licensed). It keeps Lighthouse's directive names, arguments, generated
types, config keys and error format, so a Lighthouse schema usually works unchanged. Execution runs on
[async-graphql](https://github.com/async-graphql/async-graphql) (MIT OR Apache-2.0) with its dynamic schema.

> **Beta notice.** Laravel Rust (`laravel-rust` 0.1.x) is in beta and its API may change before 1.0. All framework
> code in this crate lives in the `integration` module behind the `laravel` feature, so a framework change only
> touches that layer. The schema loader and the directive engine do not depend on the framework.

This is a core release (0.1.0). It covers the directives most applications use; see
[Coverage](#coverage) for what is missing.

## Installation

```shell
cargo add laravel-lighthouse
```

Use only the engine, without Laravel Rust:

```shell
cargo add laravel-lighthouse --no-default-features
```

## Registering the provider

```rust
use laravel_lighthouse::{Lighthouse, LighthouseServiceProvider};

Application::configure().with_providers(|providers| {
    providers.add(
        LighthouseServiceProvider::new(Lighthouse::new())
            .auth::<User>()          // @auth, @guard, @can, @inject(context: "user.id")
            .model::<User>()         // table, key and timestamps of the `User` type
            .model::<Post>(),
    );
})
```

The provider registers the `lighthouse` config section, the `LighthouseServer` singleton, the route,
`lighthouse:print-schema` and `lighthouse:validate-schema`. Then write `graphql/schema.graphql`; the crate ships
Lighthouse's default schema in [`graphql/schema.graphql`](graphql/schema.graphql) as a starting point.

## Configuration

| Variable | Default | Purpose |
| --- | --- | --- |
| `LIGHTHOUSE_ROUTE_URI` | `/graphql` | The endpoint, for `GET` and `POST` |
| `LIGHTHOUSE_ROUTE_ENABLED` | `true` | Register the route; turn it off to mount `laravel_lighthouse::graphql` yourself |
| `LIGHTHOUSE_ROUTE_GROUP` | `none` | `none` (no session, no CSRF), `api` (adds `/api`) or `web` (session) |
| `LIGHTHOUSE_SCHEMA_PATH` | `graphql/schema.graphql` | Schema file, relative to the base path |
| `LIGHTHOUSE_SECURITY_DISABLE_INTROSPECTION` | `false` | Reject introspection |
| `LIGHTHOUSE_SECURITY_MAX_QUERY_COMPLEXITY` | `0` (off) | Maximum query complexity |
| `LIGHTHOUSE_SECURITY_MAX_QUERY_DEPTH` | `0` (off) | Maximum query depth |
| `LIGHTHOUSE_PAGINATION_DEFAULT_COUNT` | `0` (none) | Page size when `first` is not sent |
| `LIGHTHOUSE_PAGINATION_MAX_COUNT` | `0` (off) | Largest page clients may request |
| `LIGHTHOUSE_DEBUG` | `APP_DEBUG` | Add `extensions.debugMessage` to internal errors |
| `LIGHTHOUSE_TRANSACTIONAL_MUTATIONS` | `true` | Run each mutation field in a transaction |
| `LIGHTHOUSE_TRIM_STRINGS` | `true` | Trim every string argument |
| `LIGHTHOUSE_CONVERT_EMPTY_STRINGS_TO_NULL` | `true` | Turn `""` arguments into `null` |
| `LIGHTHOUSE_BATCHLOAD_RELATIONS` | `true` | Batch relation queries (dataloader) |
| `LIGHTHOUSE_VALIDATE_ON_BOOT` | `false` | Build the schema at boot so an invalid schema stops the deploy |

## Writing a schema

```graphql
#import types/*.graphql

scalar DateTime @scalar(class: "Nuwave\\Lighthouse\\Schema\\Types\\Scalars\\DateTime")

type Query {
    users(name: String @where(operator: "like"), orderBy: _ @orderBy(columns: ["created_at"])): [User!]!
        @paginate(defaultCount: 10)
    user(id: ID! @eq): User @find
    me: User @auth
}

type Mutation {
    createPost(input: CreatePostInput! @spread): Post! @guard @inject(context: "user.id", name: "user_id") @create
    updatePost(id: ID!, title: String): Post @update @canFind(ability: "update", find: "id")
    deletePost(id: ID! @whereKey): Post @delete
}

input CreatePostInput {
    title: String! @rules(apply: ["required", "max:255"])
    body: String
}

type User {
    id: ID!
    name: String!
    posts(first: Int @limit): [Post!]! @hasMany
    postsCount: Int! @count(relation: "posts")
}

type Post {
    id: ID!
    title: String!
    author: User! @belongsTo(relation: "user")
    created_at: DateTime!
}
```

Models follow Eloquent's conventions: the type `BlogPost` lives in `blog_posts` with the key `id`; `@belongsTo` on
`author` reads `author_id`; `@hasMany` on `User.posts` matches `posts.user_id`; `@belongsToMany` on `User.roles` uses
the pivot `role_user`. Register a model with `.model::<M>()` to use its table and key, or name a table with
`@model(table: "...")`. Relation directives also take `foreignKey`, `ownerKey`, `localKey`, `table`,
`foreignPivotKey` and `relatedPivotKey` for other layouts.

## Rust code that directives call

Lighthouse points directives at PHP classes. Here you register Rust functions by name on `Lighthouse`:

```rust
use laravel_lighthouse::Lighthouse;
use laravel_lighthouse::query::{Condition, Operator};
use serde_json::json;

let lighthouse = Lighthouse::new()
    // @field(resolver: "Greeting") or the PHP-style "App\\GraphQL\\Queries\\Greeting"
    .resolver("Greeting", |info| async move {
        Ok(json!(format!("Hello, {}!", info.args["name"].as_str().unwrap_or("world"))))
    })
    // @method(name: "shout") on User
    .method("User", "shout", |row, _args| Ok(json!(row["name"].as_str().unwrap_or_default().to_uppercase())))
    // @scope(name: "popular") and @all(scopes: ["popular"])
    .scope("Post", "popular", |query, _value| {
        query.filter(Condition::compare("votes", Operator::Ge, 100));
    })
    // @all(builder: "Recent")
    .builder("Recent", |query, _args| {
        query.order_by("created_at", true);
    })
    // @scalar(class: "Email")
    .scalar("Email", |value| value.as_str().is_some_and(|text| text.contains('@')));
```

Policies and gates for `@can` and the `@can*` directives use your typed models and user:

```rust
LighthouseServiceProvider::new(lighthouse)
    .auth::<User>()
    .model::<Post>()
    .policy::<User, Post>("update", |user, post| match (user, post) {
        (Some(user), Some(post)) => user.id == post.user_id,
        _ => false,
    })
    .gate::<User, _, _>("viewDashboard", |user, _check| async move { Ok(user.is_some_and(|user| user.is_admin)) })
    .searchable(Post::search); // @search, through #[model(searchable)]
```

For token APIs, use `.auth_via::<ApiTokens>()` with your `RequestGuard`; guests are not rejected, `@guard` does that
per field.

`@rules` takes Laravel rule strings (`required`, `email`, `max:255`, `unique:users,email`, `in:a,b`,
`required_without:email` and most others) and validates them with the framework's validation, so messages match the
rest of your application. Failures look like Lighthouse's:

```json
{
  "errors": [{
    "message": "Validation failed for the field [user].",
    "extensions": { "validation": { "email": ["The email field must be a valid email address."] } }
  }]
}
```

## Testing

```rust
use laravel_lighthouse::{AssertsGraphQL, MakesGraphQLRequests};

#[laravel::test]
async fn lists_users(app: Application) {
    app.graphql("{ users(first: 10) { data { name } } }")
        .await
        .assert_graphql_ok()
        .assert_json_path("data.users.data.0.name", "Taylor");

    app.graphql_with("query ($id: ID!) { user(id: $id) { name } }", json!({ "id": 1 }))
        .acting_as(&user)
        .await
        .assert_json_path("data.user.name", "Taylor");

    app.graphql(r#"mutation { createPost(input: { title: "" }) { id } }"#)
        .acting_as(&user)
        .await
        .assert_graphql_validation_keys(&["input.title"]);
}
```

## Console commands

```shell
laravel lighthouse:print-schema            # the client schema with generated types
laravel lighthouse:print-schema --sort     # sorted fields, arguments and enum values
laravel lighthouse:print-schema --json     # the introspection result
laravel lighthouse:print-schema --write    # to storage/app/lighthouse-schema.graphql
laravel lighthouse:validate-schema
```

## Without Laravel Rust

The core builds and runs schemas over any store that implements `DataSource`:

```rust
use std::sync::Arc;
use laravel_lighthouse::{Context, GraphQL, Lighthouse};

let graphql = GraphQL::build(Lighthouse::new().schema_path("graphql/schema.graphql"))?;
let response = graphql.execute_json("{ users { id } }", Context::new(Arc::new(MyStore))).await;
```

See [`examples/plain.rs`](examples/plain.rs).

## Feature flags

| Feature | Default | Adds |
| --- | --- | --- |
| `laravel` | yes | The integration: provider, route, data source, auth, validation, commands, test helpers |
| `sqlite` | yes | SQLite backend on `laravel-rust` |
| `postgres` | no | PostgreSQL backend |
| `mysql` | no | MySQL backend |
| `search` | yes | `@search` through the framework's model search |

`default-features = false, features = ["postgres"]` builds for PostgreSQL only.

## Differences from Lighthouse

- Resolvers, scopes, builders, gates, scalars and searches are Rust functions registered by name, not PHP classes.
- Records are JSON rows from the query builder; relations follow Eloquent's key conventions (or directive arguments)
  instead of model relation methods. `@count(relation:)` and `@aggregate(relation:)` need the relation as a field
  with a relation directive on the same type.
- `@find` needs at least one argument with a query directive (`@eq`, `@whereKey`, ...).
- Paginated relations run one query per parent; plain relations are batched.
- `@guard` checks the one user type you register; the `with` guard names are reported, not selected.
- Fields of interfaces and unions resolve when a record has a `__typename` attribute (from a `@field` resolver);
  `@interface` and `@union` resolver classes are not supported.

## Coverage

Of the 98 directives in Lighthouse's directive reference, 58 are implemented, 1 does not apply (`@namespace`) and
39 are not implemented yet: `@async`, `@bind`, `@broadcast`, `@builder`, `@cache`, `@cacheControl`, `@cacheKey`,
`@clearCache`, `@complexity`, `@event`, `@feature`, `@forceDelete`, `@globalId`, `@hasManyThrough`,
`@hasOneThrough`, `@interface`, `@lazyLoad`, `@morphMany`, `@morphOne`, `@morphTo`, `@morphToMany`,
`@morphedByMany`, `@namespaced`, `@nest`, `@node`, `@restore`, `@rulesForArray`, `@softDeletes`, `@subscription`,
`@trashed`, `@union`, `@upload`, `@validator`, `@whereAuth`, `@whereConditions`, `@whereHasConditions`, `@with`,
`@withCount`, `@withoutGlobalScopes`. A schema that uses one fails to build with a message naming it.

Also not implemented: subscriptions, Apollo federation, query and validation caches, persisted queries, file
uploads, `@defer`, tracing, nested mutations, custom PHP-style directive classes and the code generator commands.

## OzSuite packages

OzSuite is a family of open-source packages for Laravel Rust, maintained by Özkan Özcan. The full, up-to-date list lives at [ozkanozcan/laravel-rust-packages](https://github.com/ozkanozcan/laravel-rust-packages).

## License

MIT. See [LICENSE](LICENSE) and, for the original Lighthouse license, [NOTICE](NOTICE).
