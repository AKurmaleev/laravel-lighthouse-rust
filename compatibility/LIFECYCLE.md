# Sequential lifecycle and write-input contracts

This optional SQLite suite characterizes `@delete`, `@restore` and `@forceDelete`
without changing their implementation. It uses the compatibility crate's own
locked dependency graph, not the root crate's graph. The compatibility manifest
admits Laravel Rust `>=0.4, <0.8`; its checked-in lock selects **0.7.0**, the highest
published supported framework observed on 2026-12-29. This alignment comes from
upstream main `9329be3d6cc276cc424b6b0b57e38f9c04ed4fe4` (#134, incorporating #130),
not a second dependency-alignment implementation. Local merge
`9f3082c250f69e797d5e4db550909be7e2dfd6ef` integrates that exact main revision.
The PHP reference remains Lighthouse 6.79.0. Historical 0.4.0 results below do
not qualify this 0.7.0 graph.

## Current 0.7.0 qualification

These results apply to the unchanged nine-control example and locked 0.7.0 graph
at that local merge, not to every supported platform or the whole test suite.

| Check | Actual result |
| --- | --- |
| Rust 1.99.0 Windows GNU focused `tests::soft_cycle` | 1 passed, 8 filtered, 0 failed |
| Rust 1.99.0 Windows GNU full lifecycle example | 9 passed, 0 filtered, 0 failed |
| Rust 1.99.0 selected strict Clippy | Passed all four denies below |
| Rust 1.100.0 Windows GNU native attestation | Passed; graph, native tools and libraries independently accepted |
| Rust 1.100.0 Windows GNU focused `tests::soft_cycle` | 1 passed, 8 filtered, 0 failed |
| Rust 1.100.0 Windows GNU full lifecycle example | 9 passed, 0 filtered, 0 failed |
| Rust 1.100.0 selected strict Clippy | Passed all four denies below |
| PHP/Rust paired lifecycle comparison on 0.7.0 | Not run; no 0.7.0 PHP parity proof |

Both compiler runs used their pinned Windows GNU toolchain, private in-memory SQLite,
Cargo jobs 1 and test threads 1. Both `RUSTFLAGS` and `RUSTDOCFLAGS` were
`-Clink-self-contained=yes`, with host equal to target and no explicit Cargo
build target. Selected Clippy passed `-D warnings -D unused_must_use
-D clippy::let_underscore_must_use -D clippy::unused_result_ok`.
Independent actual-result review accepted this bounded MSRV proof with SHA256
`d68fbf45c58a30653a3be6210365be9a7830c7a6c7554cf5b43fa3e89f8d4bad`.

Stable attestation is separate from compilation or test qualification. Its actual
closure review is SHA256
`b357f2fe3a9969b49390c4d50196cb475555a61294d83c00ffd66707c51562cd`;
its separate library review is SHA256
`3462e043429ed4c5e94ad4cde415452e5702377c8d0da790382d7ba25ccd054e`.
The earlier stable11 compile admission stopped before launching any worker
commands: available RAM was **8,212,602,880 bytes**, below the
**8,589,934,592-byte** gate by **377,331,712 bytes**. No retry or resampling
followed that grant. This historical capacity rejection is not a failing test.

A separately admitted stable17 run on Rust 1.100.0 subsequently passed the
focused test, all nine lifecycle tests and selected strict Clippy above. It
used one official locked dependency hydration, followed by locked offline
metadata, tests and Clippy. Its graph contained 350 packages and 403 verified
official archives; the common graph matched the accepted MSRV graph, while
compiler-specific native tool resolution remained separately bound.
Independent actual-result review accepted this bounded stable proof with SHA256
`3131cf308785f5880e47364da3b1b2ff46cf50f908d2df0d6a4377e96d84033e`.
Task-owned runtime cleanup completed and the execution token was released.

The two documentation updates followed the native runs; the proof-tested
source snapshot is retained separately. Those results cover the tested example
and locked graph, not PHP/Rust parity on the Laravel Rust 0.7.0 graph or CI on
later commits.

## Run separately

Use the PHP/extensions and Rust prerequisites in [README.md](README.md).
Install dependencies normally in a clean checkout before running these commands.
No installed vendor tree, private cache or prebuilt binary is part of this change.
From `compatibility/`:

```sh
cargo test --locked --example coverage_e3_lifecycle -- --test-threads=1
cargo build --locked --example coverage_e3_lifecycle --message-format=json
```

The second command builds the observation executable, not its test harness.
Find the `compiler-artifact` message for the `coverage_e3_lifecycle` example with
`profile.test` false and a non-null `executable`. Set
`COVERAGE_E3_LIFECYCLE_NATIVE` to that executable's absolute path, then run:

```sh
composer test:lifecycle
```

For command-scoped in-memory PHP configuration, use `SESSION_DRIVER=array` and
`CACHE_STORE=array`; PHP Laravel does not provide Rust's `memory` session driver.
The native example supplies its own separate in-memory configuration.

PHP runs that executable once with a 240-second timeout. A missing executable,
nonzero exit, malformed JSON, fixture mismatch or unexpected GraphQL error fails
the suite; PHPUnit never builds the executable or silently skips missing setup.
Filtering PHPUnit does not narrow the executable's nine-scenario/25-request batch.
`composer test` explicitly excludes the `lifecycle` group so the existing suite
needs no new executable. It includes the pure `E3ObservationTest` helper tests.
The existing root CI does not run this separate compatibility crate/suite.

Both sides disable environment-file loading and use private in-memory SQLite.
Each scenario starts fresh; successive steps within it reuse the same application
and database. The [seed](e3-defaults/seed.sql) has active IDs 11 and 22 and deleted
ID 33. The [PHP cases](tests/CoverageE3LifecycleCases.php) and
[native example](examples/coverage_e3_lifecycle.rs) specify the schema and
requests independently. Schema agreement is checked statically, not by the
runtime comparison. At runtime, PHP checks scenario order, step fixtures and
request strings before accepting observations. `GlobalIdServiceProvider` is required by PHP's existence directives
even though these requests do not use global IDs.

## Coverage and limits

| Scenario | Steps | Contract |
| --- | ---: | --- |
| `soft_cycle` | 4 | Delete/retry, restore/retry |
| `permanent_cycle` | 4 | Delete, purge/retry, no resurrection |
| `duplicate_mixed_cycle` | 4 | Duplicate, missing, active and deleted keys |
| `mixed_restore_retry` | 2 | Restore return set versus persisted changes |
| `mixed_purge_retry` | 2 | Exact physical removal and retry |
| `single_delete_selection` | 2 | Single return does not cap multikey effects |
| `single_restore_selection` | 2 | Active-first return versus deleted-only selection |
| `single_purge_selection` | 2 | Single return and two physical removals |
| `filtered_cycle` | 3 | Key/label intersection and untouched sentinels |

The nine native tests and nine PHP datasets assert complete successful responses,
returned IDs/order/cardinality, all row identities and fields, exact deletions,
unchanged row bytes and step continuity. Purge returns a removed preimage; soft
delete and restore return post-state. New timestamps need not be byte-identical
between runtimes. Snapshot deltas are **not** SQL affected-row or event counts.
`E3Observation` preserves JSON types and raw bytes; the lifecycle suite uses only
its capture/canonical helpers, not its save-response classifier.

No claim is made about observer events/vetoes, all-model atomicity, concurrency,
foreign-key cascades, non-SoftDeletes models, other drivers or application adoption.
A passing side-specific characterization is not general PHP/Rust parity.

## Restore selection differs

Native `src/execution/resolve.rs::mutation_visibility` restricts restore to
`Trashed::Only`. In Lighthouse 6.79.0 on PHP,
[`RestoreDirective::enhanceBuilder`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/SoftDeletes/RestoreDirective.php)
uses `withTrashed()`. Its
[`ModifyModelExistenceDirective`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/Schema/Directives/ModifyModelExistenceDirective.php)
modifies the selected collection before choosing a first/list response.
An already-active PHP row can therefore be returned even when its stored state
is unchanged. The fixture retains six distinct return differences (one-based steps):

| Scenario / step | Native IDs | PHP IDs |
| --- | --- | --- |
| `soft_cycle` / 4 | `[]` | `[11]` |
| `duplicate_mixed_cycle` / 4 | `[]` | `[11,33]` |
| `mixed_restore_retry` / 1 | `[33]` | `[11,33]` |
| `mixed_restore_retry` / 2 | `[]` | `[11,33]` |
| `single_restore_selection` / 1 | `[33]` | `[11]` |
| `single_restore_selection` / 2 | `[]` | `[11]` |

Persisted effects are asserted separately on both sides. The PHP comparison
and paired return differences in this section remain historical 0.4.0 evidence;
the current 0.7.0 MSRV and stable runs qualify only the native expectations.
These expectations do not decide whether native restore should later include
already-active rows or promise PHP model-event behavior.

## Null wrappers and write defaults are separate

The lifecycle suite has no save-input wrapper and does not retest or resolve the
following existing compatibility boundaries. This section records the v0.18.1
contract; it is not a new runtime result for proposed changes.

For a nullable root `input: WriteInput = {} @spread`, these inputs are distinct:
omitted wrapper, `{}`, supplied wrapper `null`, missing variable and explicit
leaf `null`. Native `src/execution/args.rs::finalize` merges object spreads and
discards non-object wrappers. PHP's
[`SpreadDirective`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/Schema/Directives/SpreadDirective.php)
retains supplied `input => null`. With stock `lighthouse.force_fill=true`,
[`SaveModel`](https://github.com/nuwave/lighthouse/blob/0f93c06315d3f3fc264c2076721ef194e270b572/src/Execution/Arguments/SaveModel.php)
passes remaining attributes to the model; the upsert path delegates to the same
save operation. If that model has no `input` handler/column, this can fail in SQL.
That is an execution fault, not a successful result or a client-safe default
rejection. Adding a column, changing force-fill or deliberately issuing invalid
native SQL would not establish compatibility.

For a scalar field with distinct SDL, SQL and existing-row values, v0.18.1 leaves
omitted fields absent on these write paths, while PHP applies SDL defaults. In
the existing create/update/upsert-existing/upsert-new experiments, both an omitted
wrapper with argument default `{}` and a literal `{}` produced eight successful
response/row differences. Insert branches used the SQL fallback in native;
update branches retained the existing value. These are separate from the eight
supplied-null-wrapper PHP faults.

### Historical 0.4.0 and PHP evidence — not current qualification

The historical comparison03 result remains **29 tests / 2,028 assertions /
21 passed / 8 failed**: the eight failures were supplied-null-wrapper SQL faults
in Lighthouse 6.79.0 on PHP versus native successes. The eight successful
omission/empty differences are separate, not eight additional failures. Historical
0.4.0 lifecycle evidence records nine native tests per compiler and nine PHP datasets /
2,151 assertions / 25 pairs / 50 sides, with six expected return differences.
These are retained historical counts, not a rerun of comparison03. Qualification
before the framework alignment passed the same nine native tests on Rust 1.99.0
and 1.100.0, plus nine PHP datasets / 2,151 assertions / 25 pairs / 50 sides on
PHP 8.6.1. That run retained all six restore-return differences. Helper controls
passed four tests / 93 assertions; selected strict Clippy, clean locked Composer
install and actual platform checks passed.
Those historical Windows GNU checks used `-Clink-self-contained=yes`, the old
compatibility **0.4.0** graph and private in-memory SQLite. They are not evidence
for the current **0.7.0** graph or the integrated #134 engine, nor stock-toolchain,
Linux, all-driver, whole-suite or CI qualification. The current 0.7.0 MSRV and
stable native test and strict-lint results are recorded separately above.
A new 0.7.0 paired comparison remains unrun and unqualified; neither root CI
nor the older lifecycle run supplies it.

The original source review used main
`8777a70fe202c337dcf76536e1553e1eac4b5979` (v0.18.1). The following is its historical
proposal snapshot, not a claim about current PR merge states or fresh behavior:

- [PR125](https://github.com/ozkanozcan/laravel-lighthouse-rust/pull/125), head
  `0c99cdcdd4d2bf8e7cedf12fd851263ed7508eb6`: defaults for ordinary inputs and
  supplied root create/createMany objects; partial-update omission remains.
  Source predicts only the literal-empty **create** case of those eight aligns.
  Omitted root arguments do not recursively acquire leaf defaults; upsert is not
  in the create allowlist. This prediction is **not an executed result**.
- [PR128](https://github.com/ozkanozcan/laravel-lighthouse-rust/pull/128), head
  `48333ab5a67dbdb661dafd72a2fcc01ffc79e453`: output null list items, not nullable
  input spread wrappers or restore selection.
- [PR130](https://github.com/ozkanozcan/laravel-lighthouse-rust/pull/130), head
  `88215a578db330178bc3e5601d638041ba8eb11f`: compatibility dependency alignment
  to Laravel Rust 0.7. Main #134 has since incorporated this alignment; this suite
  uses that upstream manifest/lock without transferring contributor-reported
  results or its own historical 0.4.0 qualification to the new graph.

### Bounded maintainer questions

1. Should nullable supplied root spread wrappers continue to be discarded in
   native, be rejected explicitly, or follow PHP's save handling? No option is
   selected here; in particular, PHP's missing-column fault is not a parity goal.
2. After the integrated defaults changes, which remaining omitted-wrapper/update/
   upsert differences are deliberate native contracts? This characterization
   leaves production defaults and their existing coverage untouched.
3. Is deleted-only restore selection the intended native contract, or should a
   separate change include already-active matches? Any event/observer contract
   needs separate evidence before changing these side-specific expectations.
