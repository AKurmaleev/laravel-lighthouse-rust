# Registry-only CI

This contribution adds repository automation only. `Cargo.toml`, production code,
tests and examples are unchanged from accepted upstream main
`8e6b5b522d39224fa793f6b0eb5b217e1b8f2b24`. It does not import the native-capability
branch, an engine fork, Reverb fixtures or a process supervisor.

## Review before upstream execution

The maintainer requested a separate CI review before these scripts run upstream.
On 2026-12-13, read-only GitHub API inspection confirmed that
`ozkanozcan/laravel-lighthouse-rust` belongs to a user, not an organization, and
that the contributing account has pull/read authority but no push, maintain or
admin authority there. Both repository Actions permission and fork-contributor
approval policy endpoints returned HTTP 403. Effective upstream approval policy
is therefore **unknown**; no first-contributor, trusted-contributor or later-PR-
revision approval guarantee is assumed. There is no organization policy to infer
from this user-owned repository. No settings were changed.

The [workflow](../workflows/ci.yml) instead enforces a concrete execution gate:

- No `pull_request`, `pull_request_target`, `workflow_run`, schedule, release or
  publication trigger exists. Opening or updating an upstream PR cannot run it.
- `push` is restricted to `ci/registry-only`, and **both jobs** additionally require
  the event repository to be a fork. Upstream is not a fork; a push there cannot
  execute checkout or any inline script. Other branches, including fork `main`,
  do not trigger automatic qualification.
- Upstream execution requires an explicit `workflow_dispatch` by an account
  authorized by GitHub to run workflows. The maintainer must first review the
  exact workflow, fixture and selected source revision. Once the workflow is
  accepted on the default branch, that authorized account can select a reviewed
  ref and manually run it. Merge alone does not execute it. Do not dispatch an
  unreviewed ref: dispatch grants permission to run that ref's workflow/source.
- Fork push results qualify only that fork's exact commit. They are not upstream
  execution approval, upstream checks, maintainer acceptance or registry release.
  No platform approval is bypassed, and no contributor identity is hardcoded in
  the workflow. Normal automatic upstream CI would need a separate, explicitly
  reviewed trigger/policy change.

This intentionally sacrifices automatic upstream PR status checks until the
maintainer authorizes execution. Do not configure these absent automatic checks
as required PR checks. The gate is independent of contributor trust class and
later PR revisions as long as these exact trigger/job guards remain intact.

References: GitHub's [workflow events](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows),
[manual workflow execution](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow),
and [Actions policy REST API](https://docs.github.com/en/rest/actions/permissions).

## Dependency fixture

The library retains its ignored root `Cargo.lock` convention. The tracked
`.github/ci/Cargo.lock` was generated from the unchanged baseline registry
manifest with real Cargo 1.100.1, using a fresh empty Cargo home and no source
configuration or environment overrides:

```sh
cargo generate-lockfile
```

Generation is a preparation/update operation, never part of normal verification.
The reviewed fixture SHA-256 is
`2d548ff4be11ad22f21a9333edaf2a244045a11e95bbdb0547e13be893d9870b`.
All 453 external packages have crates.io registry sources and checksums.
`async-graphql`, `async-graphql-parser`, `async-graphql-value` and
`async-graphql-derive` resolve together to **7.2.1**. There are no Git/path
external dependencies, patches, replacements, vendor sources or engine API
substitutions. Neither the aggregate branch's Git fixture nor its ignored local
lock was reused. This graph makes no claim about unreleased engine APIs.

CI restores the fixture before every normal gate. Reproduce from the crate root
with an explicitly selected installed toolchain (`1.99.0` or the recorded stable):

```sh
cp .github/ci/Cargo.lock Cargo.lock
cargo fmt --all --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D unused_must_use -D clippy::let_underscore_must_use -D clippy::unused_result_ok
cargo test --locked --workspace --no-fail-fast -- --test-threads=1
```

Repeat check/Clippy/test with `--no-default-features`. Four jobs cover core/default
on Rust 1.99.0 and stable. Two stable jobs compile `laravel,postgres` and
`laravel,mysql` without SQLite defaults, using `--lib`; these are compile checks,
not alternate-driver runtime certification. Default tests use the existing
in-memory SQLite framework seam. The three opt-in error-discard lint denials
are explicit; `-D warnings` is not a substitute. Checks, Clippy and tests are
separate required outcomes, so one failure does not hide later gate results.

The stable/default job also runs ordinary `cargo package --locked` in a fresh
`package-verification` subtarget. No `--allow-dirty` or `--no-verify` bypass is
used. Cargo normalizes, extracts and builds the packaged source, including its
LICENSE/NOTICE and declared source/test/example files. This verifies packaging,
not publication. Failures in unchanged source or released dependencies remain
real failures; this CI contribution does not silently fix or suppress them.

Update the fixture only in a separately reviewed dependency change, inspect the
complete graph/diff, then rerun every gate. The fixture pins resolution, not
hosted toolchains, native libraries or downstream consumers. Stable is mutable;
each job records actual compiler/Cargo versions, source SHA and lock digest.

## Execution and cleanup contract

Jobs use Ubuntu 24.04, a 30-minute deadline, two Cargo build jobs, explicitly
selected `RUSTUP_TOOLCHAIN`, and foreground Cargo. The only action is
`actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803` (v6), with
`persist-credentials: false`. Repository permissions are `contents: read`; no
custom secrets, caches, artifact upload, service, deployment or publish step is
configured. Pinned checkout action metadata, entrypoint, Git/authentication
source and executable bundle were inspected; a SHA pin is not a complete
third-party security audit. Dependencies/toolchains are downloaded normally.

Before allocation, each job inventories its exact private
`RUNNER_TEMP/lighthouse-owned-target`. Non-recursive exclusive creation is the
ownership boundary: a pre-existing directory is never adopted or removed.
The allocating step catches failures after creation, including environment-file
open/write/close failures, and removes/verifies its owned target locally before
propagating the original exception. Cleanup/verification errors are attached as
secondary notes, never replacements for the initiating export failure.

Only successful environment-file handoff enables the normal `always()` cleanup
step. That step validates the exact expected non-symlink target, attempts removal
and absence verification independently, and raises aggregated failures. A failed
cleanup makes the job fail even if Cargo passed; earlier work failures remain in
their own failed steps. No broad removal or shared-cache cleanup is performed.
The target contains the package-verification subtarget too. Logs remain in
Actions before the exact build cache is deleted.

A finite external evidence harness executes the exact inline Python bytes and
injects failures only at filesystem/export/removal boundaries. It covers export
failure after allocation, existing-path preservation, successful handoff/removal,
removal and verification failures, combined primary/cleanup failures, and symlink
rejection. The harness is not shipped as an application test or a CI supervisor.

Hard cancellation, runner loss or a process that defeats ordinary termination
can prevent `always()`/step-local cleanup. GitHub retains runner, process,
toolchain and Cargo-home lifecycle custody; VM destruction is not independently
observed. Failed cleanup must be reported, not represented as successful disposal.
