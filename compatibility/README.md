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
for read queries or `composer test -- --filter restore` for restores. PHPUnit runs
the Rust adapter once for the full batch even when filtering the report.
Cargo rebuilds changed code.

Each case boots a fresh Laravel app on each side with its own in-memory SQLite
database. Both use [the same schema](schema.graphql), [initial rows](notes.sql)
and GraphQL request.

## What the tests check

The [read queries](tests/FilterCases.php) compare ordered IDs and labels and check
that every note stays unchanged. Two queries check that `@orderBy` sorts each
note's comments by descending ID with and without `@lazyLoad`.

The filter cases cover omitted variables, explicit nulls,
defaults, combined filters and single values passed to list arguments.
By default, `notesWithLabel` returns both active labeled notes. Passing `null`
or `[]` for `ids` returns none. The `@softDeletes` cases also check how
`trashed: ONLY` and `trashed: WITH` interact with ID and label filters.

The [omitted variable cases](https://github.com/ozkanozcan/laravel-lighthouse-rust/issues/70)
compare an absent argument, a declared variable omitted from the request
(`variables: {}`), explicit `null` and a supplied value. For an omitted
variable, PHP skips `@scope` and the custom resolver's `@eq` filter. It keeps
the schema defaults for `@in`, `@like`, `@whereNull` and `@limit`. Rust currently
behaves as if given `null` in these six cases. Run
`composer test -- --filter 'with an omitted variable'` to see them.

The [mutation cases](tests/MutationCases.php) check the response and every row
after `@delete`, `@restore` and `@forceDelete` with `@whereKey`. By default,
PHP applies `@limit` to the response. Rust also limits the write. With `take: 0`,
both return an empty list, but PHP changes both matching rows and Rust changes
none. For `@forceDelete`, the tests check exactly which rows disappeared and
that every remaining row stayed unchanged.

When clients omit `ids` on `deleteNotesByTitle` or `restoreNotesByTitle`,
PHP selects rows by title alone. Rust rejects the mutation and leaves every row
unchanged. Passing `null` or `[]` selects no rows on either side.
Run `composer test -- --filter 'by title'` to compare these cases.

Give each case a unique name across all providers. Specify the request and
the expected notes for a query. For a mutation, list the ordered response IDs
as strings. Use `deleted` for all IDs that should be soft-deleted afterwards,
including previously deleted rows, or `removed` for IDs physically removed by
`@forceDelete`. Use `rustNotes`, `rustDeleted`, `rustRemoved` or `rustError` for a
known difference and explain it in the case name. Remove the separate expectation
when Rust matches PHP.

Keep both lockfiles in this directory under version control. When changing the PHP
reference, update its exact version in `composer.json`, run `composer update nuwave/lighthouse`
and review the results. After a Rust package version change, rebuild here with
`cargo build` and review the local `Cargo.lock` diff.
