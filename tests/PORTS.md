# Lifecycle test provenance

## Identity and limits

Oracle: **nuwave/lighthouse v6.72.5**, commit **`574cdcfe20331cb8bb8c3a82288a3d78f9656561`**.
PHP sources were read, not executed. This slice adapts **5 distinct original methods into 5 Rust tests**;
none has a data provider. These are observable contract adaptations, not PHP container/class identity or
complete original-suite parity. Original **Copyright (c) 2018 Christopher Moore** and the full MIT notice remain
in adapted test files and [NOTICE](../NOTICE); the Rust [LICENSE](../LICENSE) is unchanged.

## Included PHP methods

All source links pin the immutable oracle commit. `lifecycle.rs::http` requires the `laravel` feature and uses
the real Laravel application/provider `/graphql` seam with isolated in-memory SQLite.

| PHP source and method | Rust destination | Assertions and adaptation |
|---|---|---|
| [ManipulateASTTest.php](https://github.com/nuwave/lighthouse/blob/574cdcfe20331cb8bb8c3a82288a3d78f9656561/tests/Unit/Events/ManipulateASTTest.php)::`testManipulateTheAST` | `lifecycle.rs::test_manipulate_the_ast` | Query replacement produces `foo: 42`; mutable native Document and explicit resolver replace PHP event/class registration. |
| [ManipulateResultTest.php](https://github.com/nuwave/lighthouse/blob/574cdcfe20331cb8bb8c3a82288a3d78f9656561/tests/Unit/Events/ManipulateResultTest.php)::`testManipulateTheResult` | `lifecycle.rs::test_manipulate_the_result` | Lending callback changes `foo: 42` to `43`. |
| [LifecycleEventsTest.php](https://github.com/nuwave/lighthouse/blob/574cdcfe20331cb8bb8c3a82288a3d78f9656561/tests/Integration/LifecycleEventsTest.php)::`testDispatchesProperLifecycleEvents` | `lifecycle.rs::test_dispatches_proper_lifecycle_events` | Projection onto AST/start/extensions/result/end; adds duplicate-key, absent contribution and final-response observations. Excludes PHP request/schema-string/namespace event families. |
| [ErrorTest.php](https://github.com/nuwave/lighthouse/blob/574cdcfe20331cb8bb8c3a82288a3d78f9656561/tests/Integration/ErrorTest.php)::`testSplitsErrorsForMultipleOperations` | `lifecycle.rs::http::test_splits_errors_for_multiple_operations` | Independent Foo/Bar safe errors and debug extensions; returned errors replace thrown exceptions, explicit `data:null` replaces omitted data. Adds malformed member, successful mutation, fresh state and successive request. |
| [ErrorTest.php](https://github.com/nuwave/lighthouse/blob/574cdcfe20331cb8bb8c3a82288a3d78f9656561/tests/Integration/ErrorTest.php)::`testReturnsPartialDataIfNullableFieldFails` | `core.rs::nullable_field_failure_preserves_original_success_fixture` | Exact Int fixture, `success:1`, `fail:null`, one safe internal error, debug-only `fail` diagnostic and path `["fail"]`; no PHP exception identity claim. |

## Native controls owned by this slice

These **18 additional tests** do not increase the PHP-method count:

- `ast_hooks_can_repair_missing_references` and `validates_final_references_and_preserves_no_hook_diagnostics`
  move from the retained aggregate's extensions test file into lifecycle ownership.
- `validates_manipulated_ast_before_freezing_plans`, `ast_hooks_follow_builtin_manipulation`,
  `ast_hook_preserves_generated_relay_node_fields`: final references/directives/resolvers, generated pagination
  and Relay fields; unchanged no-hook diagnostics. Private marker admission requires an unchanged definition
  recorded by actual builtin generation outside the mutable AST, not merely matching field syntax.
- `relay_private_marker_requires_builtin_generation`: rejects canonical source-authored/no-op-hook,
  hidden source, hook-forged and altered-generated private Relay bindings; retains genuine generation.
- `ast_hooks_do_not_hide_invalid_discarded_directives`: exact baseline errors survive visibility removal
  for unknown field/argument directives, invalid hide/field arguments and show-filtered fields.
- `finalizes_ordinary_failures_without_hiding_primary_errors`: all four failure stages, exact primary/end
  message order/count, callback order, retained contributions and partial data mutations.
- `parse_rejection_does_not_start_execution`, `complexity_rejection_finalizes_execution`,
  `validation_rejection_finalizes_without_resolver_effects`: parse gate versus normal finalization.
- `hook_errors_have_no_fabricated_source_location`: safe error without invented query location.
- `cancellation_drops_state_without_running_end_hooks`, `isolates_concurrent_operation_state`: explicit drop,
  fresh actors/variables/operation names, bounded joined tasks; no async-drop/rollback/durability claim.
- `lifecycle_complexity_uses_the_supplied_parsed_operation`,
  `supplied_ast_complexity_without_hooks_precedes_resolver_effects`,
  `complexity_uses_selected_operation_variable_defaults`: authoritative AST and selected-operation defaults
  before resolver effects, with and without hooks.
- `extension_null_is_not_an_absent_contribution`: explicit null overwrite versus absence; a `Cell` capture
  proves operation callbacks can be Send without Sync, while the response callback borrows across await.

## Sensitivity and dependency identity

Source baseline: accepted upstream `8e6b5b522d39224fa793f6b0eb5b217e1b8f2b24`.
Extraction source: retained aggregate `ef1fbc1f079ea341746d75f5ebde08a601bc25a3`, not a feature dependency.
Manifest unchanged: registry async-graphql 7.2, edition 2024, MSRV 1.99. Independently generated developer lock
resolves engine/parser/value/derive to **crates.io 7.2.1**, without source overrides. Root lock stays ignored
under the existing library convention; no pending-CI workflow or fixture is part of this candidate.

The frozen first AST tracer failed with missing API (`E0599`), then passed unchanged: API/compile red, not
behavioral regression evidence. The immediate ordinary-error gate likewise had missing callback APIs, then
passed with minimal callback execution/finalization. The unchanged nullable control passed on both accepted
baseline source and candidate: characterization, not an invented fix. AST repair/final checks, parse gating,
parsed-AST complexity and selected-operation defaults each produced real failing assertions before the
corresponding extraction hunk and passed identically afterward. Existing extracted behavior is not described
as historical test-first development. A separate disposable package copy additionally omitted only each
parsed-AST/defaults fix, observed the intended behavior red, restored the exact candidate file, and passed the
identical test with unchanged assertions. No engine sources or shared worktrees were altered.
Result mutation/stage order, pagination visibility, cancellation,
privacy, concurrent state, HTTP batch, explicit null and engine-validation finalization passed as
characterizations once their required supporting APIs existed.

The additional validation-finalization test initially used an incorrect engine-error spelling. That was a
test-expectation setup failure, not production red; the exact released engine's `Unknown field` contract was
then frozen and characterized without changing production code. No original frozen assertion was weakened.

The two native review regressions above were frozen separately and each produced actual behavior red before
its corresponding production fix, then passed unchanged. Existing repair/generation/lifecycle controls remain
unchanged. Earlier qualification receipts describe their earlier heads, not the reviewed fixed candidate.
These controls add no PHP method ports and require no engine or executable-directive extension changes.

Exact commands, frozen test bytes, hashes, diagnostic/setup classifications, compiler identities and final
qualification results are retained in the implementation handoff evidence. Passing a focused cycle is not a
claim that unrun full quality/package gates or upstream CI passed.

## Excluded and retained

Executable directives/middleware, directional scalar codecs, automatic document caching and subscriptions
remain outside this slice. Their source/tests and mixed engine-completion controls remain retained in the
aggregate under author custody. Existing field-result cache/auth/native transaction behavior is unchanged;
Subscription schema rejection remains covered by baseline regressions. No aggregate test totals or historical
fork results are attributed to this candidate.
