# Lifecycle comparison

This optional SQLite suite records how `@delete`, `@restore` and `@forceDelete` behave over a sequence
of requests, in this crate and in PHP Lighthouse 6.79.0. It uses the dependency versions locked in this
directory.

## Run it

Install the prerequisites listed in [README.md](README.md). From `compatibility/`:

```sh
composer install
cargo test --locked --example coverage_e3_lifecycle -- --test-threads=1
cargo build --locked --example coverage_e3_lifecycle
COVERAGE_E3_LIFECYCLE_NATIVE="$PWD/target/debug/examples/coverage_e3_lifecycle" composer test:lifecycle
```

The first `cargo` command runs the nine Rust tests. The second builds the executable that PHPUnit reads
results from. `COVERAGE_E3_LIFECYCLE_NATIVE` must point to that executable; adjust the path if you set
`CARGO_TARGET_DIR`.

PHPUnit runs the executable once, with a 240 second timeout, and never builds it. The suite fails if the
executable is missing or exits with an error, if its output is malformed, if its fixtures differ from the
PHP ones, or if a request returns an unexpected GraphQL error. A PHPUnit filter does not shorten the
executable's run of all nine scenarios (25 requests). `composer test` excludes the `lifecycle` group, and
CI does not run it.

## What it covers

Both sides use a private in-memory SQLite database and do not load environment files. Each scenario starts
from the [seed](e3-defaults/seed.sql), where IDs 11 and 22 are active and ID 33 is soft-deleted. Its steps
share one application and database. The [PHP cases](tests/CoverageE3LifecycleCases.php) and the
[Rust example](examples/coverage_e3_lifecycle.rs) each declare the schema and requests. PHP checks that
both list the same scenarios, step fixtures and request strings. Nothing compares the two schema copies,
so change them together. PHP also registers `GlobalIdServiceProvider`, which its delete, restore and
purge directives depend on, although no request uses global IDs.

| Scenario | Steps | Contract |
| --- | ---: | --- |
| `soft_cycle` | 4 | Delete then repeat, restore then repeat |
| `permanent_cycle` | 4 | Delete, purge and repeat, then a restore that brings nothing back |
| `duplicate_mixed_cycle` | 4 | Duplicate, missing, active and deleted IDs |
| `mixed_restore_retry` | 2 | Returned rows versus stored changes |
| `mixed_purge_retry` | 2 | Which rows are removed, then a repeat |
| `single_delete_selection` | 2 | A single-row field still deletes every matching row |
| `single_restore_selection` | 2 | Which row a single-row restore returns |
| `single_purge_selection` | 2 | One row returned, two removed |
| `filtered_cycle` | 3 | ID and label filters combined; other rows unchanged |

Each step checks the whole response, the returned IDs in order, every field of every row, which rows were
removed, that rows with an unchanged state keep the same values, and that each step starts where the
previous one ended. A purge returns the row as it was before removal. Delete and restore return the row
after the change. New timestamps may differ between the two sides. The row comparisons do not count SQL
affected rows or model events.

## Limits

The suite does not test observer events or vetoes, atomicity across models, concurrency, foreign key
cascades, models without `SoftDeletes` or database drivers other than SQLite. Each side has its own
expected results, so a passing run does not mean PHP and Rust agree.

## Restore selection differs

Rust restores only soft-deleted rows: `mutation_visibility` in `src/execution/resolve.rs` sets
`Trashed::Only`. In Lighthouse 6.79.0,
[`RestoreDirective::enhanceBuilder`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/SoftDeletes/RestoreDirective.php)
uses `withTrashed()`, and
[`ModifyModelExistenceDirective`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/Schema/Directives/ModifyModelExistenceDirective.php)
builds the response from every selected model. PHP can therefore return a row that was already active and
did not change. Six steps return different IDs (steps are numbered from 1):

| Scenario / step | Native IDs | PHP IDs |
| --- | --- | --- |
| `soft_cycle` / 4 | `[]` | `[11]` |
| `duplicate_mixed_cycle` / 4 | `[]` | `[11,33]` |
| `mixed_restore_retry` / 1 | `[33]` | `[11,33]` |
| `mixed_restore_retry` / 2 | `[]` | `[11,33]` |
| `single_restore_selection` / 1 | `[33]` | `[11]` |
| `single_restore_selection` / 2 | `[]` | `[11]` |

The rows stored after each step are checked separately on both sides. These expectations describe
current behaviour. They do not decide whether Rust should return already-active rows or fire the model
events PHP does.

## Null wrappers and write defaults are separate

The lifecycle suite sends no save input, so it does not test the behaviour in this section.

Take a nullable root argument `input: WriteInput = {} @spread`. An omitted wrapper, `{}`, a `null`
wrapper, a missing variable and an explicit `null` field are different inputs. Rust merges an object into
the field's arguments and discards a `@spread` value that is not an object (`finalize` in
`src/execution/args.rs`). PHP's
[`SpreadDirective`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/Schema/Directives/SpreadDirective.php)
keeps a supplied `input => null`. With the stock `lighthouse.force_fill=true`,
[`SaveModel`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/Execution/Arguments/SaveModel.php)
passes the remaining attributes to the model, and upsert uses the same save code. A model without an
`input` column or handler can then fail in SQL. That is an execution error in PHP, not a validation
rejection.

Schema defaults for omitted input fields depend on the write directive. See "Input defaults" under
[Known differences](README.md#known-differences) and the defaults rules in the
[root README](../README.md).
