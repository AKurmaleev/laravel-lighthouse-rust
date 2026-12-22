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
For example, omitting `ids` on `notesWithLabel` returns both labeled notes.
Passing `null` or `[]` returns none.

The [mutation cases](tests/MutationCases.php) check the response and every row
after `@delete` and `@restore` with `@whereKey`. With `@limit` set to one, both
return a single ID. PHP changes both matching rows while Rust changes only
the returned row. Each side has an explicit expectation so a change to either
behavior fails the test.

Give each case a unique name across both providers. Specify the request and
the expected notes for a query. For a mutation, list the ordered response IDs
as strings and all IDs that should be soft-deleted afterwards, including previously
deleted rows. Set `rustDeleted` only for an intentional difference and explain
it in the case name.

Keep both lockfiles in this directory under version control. When changing the PHP
reference, update its exact version in `composer.json`, run `composer update nuwave/lighthouse`
and review the results. After a Rust package version change, rebuild here with
`cargo build` and review the local `Cargo.lock` diff.
