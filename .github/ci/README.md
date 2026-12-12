# CI dependency resolution

The library keeps its existing ignored root `Cargo.lock` convention. This reviewed
fixture preserves the dependency resolution used for native-capability acceptance:

- `Cargo.lock` SHA-256: `0f7f00d11e9b4b32f71230974f98dafb42b28c902cca4cb713ec5a15b651ce12`.
- `async-graphql`, parser, value and derive: `7.2.1`, all from
  `https://github.com/AKurmaleev/async-graphql` at
  `b86e949d0dff18169bc1f1aeec95e1c66ba9dd9d`.
- Safe rebuilt-schema reuse successor to historical formatter pin `6545e9b43f5f93ecf29282191e3f5ea82f54e4ee`.
  Four coordinated Git identities change. Test-only real Reverb/Pusher qualification adds
  `laravel-rust-reverb 0.3.0`, `tokio-tungstenite/tungstenite 0.29.0`, and `data-encoding 2.11.1`;
  existing dependency versions are unchanged. Dependency feature/platform edges are reviewed with the fixture.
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
shared external services, deployment or release steps. The stable/default job additionally runs
`python3 .github/ci/reverb-interop.py`: one explicit opt-in test against a task-owned real native
Reverb process. The runner discovers its executable through Cargo JSON, binds loopback port 0,
uses an empty temporary application directory and synthetic credentials, and stops/waits/removes
its owned resources in finally. `python3 -B .github/ci/test_reverb_interop.py` separately checks
terminate/wait/kill/reader/pipe cleanup failures, combined errors and original error context through
the real supervisor with mocked OS boundaries. Cleanup errors remain failures; later cleanup attempts
are not skipped. Ordinary suites ignore this opt-in case; the explicit CI step
must pass before claiming live native Reverb/Pusher wire qualification. No browser Echo SDK or
cross-process SQLite durability claim follows. Fork workflow approval and exact
revision results must be inspected before declaring CI green. MSRV is a required
CI gate, not inferred from a stable-only local pass.

Required engine APIs remain unreleased. See [dependency status](../../README.md#temporary-engine-fork):
the separate upstream 8.x draft is not this 7.2.1 pin, and registry publication
remains blocked until released APIs or an approved publication solution exist.
