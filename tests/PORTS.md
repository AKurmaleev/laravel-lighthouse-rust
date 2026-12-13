
# Test provenance

Lifecycle hooks below are inherited from accepted PR #3 (`ccbec05784692910c67cbb83213936227ef84d76`).
PR #4 adds eight distinct directive/middleware PHP method adaptations, not the already-owned nullable-error
fixture: **13 distinct PHP methods total**, counted once. Historical extraction baselines and sensitivity records
remain labelled below; no PHP suite was executed. Post-merge composition controls are native Rust tests only.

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

# Directive and middleware test provenance

## Oracle and limits

Oracle: [nuwave/lighthouse v6.72.5](https://github.com/nuwave/lighthouse/tree/574cdcfe20331cb8bb8c3a82288a3d78f9656561),
commit `574cdcfe20331cb8bb8c3a82288a3d78f9656561`. Original PHP sources were read, not executed.
Adapted portions retain **Copyright (c) 2018 Christopher Moore** and the complete original MIT notice in
`NOTICE`, `tests/extensions.rs`, and `tests/core.rs`. This project's `LICENSE` is unchanged.

The directive slice adds **eight selected original method contracts**. The ninth row below documents the
shared nullable-error compatibility fixture already supplied by accepted lifecycle PR #3; it is not another
port, test function or license block. These are not full PHP-method parity claims, a PHP suite result,
or a percentage of Lighthouse. Additional native controls are listed separately. No aggregate historical
cache/scalar/subscription counts or engine-fork results apply to this registry-only slice.

All PHP links below are relative to the immutable oracle root above. The selected methods have no providers.
Public seams are `GraphQL::build`/`execute_json` and the real `LighthouseServiceProvider` application `/graphql` route.
Only external data-source/cache boundaries use fixtures; the parser/planner/wrapper/executor remain real.

## Selected original methods

| Original PHP path / method | Rust destination | Observable contract and adaptation | Extraction sensitivity |
|---|---|---|---|
| `tests/Unit/Schema/DirectiveLocatorTest.php::testCreateSingleDirective` | `extensions.rs::test_create_single_directive` | Named callback binds `answer`, `Query`, `foo`; response is exactly `foo: 42`. Replaces PHP `FieldResolver` instance inspection, not `@hasMany` relationship semantics. | Missing registration/module API red, then identical green. |
| `tests/Integration/FieldMiddlewareTest.php::testTransformsArgsBeforeCustomFieldMiddleware` | `extensions.rs::test_transforms_args_before_custom_field_middleware` | Padded literal input becomes exact `foo.id == "foo"` before middleware observes it. Native callback replaces PHP class discovery. | Missing middleware API red, then identical green. |
| `tests/Integration/FieldMiddlewareTest.php::testFieldMiddlewareResolveInDefinitionOrder` | `extensions.rs::test_field_middleware_resolve_in_definition_order` | Guard denies before gate/custom callback with exact `Unauthenticated.`. Not complete PHP internal ordering or a non-null completion proof. | Immediate pass after middleware extraction: characterization. |
| `tests/Integration/FieldMiddlewareTest.php::testHydratesGlobalFieldMiddleware` | `extensions.rs::test_hydrates_global_field_middleware` | Global callback sees Query/foo/empty args and returns true. `ResolveInfo` replaces PHP definition-node/container identity. | Characterization. |
| `tests/Unit/Schema/Factories/DirectiveFactoryTest.php::testConvertDirectiveFromNodeToExecutable` | `extensions.rs::test_convert_directive_from_node_to_executable` | Exact foo/baz names/descriptions, Int argument, OBJECT location and the parser-reported repeatable flag for an explicit keyword. No absent-keyword discrimination or PHP executable/AST object identity claim. | Missing retained-definition API red, then identical green. |
| `tests/Unit/Schema/DirectiveLocatorTest.php::testResolvesExplicitlySetClassInsteadOfScannedNamespaces` | `extensions.rs::test_resolves_explicitly_set_callback_instead_of_builtin` | Explicit `@field` callback override; second registration returns 42. No PHP namespace discovery; last-registration execution is additional. | Missing override API red, then identical green. |
| `tests/Unit/Schema/DirectiveLocatorTest.php::testThrowsIfDirectiveNameCanNotBeResolved` | `extensions.rs::test_throws_if_directive_name_cannot_be_resolved` | Rejects unknown foobar with native `SchemaError`, not PHP exception identity. | Characterization. |
| `tests/Unit/Schema/DirectiveLocatorTest.php::testThrowsExceptionWhenMultipleFieldResolverDirectives` | `extensions.rs::test_throws_when_multiple_field_resolver_directives` | Rejects custom/custom and custom/builtin multiple resolvers. PHP fixture instead uses hasMany/belongsTo and class-qualified exception text. | Characterization. |
| `tests/Integration/ErrorTest.php::testReturnsPartialDataIfNullableFieldFails` | `core.rs::nullable_field_failure_preserves_original_success_fixture` | Original Int fixture: `{"success":1,"fail":null}`, one safe internal error, debug-only `fail`, exact `["fail"]` path. Native returned errors replace PHP exceptions. | Immediate pass on accepted-main registry baseline and candidate: characterization, not fabricated red. |

## Additional native controls

`tests/extensions.rs` separately covers:

- Entry order: global registration order, then SDL field order, reverse unwind, processed literal/variable inputs,
  modified `ResolveInfo`, native guards and pre-resolution authorization before short-circuit callbacks.
- Builtin resolvers, attribute fast paths and **field-result** `@cache` hits all pass through wrappers.
- Explicit metadata, exact definition agreement, valid locations/arguments/defaults/input references, exclusive
  resolvers, explicit builtin override, repeatable occurrences and independent default hydration.
- Parser metadata/occurrence retention, descriptions/defaults containing keyword text, Unicode/CRLF and a leading `|`.
  No handwritten lexer or repeatability enforcement; the released parser's absent-keyword defect is reproduced separately.
- `middleware_preserves_downstream_errors`: `{ failure: foo success }`, exact data
  `{"failure":null,"success":42}`, one `denied` error, exact `["failure"]` path. Missing global middleware API
  was compile red; the unchanged runtime contract passes on released 7.2.1 after minimal middleware extraction.
- Native declaration-duplication rejection and final builtin-generated input-type reference validation; these
  are newly authored native controls, not the lifecycle agent's AST-hook tests.
- `http::configured_directive_executes_and_denies_over_http`: actual provider and in-memory SQLite application,
  configured resolver/middleware, denial with aliased sibling success, one safe error/path/no private extensions,
  no denied resolver invocation, and a clean successive HTTP request. Immediate pass: characterization.

`tests/review_regressions.rs` includes these original directive-owned extraction controls:

- `custom_directive_model_does_not_change_native_query_ownership`
- `duplicate_directive_use_arguments_are_rejected_before_map_conversion`
- `schema_annotations_are_not_silently_discarded`

Each reproduced an actual intended behavioral failure in the isolated extraction before its package fix was
introduced, then passed unchanged on the same registry graph. That proves sensitivity of these extracted
contracts; it is not a claim about historical test-first development of the retained monolith.

Independent static review added native controls only (no additional PHP-method ports):

- `rejects_executable_resolver_on_interface_fields` and `rejects_executable_middleware_on_interface_fields`:
  separate actual behavior reds for silently accepted interface callbacks, then unchanged build-rejection/no-callback
  assertions pass. `interface_field_metadata_remains_supported` is a positive characterization.
- `directive_argument_annotations_reject_unknown_directives`: actual behavior red in both registration/source SDL,
  then unchanged semantic rejection passes. `directive_argument_annotations_enforce_semantic_contracts` characterizes
  wrong location, required/invalid values, valid/repeated metadata and pre-map duplicate rejection. The earlier
  non-repeatability expectation is superseded by the maintainer-requested deferral described below.
- `generated_enum_directive_defaults_validate_after_builtin_transforms` and
  `generated_enum_directive_values_validate_after_builtin_transforms`: separately frozen intended behavior reds for
  valid generated `Trashed` enum default/supplied values, then identical greens after moving constant validation to
  the final builtin-transformed document. `final_directive_constants_reject_invalid_enum_and_non_input_references`
  and `private_builtin_annotations_remain_unavailable_in_source_sdl` retain negative admission/type controls.

A subsequent visibility-boundary review added native controls only (no new PHP ports):

- `visibility_does_not_discard_invalid_custom_directive_constants`: one frozen behavior regression covers
  `@hide`/`@show` on object fields and their arguments. All four invalid schemas built successfully before
  retaining admitted usages; the identical test then rejects each invalid literal against final input types.
- `visibility_retains_interface_metadata_constant_checks`: post-fix characterization rejects invalid metadata
  constants on removed interface fields and their arguments, not an independently claimed red/green cycle.
- `hidden_custom_directive_constants_use_final_generated_types`: post-fix characterization accepts generated
  `Trashed` defaults/supplied values on hidden fields/arguments while verifying those fields stay out of client SDL.

These review fixes require new-head qualification; historical candidate/fork passes do not transfer automatically.

The consuming `Next` compile-fail doctest rejects second use. A compiling module example exercises shared/Send
callbacks and genuine continuation lifetimes. Wrapper errors/cancellation do not promise rollback of completed
native transactions or external effects; no new whole-operation transaction or asynchronous-drop finalizer exists.

## Maintainer feedback revision

[PR #4 comment 7676202087](https://github.com/ozkanozcan/laravel-lighthouse-rust/pull/4#issuecomment-7676202087)
authorizes these contract changes, not weaker auth/visibility/error assertions:

- `maintainer_feedback.rs::stricter_schema_parsing_requires_a_directive_registration`: frozen behavioral red for
  both `schema @link(...)` and duplicate declarations, with/without global middleware; identical green after strict
  parsing becomes opt-in through `DirectiveExtension`. Existing duplicate-declaration rejection now uses that
  registration setup; its rejection assertion remains. Registered schema/duplicate-argument negatives remain intact.
- `maintainer_feedback.rs::repeated_annotations_do_not_depend_on_unreliable_repeatability_metadata`: frozen
  build-rejection red, then identical green after dropping the lexer/check. The former non-repeatability rejection
  tests now explicitly accept repeated occurrences, including directive-argument annotations. Keyword recovery
  expectations become raw-parser/retained-string checks; they no longer claim to distinguish an absent keyword.
- `upstream/parser_repeatability.rs`: standalone intended contract actually fails on registry parser 7.2.1.
  It is an upstream reproducer, not a skipped/ignored/expected-failure Lighthouse test. See its README for invocation
  and cleanup. The production feature does not depend on that unfixed contract.
- Empty-middleware execution uses borrowed inputs instead of allocating middleware `ResolveInfo`/`Next`.
  Existing core/extension/review tests and full default suites pass before and after this behavior-preserving
  change with unchanged assertions, including transformed inputs, continuation forwarding, native authorization,
  cache hits, nested CRUD/transactions, alias/sibling errors and provider HTTP. No measured speedup claim.

All original PHP-method contract adaptations and complete license notices remain, with the shared nullable
fixture counted once. No inheritance, scalar codecs, caches or engine modifications are introduced.

## Post-merge composition

PR #3 merged on 2026-12-13; PR #4 is rebased onto accepted main
`ccbec05784692910c67cbb83213936227ef84d76`, not the former unmerged hooks branch.
`tests/lifecycle.rs`, `src/lifecycle.rs` and authoritative request-AST complexity analysis are inherited unchanged.
`tests/directive_lifecycle.rs` adds eight native public-boundary controls:

- One frozen combined regression command observed hook-added invalid directive constants and hook repairs
  to surviving constants both fail on the initial rebased candidate, then pass unchanged after validating final
  AST usages. This was a combined red/green cycle, not two separate vertical cycles.
- Hook-added resolver and middleware annotations on interface fields both built silently; the frozen regression
  then passed after reusing the existing interface validator at final admission, without adding inheritance.
- Hidden-field invalid constants remain rejected against final types: characterization, not a new red claim.
  Only builtin-discarded fields are retained outside the mutable AST, not an entire stale source document.
- Generated input types/defaults, AST hooks, custom resolver/middleware, field input defaults and operation
  hooks compose once; authoritative supplied AST plus selected-operation variable defaults reject excess
  complexity before a second resolver/wrapper effect. Passing characterization; an initial fixture-only missing
  default in the test complexity callback was corrected before freezing it, not counted as production red.

Independent review added two separately sequenced native regressions, with no additional PHP ports:

- `hook_removed_registered_definition_returns_schema_error`: the frozen public test first panicked in a
  registered-definition map index. After checked lookups and final registration/definition identity checks,
  the identical test returns `SchemaError::Definition` for removed definitions, including unused registrations;
  a legitimate registered argument-default repair still builds. Additional fixtures are green controls, not
  separately observed baseline reds. Both former indexes, including discarded-field constant lookup, are checked.
- Only after that green, `hook_cannot_move_executable_directives_to_type_locations` was frozen and run:
  both resolver and middleware registrations silently built after their locations/usages moved to OBJECT.
  The unchanged test then rejects both through final validation against registered callback behavior.
  Metadata at valid type-system locations and executable argument-default repairs remain supported;
  no callback is executed during these build checks. Existing interface rejection remains intact.

A follow-up frozen public regression, `whole_document_replacement_preserves_registration_authority`,
first asserts builtin visibility actually removed the source's hidden field, then replaces the entire document.
It observed an invalid retained `@tag(n: "bad")` usage build successfully before the fix, then passed unchanged
with exact `SchemaError::Definition` rejection after the fix. Registration identity is reprojected from the
immutable configured registry after every successful AST hook, before following hooks and all final validation.
The same test keeps a valid whole-document replacement with registered metadata and an argument-default repair
as a green positive control. No new PHP ports or new public API; earlier frozen observations remain historical.

The existing private-source-marker rejection now asserts accepted main's exact stronger reserved/provenance
message instead of the pre-merge generic unknown-directive message. This is base-contract reconciliation,
not relaxed rejection. Parser opt-in, deferred repeatability and the empty-middleware native path are unchanged.

## Dependency and verification boundary

Current accepted source base: `ccbec05784692910c67cbb83213936227ef84d76` (upstream main after PR #3).
Original extraction base `8e6b5b522d39224fa793f6b0eb5b217e1b8f2b24` is historical; CI #2 is not a source dependency.
The manifest retains registry `async-graphql = "7.2"`; engine/parser/value/derive resolve together to crates.io
**7.2.1** with no Git/path/patch/vendor/config override. The candidate-owned ignored `Cargo.lock` is generated
and frozen for validation; no pending CI fixture/workflow is shipped here. Downstream consumers resolve their
own dependency graph; an ignored contributor lock does not constrain them.

Qualification evidence is tied to exact source/lock/compiler/features in the implementation handoff, not to
historical monolith results. Required gates are core/default MSRV 1.99 and stable check, mandatory error-discard
Clippy, full workspace tests/doctests, formatting, PostgreSQL/MySQL compile-only and ordinary clean
`cargo package --locked`. A local native run does not establish another platform/MSRV, package publication,
upstream execution approval or maintainer acceptance. Any blocked/unrun gate remains explicitly unqualified.

## Exclusions and retained ownership

PHP directive object identity, inheritance, automatic namespace scanning, base/non-base hydration and container
semantics are not ported. `testCreateMultipleDirectives`' PHP class-count fixture is not claimed by runtime
wrapper-order coverage. Existing builtin directive tests are compatibility coverage, not new original method ports.

AST-hook repair/final-reference tests and lifecycle public APIs belong to accepted main and are retained,
not re-ported by the directive delta. No scalar codec, query-document/validation cache,
subscription/broadcast/queue/transport, Reverb, or unreleased engine API is added. Existing non-null baseline engine limitations are not redefined or claimed fixed.
The original monolith, mixed scalar/cache tests and engine/evidence trees remain with the user/parent custodian;
no source is retired by this extraction.
