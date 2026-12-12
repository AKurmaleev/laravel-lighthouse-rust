# CI dependency resolution

The library keeps its existing ignored root `Cargo.lock` convention. This reviewed
fixture preserves the dependency resolution used for native-capability acceptance:

- `Cargo.lock` SHA-256: `de2d7fb462ea1f24148a74f266000d521ca79cc0f751a98927343689b367f003`.
- `async-graphql`, parser, value and derive: `7.2.1`, all from
  `https://github.com/AKurmaleev/async-graphql` at
  `6545e9b43f5f93ecf29282191e3f5ea82f54e4ee`.
- Formatter-only successor to historical engine pin `d1936e160954249d4e25793bace2508671534a5c`;
  only the four Git source identities changed in the lock, not dependency versions/features.
- No local source overrides, registry engine duplicate or 8.x substitution.

[CI](../workflows/ci.yml) copies this file to the ignored root lockfile, then uses
`--locked` for every Cargo check, Clippy and test command. To reproduce locally:

```sh
cp .github/ci/Cargo.lock Cargo.lock
cargo fmt --all --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D unused_must_use -D clippy::let_underscore_must_use -D clippy::unused_result_ok
cargo test --locked --workspace --no-fail-fast -- --test-threads=1
```

Repeat check/Clippy/test with `--no-default-features`. CI runs both configurations
on Rust `1.99.0` and stable; it also checks `laravel,postgres` and `laravel,mysql`
without default features. Driver checks are compilation evidence only; integration
tests use in-memory SQLite. Default-feature tests include every native subscription,
queue and transport target; no `search`-only test selection replaces that suite.

Changes to the dependency graph require a separately reviewed fixture update and
rerunning the matrix, not lock regeneration during a normal CI run. This fixes
Cargo resolution only: stable Rust and runner/native libraries can change, so it
is not bit-for-bit artifact reproducibility or downstream dependency compatibility
proof. The fixture does not constrain downstream Git consumers and is not included
in the crate's explicit package file list.

The workflow uses unprivileged `pull_request`/`push`, read-only repository
permissions, checkout without persisted credentials, finite job deadlines and no
external services, deployment or release steps. Fork workflow approval and exact
revision results must be inspected before declaring CI green. MSRV is a required
CI gate, not inferred from a stable-only local pass.

Required engine APIs remain unreleased. See [dependency status](../../README.md#temporary-engine-fork):
the separate upstream 8.x draft is not this 7.2.1 pin, and registry publication
remains blocked until released APIs or an approved publication solution exist.
