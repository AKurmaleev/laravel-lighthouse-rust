# Lighthouse compatibility tests

Compare this checkout with `nuwave/lighthouse` 6.79.0. The suite is optional and runs
independently of `cargo test`, CI and the published crate.

Use Rust 1.99+, Composer 2.2+ and PHP 8.3+ with PDO SQLite, native mbstring
and the XML extensions required by PHPUnit. Start in the repository root.

```sh
cd compatibility
composer install
cargo build --locked
composer test
```

After setup, repeat `composer test`. Use `composer test -- --filter test_filter`
for filters or `composer test -- --filter restore` for restores. PHPUnit runs
the Rust adapter once for the full batch even when filtering the report.
Cargo rebuilds changed code.

Each case boots a fresh Laravel app on each side with its own in-memory SQLite
database. Both use [the same schema](schema.graphql), [initial rows](notes.sql)
and GraphQL request. A second set of tables in the same file (writers, profiles,
badges, articles, topics, images and users) covers writes, relations, input
directives and access checks. [One query](snapshot.sql) reads those tables before
and after each request on both sides.

See [directive coverage](COVERAGE.md) for the list of directives these requests reach or miss.

## What the tests check

All reads check that every note stays unchanged, even when a query returns an error.
Run `composer test -- --filter test_model_read` for the following groups.

- [Model queries](tests/ModelReadCases.php) compare `@find`, `@first`, `@count` and
  `@aggregate` with zero, one and two matches. With two matches, `@find` returns
  `null` and an error while `@first` returns the note with the higher ID.
  When no rows match or only soft-deleted notes match, the model's `SUM`
  returns `0` in both PHP and Rust.
- [Pagination](tests/PaginationCases.php) checks descending IDs and page metadata
  for `PAGINATOR`, `SIMPLE` and `CONNECTION` on the first and next pages and with
  filters matching one or no notes. The connection cases also check cursors.
  With `first: 0`, paginators and connections keep the total and return
  `lastPage: 0`. A positive page size with no matches still gives `lastPage: 1`.
  Zero-sized paginators also keep the requested page, even below page one.
- [Paginated relations](tests/RelationPaginationCases.php) check the first page,
  second page and a page past the end for all six relation directives in
  `PAGINATOR`, `SIMPLE` and `CONNECTION` mode. Each of these queries includes a parent
  with no matches. Additional cases check filters and ordering across comments,
  aliases, zero-sized pages, pivot captions and nested inverse relations.
  With `first: -1`, a nullable parent becomes `null`. The test checks the
  full `errorPath` to the relation. An empty parent list never resolves it.
  With several parents PHP reports the error once, at the first parent, and
  omits `data`. Rust reports it at every parent's path. This difference is
  kept on purpose, so the comparison uses one parent; the Rust test
  `negative_relation_page_size_reports_an_error_for_every_parent` covers several.
  The fixtures use `note` as the morph type and include a different type with
  the same ID and a soft-deleted note. Run `composer test -- --filter Many`
  for these comparisons. Rust integration tests measure SQL reads separately.

The [filter queries](tests/FilterCases.php) compare ordered IDs and labels.
They check that `@orderBy` sorts each note's comments by descending ID with
and without `@lazyLoad`. A separate `@rename` field exposes the preloaded
comments so the test can check their parent IDs without relying on their order.

The filter cases cover omitted variables, explicit nulls,
defaults, combined filters and single values passed to list arguments.
By default, `notesWithLabel` returns both active labeled notes. Passing `null`
or `[]` for `ids` returns none. The `@softDeletes` cases also check how
`trashed: ONLY` and `trashed: WITH` interact with ID and label filters.

