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

After setup, repeat `composer test`. To inspect just the restore cases, run
`composer test -- --filter restore`. PHPUnit runs the Rust adapter once for the full
batch even when filtering the report. Cargo rebuilds changed code.

Each case boots a fresh Laravel app on each side with its own in-memory SQLite
database. Both use [the same schema](schema.graphql), [initial rows](notes.sql)
and GraphQL request.

## What the tests check

The suite checks the response and every row after `@delete` and `@restore` with
`@whereKey`. With `@limit` set to one, both return a single ID. PHP changes both
matching rows while Rust changes only the returned row. Each side has an explicit
expectation so a change to either behavior fails the test.

To add a case, give it a unique name in [MutationCases](tests/MutationCases.php).
Specify the request, ordered response IDs as strings and all IDs that should be
soft-deleted afterwards, including previously deleted rows. Set `rustDeleted` only
for an intentional difference and explain it in the case name.

Keep both lockfiles in this directory under version control. When changing the PHP
reference, update its exact version in `composer.json`, run `composer update nuwave/lighthouse`
and review the results. After a Rust package version change, rebuild here with
`cargo build` and review the local `Cargo.lock` diff.
