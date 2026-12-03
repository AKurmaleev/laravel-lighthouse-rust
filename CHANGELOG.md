# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project follows
[Semantic Versioning](https://semver.org/) (0.x releases may change the API between minor versions).

## [0.1.0] - 2026-12-03

### Added

- SDL-first schemas: `graphql/schema.graphql` (configurable) with `#import` lines and globs, `extend type`, and an
  executable [async-graphql](https://docs.rs/async-graphql) dynamic schema built from it.
- Query directives: `@all`, `@find`, `@first`, `@paginate` (`PAGINATOR`, `SIMPLE`, `CONNECTION` with the generated
  `PaginatorInfo`, `SimplePaginatorInfo`, `PageInfo`, paginator, connection and edge types), `@count`, `@aggregate`.
- Relation directives with N+1 batching: `@belongsTo`, `@hasOne`, `@hasMany`, `@belongsToMany` (the last two also
  paginated).
- Mutation directives: `@create`, `@createMany`, `@update`, `@updateMany`, `@upsert`, `@upsertMany`, `@delete`, each
  in a database transaction.
- Argument directives: `@eq`, `@neq`, `@in`, `@notIn`, `@where` (operators and date clauses), `@whereBetween`,
  `@whereNotBetween`, `@whereNull`, `@whereNotNull`, `@whereKey`, `@whereJsonContains`, `@like`, `@limit`,
  `@orderBy` (with generated column enums and clause inputs), `@scope`, `@search`, `@spread`, `@rename`, `@drop`,
  `@trim`, `@convertEmptyStringsToNull`, `@hash`, `@rules`.
- Field directives: `@field`, `@method`, `@rename`, `@inject`, `@auth`, `@guard`, `@can` and `@canFind`,
  `@canModel`, `@canQuery`, `@canResolved`, `@canRoot`, `@throttle`, `@deprecated`, `@show`, `@hide`.
- Type directives: `@model`, `@enum`, `@scalar`, and the `DateTime`, `Date`, `DateTimeTz` and `DateTimeUtc` scalars.
- Lighthouse error format: validation messages in `extensions.validation`, `Unauthenticated.`,
  `This action is unauthorized.`, rate limit messages, and `Internal server error` with `debugMessage` in debug.
- The `lighthouse` config section, `LighthouseServiceProvider`, the `GET`/`POST` route, batched requests,
  introspection toggle, query complexity and depth limits, `lighthouse:print-schema` and
  `lighthouse:validate-schema`.
- `MakesGraphQLRequests` and `AssertsGraphQL` test helpers.
- The `DataSource` trait, so the framework-independent core can serve a schema from any store.