The [omitted variable cases](https://github.com/ozkanozcan/laravel-lighthouse-rust/issues/70)
compare an absent argument, a declared variable omitted from the request
(`variables: {}`), explicit `null` and a supplied value. For an omitted
variable, both implementations skip `@scope` and the custom resolver's `@eq`
filter. They keep the schema defaults for `@in`, `@like`, `@whereNull`, `@limit`,
`@orderBy`, `@trashed`, `@search`, `@whereJsonContains`, `@builder` and `@whereConditions`.
The search cases use Laravel Scout and Laravel Rust's database search on SQLite.
Run
`composer test -- --filter 'with an omitted variable'` to see them.

For `notesByFilter`, an absent or null `@spread` filter leaves the query
unfiltered. An empty object applies both the `@eq` and `@whereJsonContains`
field defaults. An omitted field variable keeps its default, while an explicit
`null` overrides it. The custom resolver `filteredNoteReport` uses `enhanceBuilder`
and defaults its argument to `{}`, so omitting the input variable also applies
the field default. Run `composer test -- --filter spread` to compare them.

A direct argument takes priority over a spread default with the same name.
When two spreads or a rename target the same argument, Rust keeps explicitly
supplied filters. PHP can prefer the first spread or overwrite a value during
renaming. The comparisons above avoid those ambiguous schemas.

Two filters differ with explicit `null`. For `@orderBy`, PHP returns a field error
and Rust uses the field's fixed order. For `@whereJsonContains`, PHP matches no
notes in this fixture and Rust skips the filter. These cases use `phpError`
and `rustNotes`, respectively, to check both responses.

The [mutation cases](tests/MutationCases.php) check the response and every row
after `@delete`, `@restore` and `@forceDelete` with `@whereKey`. By default,
PHP applies `@limit` to the response. Rust also limits the write. With `take: 0`,
both return an empty list, but PHP changes both matching rows and Rust changes
none. For `@forceDelete`, the tests check exactly which rows disappeared and
that every remaining row stayed unchanged.

When a variable supplying `@trashed` is omitted, `@forceDelete` keeps the
argument default. The `@whereKey` case uses `WITHOUT` to remove only the active
note. The label filter uses `ONLY` to remove only the soft-deleted note.
Explicit `null` on the keyed field removes both matching notes, as does `WITH`.
Disabling `SoftDeletingScope` leaves both default and explicit `WITHOUT` in effect.
With two `@trashed` filters, `WITH` leaves `ONLY` in effect and `WITHOUT`
combined with `ONLY` matches nothing.

The `@forceDelete` cases for [spread defaults](https://github.com/ozkanozcan/laravel-lighthouse-rust/pull/93)
select the same blue notes by ID or label. Note 22 is active and 33 is soft-deleted.
For `forceDeleteArchivedNotes`, an omitted input variable takes the argument
default `{ trashed: ONLY }` and removes 33. A supplied `{}` takes the input field
default `WITHOUT` and removes 22. Explicit `null` skips both defaults and removes
both notes. The cases also cover nested spreads and operation variable defaults.
For `forceDeleteNotesInSelection`, the ID list includes two more soft-deleted
notes. The default blue label excludes 55 (no label) and 66 (green), even
when the visibility default selects only soft-deleted notes.
Run `composer test -- --filter 'test_force_delete.*spread'` to compare them.

Without `@whereKey`, a default never selects rows in Rust. It can only narrow the
rows that the client's own arguments select. Two results differ from PHP, and the
case names say so:

- `forceDeleteNotesInSelection` and `forceDeleteGreenNotes` without arguments.
  PHP removes the notes that match the default label. Rust removes none.
- `forceDeleteGreenNotes(id: 22)`. PHP ignores the unannotated ID and removes the
  green note 44. Rust treats `id` as the key, and the default label excludes note 22.

Run `composer test -- --filter 'Rust removes none'` to compare them.

When clients omit `ids` on `deleteNotesByTitle` or `restoreNotesByTitle`,
PHP selects rows by title alone. Rust rejects the mutation and leaves every row
unchanged. Passing `null` or `[]` selects no rows on either side.
Run `composer test -- --filter 'by title'` to compare these cases.

## Library requests

Run `composer test -- --filter test_library` for these groups. Each case states
the response and the rows that every table gains and loses. All other rows and
all notes must stay unchanged.

- [Writes](tests/WriteCases.php): `@create`, `@update`, `@upsert` and their
  `Many` forms, with omitted and null values, unknown IDs, rollback, repeated
  fields and aliases.
- [Nested writes](tests/NestedWriteCases.php): operations on `belongsTo`,
  `hasOne`, `hasMany`, `morphOne`, `morphMany`, `morphTo` and `belongsToMany`
  inputs, and `@nest`.
- [Relation reads](tests/RelationReadCases.php): `@belongsTo`, `@hasOne`,
  `@hasOneThrough`, `@morphOne`, `@morphTo`, `@with` and `@withCount`.
- [Inputs](tests/InputCases.php): `@trim`, `@convertEmptyStringsToNull`,
  `@drop`, `@inject`, `@rules` and `@rulesForArray`.
- [Variables](tests/VariableCases.php): `@skip`, `@include` and variable
  defaults or omissions in filters and writes.
- [Access](tests/AccessCases.php): `@auth`, `@guard`, `@can`, `@canFind`,
  `@canModel`, `@canQuery`, `@canResolved` and `@whereAuth`. A request names a
  seeded user. Both sides define the same
  [policy](tests/ArticlePolicy.php) and `admin` gate.

The shared schema has `through` on `@hasOneThrough` and `morphName` on one
`@morphOne` for Rust. PHP reads both from the model. `@can` names its model
because PHP cannot infer one for an `Int` field.

When a required root field fails, PHP omits `data` and Rust sends `data: null`.
These cases count as the same result.

### Known differences

Each of these cases has a `rust` expectation beside the PHP one. The case names
state the difference.

Omitted variables and empty strings:

- A variable that the request omits becomes `null` in Rust writes, both for a
  direct argument and for an input object field. PHP leaves the argument absent.
  Rust then clears nullable columns that PHP keeps, loses the argument default
  from the schema, and fails on columns that do not accept `null`.
- Rust turns an empty or blank string into `null` even when the argument type is
  `String!`. PHP converts only nullable strings by default, and also keeps a
  `String!` under a field level `@convertEmptyStringsToNull`. `@rules(apply:
  ["min:3"])` on a `String!` therefore rejects `""` in Rust and accepts it in PHP.

Nested writes:

- `@createMany` and `@updateMany` do not run nested relation operations in Rust.
  The relation name is written as a column, which fails. A nested connect to a
  missing row in `@createMany` reports the same internal error.
- Rust runs the operations of a `belongsToMany` input in the order that the
  client wrote them. PHP uses a fixed order: `sync`, `syncWithoutDetaching`,
  `create`, `update`, `upsert`, `delete`, `connect`, `disconnect`. With `create`
  before `sync`, Rust detaches the row it has just created. `disconnect` before
  `connect` of one ID ends attached in Rust and detached in PHP.
- On `hasMany`, `disconnect` before `connect` of one ID keeps the row in Rust.
  `delete` before `update` of one ID fails in Rust and succeeds in PHP, which
  runs `update` first.
- `sync` and `syncWithoutDetaching` do not write new pivot values to rows that
  are already attached.
- A `connect` of an attached row is ignored in Rust and fails on the unique pivot
  index in PHP. With a pivot value on only one of two connected rows, PHP fails.
- A nested `update` of an unattached `belongsToMany` row edits it in both. PHP
  also attaches it.
- A nested `hasOne` `create` adds a second row in Rust when one exists. PHP
  refuses. A nested `hasOne` or `morphOne` `upsert` without an ID adds a second
  row in Rust. PHP updates the existing one.
- Rust limits `disconnect` and `delete` to the parent's own rows and refuses an
  `upsert` of another parent's row. PHP applies all of them to any row.
- A nested `update` of another parent's row edits it in both. PHP also moves it
  to this parent.
- A `null` value for a whole `hasMany` input fails in PHP and is ignored in Rust.
- A `morphTo` `connect` to a missing ID stores a dangling key in Rust, and a type
  given as `Article` in place of the alias `article` is accepted. PHP refuses both.
- A `morphTo` `delete` removes the related row in PHP. Rust only clears the columns.
- PHP ignores a `belongsTo` input inside `@nest`. Rust connects it.

Other results:

- After a required mutation field fails, PHP runs no further fields. Rust runs
  the next one and keeps its write.
- `@upsert` with `identifyingColumns` and the ID of another row fails in PHP.
  Rust updates the row that matches the columns.
- A mutation or query whose only field is skipped returns `data` as `[]` in PHP
  and `{}` in Rust, which is what the GraphQL specification asks for.
- `@canResolved` rejects a result that does not exist in PHP. Rust returns `null`.
- Error messages differ for a missing or null required input, an unknown update
  ID, a nested connect to a missing row and a missing `@canFind` model.

Give each case a unique name across all providers. Specify the request and the
expected `notes` for a filter or `data` for a model read. Use `error` for an
expected GraphQL error.
For a mutation, list the ordered response IDs as strings. Use `deleted`
for all IDs that should be soft-deleted afterwards,
including previously deleted rows, or `removed` for IDs physically removed by
`@forceDelete`. Use `rustDeleted`, `rustRemoved`, `rustIds` or `rustError` for a known
mutation difference and explain it in the case name. Remove the separate
expectation when Rust matches PHP.

A library case has a `request`, an `expected` outcome and, for a known
difference, a `rust` outcome that replaces it. An outcome holds `data`, the
`errors` with their paths, and the rows that each table gains (`add`) and loses
(`drop`). A request may name a `user` ID.

Keep both lockfiles in this directory under version control. When changing the PHP
reference, update its exact version in `composer.json`, run `composer update nuwave/lighthouse`
and review the results. After a Rust package version change, rebuild here with
`cargo build` and review the local `Cargo.lock` diff.
