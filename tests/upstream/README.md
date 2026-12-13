# Released parser repeatability contract

`parser_repeatability.rs` is a standalone upstream contract test. On crates.io
`async-graphql-parser` **7.2.1**, parsing `directive @tag on OBJECT` sets
`is_repeatable` to `true`; the literal assertion expecting `false` fails.
This is not an ignored/expected-failure Lighthouse test, an upstream fix, or a
claim that the package enforces non-repeatability. Lighthouse retains the raw
parser flag and defers that check; it does not run a second SDL lexer.

No matching upstream issue was found in the public issue search for
`repo:async-graphql/async-graphql is_repeatable` on 2026-12-13. This executable
reproducer supplies the evidence requested in
[the maintainer comment](https://github.com/ozkanozcan/laravel-lighthouse-rust/pull/4#issuecomment-7676202087).
It uses the same released parser re-export as the library, without dependency
or source overrides. The normal library suite tests the deferred contract in
`tests/maintainer_feedback.rs`; this upstream-only test is deliberately outside
Cargo's automatically discovered integration targets.

## Reproduce in an isolated checkout

From the crate root, with the reviewed contributor `Cargo.lock` present, use
an unused integration-target name. The shell trap removes only this invocation's
copy on success, failure or interruption; it never overwrites an existing file:

```sh
test ! -e tests/parser_repeatability_probe.rs || exit 1
cp tests/upstream/parser_repeatability.rs tests/parser_repeatability_probe.rs
trap 'rm -- tests/parser_repeatability_probe.rs' EXIT
trap 'exit 130' HUP INT TERM
cargo test --locked --no-default-features --test parser_repeatability_probe parser_preserves_absent_repeatable_keyword -- --exact --test-threads=1
```

Observed result on 7.2.1: **exit 101**, `0 passed; 1 failed`, at
`a directive without the repeatable keyword must have is_repeatable == false`.
No fixture/setup/compile failure occurred. Retain the output, then verify the
copied target is absent. When a compatible released parser fixes this contract,
this test should pass; repeatability enforcement needs its own reviewed tests
before being restored.
