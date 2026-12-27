# Execution conformance suite

`src/engine.rs` is the only file that names the GraphQL engine. This suite describes what an engine behind it has to
do: it sends requests through the public API and compares the responses with what the
[GraphQL specification, October 2021](https://spec.graphql.org/October2021/) asks for. It covers sections 6
(Execution) and 7 (Response), the coercion rules of section 3 that execution relies on, and a few introspection
queries. Validation (section 5) appears only where a missed rule would change what runs.

The suite needs no database and no framework, so it runs with and without default features:

```sh
cargo test --locked --test conformance
cargo test --locked --no-default-features --test conformance
```

## Writing a case

`fixture.rs` has the schema and its resolvers, which return fixed data and record when they start and end.
`harness.rs` has the table helpers. The other files hold the cases, one file per area.

```rust
case(name, query, variables, operation_name, expected_response)
data(name, query, expected_data) // no variables, no operation name, no errors
```

- `data` is compared in full, including the order of the response keys.
- Errors are compared by `path`, in any order. Each needs a message and a location. The specification does not fix the
  wording of messages, so an expected error names `message`, `locations` or `extensions` only when the query or the
  resolver determines them.
- `request_error()` expects a request that fails before execution: errors without a path, no data, and no resolver
  that ran.
- `.resolves(&[...])` checks which resolvers ran, in any order. `.runs(&[...])` checks the exact order of their starts
  and ends.
- `.known_failure("reason")` marks a case that the current engine fails. The expectation stays what the specification
  says. When the case starts to pass, the test fails and asks for the mark to be removed. Remove its row below as well.

Test one rule per case and put the section number next to it. Keep unrelated known failures out of a new case. For
example, give `y` in a `Point` unless the case is about its default.

To see the response of every known failure, run the suite with `-- --nocapture`.

## Known failures

A reason that starts with `crate:` comes from code outside the engine. A new engine alone does not fix it.

| Section | Request | Expected | Now |
| --- | --- | --- | --- |
| 3.5 | `query($v: Int) { args(int: $v) }` with `{"v": 1.0}` | `1` | the request is rejected |
| 3.5.1 | `{ args(int: 2147483648) }`, also as a variable | request error | accepted |
| 3.5.1 | `{ tooLarge }`, an `Int` that resolves to 2147483648 | field error | `2147483648` |
| 3.5.1 | `{ fraction }`, an `Int` that resolves to 1.5 | field error | `1.5` |
| 3.5.1 | `{ word }`, an `Int` that resolves to `"one"` | field error | `"one"` |
| 3.5.2 | `{ notANumber }`, a `Float` that resolves to `"NaN"` | field error | crate: `null` without an error |
| 3.5.3 | `{ objectAsString }`, a `String` that resolves to an object | field error | the object |
| 3.9 | `{ args(color: "RED") }` | request error | accepted |
| 3.10 | `{ args(point: {x: 1}) }` where `y` defaults to 5, also as a variable | `y` is 5 | `y` is absent |
| 3.10 | `{ args(point: 1) }` | request error | the resolver receives `1` |
| 3.10 | `query($v: Int) { args(point: {x: 1, y: $v}) }` without `v` | `y` is 5 | `y` is null |
| 3.10 | `query($v: Color) { args(point: {x: 1, y: 2, color: $v}) }` without `v` | no `color` | `color` is null |
| 5.3.2 | `mutation { save(x: 1) ... on Mutation { save(x: 2) } }` | request error | `save` runs, then a field error |
| 5.8.5 | `query($v: Int) { required(n: $v) one }` with `{"v": 1}` | request error | accepted |
| 6.1.2 | `query($v: Int!) { required(n: $v) one }` without `v` | request error | `one` runs, `required` is left out of `data` |
| 6.1.2 | `query($v: Int!, $s: Boolean!) { one required(n: $v) @skip(if: $s) }` with `{"s": true}` | request error | no error |
| 6.3 | `{ one @skip(if: true) }` | `{}` | `data` is null |
| 6.3 | `{ box { a @skip(if: true) } one }` | `box` is `{}` | `box` is null |
| 6.3 | `{ pet { ... on Dog { barks } } }` where the pet is a cat | `pet` is `{}` | `pet` is null |
| 6.3.1 | `mutation { touch { a } save touch { slow } }` | `slow` runs before `save` | `slow` runs after `save` |
| 6.3.2 | `{ box { a @skip(if: true) } box { b } }` | `box` has `b` | `box` is null |
| 6.3.2 | `{ pet { ... on Pet { ... on Cat { lives } } } }` | `lives` is 9 | `pet` is null |
| 6.3.2 | `{ animal { ... on Pet { ... on Dog { barks } } } }` | `barks` is true | `animal` is null |
| 6.4.1 | `query($v: Int) { args(int: $v) }` without `v` | no `int` argument | `int` is null |
| 6.4.1 | `query($v: Int) { defaulted(n: $v) }` without `v`, where `n` defaults to 7 | `n` is 7 | `n` is null |
| 6.4.1 | `query($v: Int = 3) { required(n: $v) one }` with `{"v": null}` | field error on `required` | the request is rejected |
| 6.4.3 | `{ boxGrid { a } boxGrid { b } }`, a list of lists | items have `a` and `b` | items have `a` |
| 6.4.3 | `{ boxesWithNull { a } }`, a `[Box]` with a null item | the item is null | the item is `{"a": null}` |
| 6.4.3 | `{ petsWithNull { __typename } }`, a `[Pet]` with a null item | the item is null | null with an error |
| 6.4.3 | `{ matrixWithNull }`, a `[[Int]]` with a null item | the item is null | null with an error |
| 6.4.3 | `{ intsOfStrict }`, an `[Int!]` that resolves to `[1, null, 3]` | null and a field error | `[1, null, 3]` |
| 6.4.3 | `{ matrixOfStrict }`, an `[[Int!]]` with a null in the last list | the last list is null, with a field error | the null stays in the list |
| 6.4.3 | `{ listAsLeaf }`, an `Int` that resolves to `[1]` | field error | `[1]` |
| 6.4.4 | `{ colors }`, a `[Color]` with one unknown value | that item is null | crate: the whole list is null |
| 7.1 | `{ unknown }` | no `data` entry | crate: `data` is null |
| 7.2.2 | `{ slow one }` where `slow` finishes last | `slow` comes first | `one` comes first |
