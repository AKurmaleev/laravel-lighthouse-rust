//! Execution conformance at the engine boundary: requests and the responses the GraphQL specification (October 2021)
//! asks for, whichever engine runs them.
//!
//! See `tests/conformance/README.md` for how the cases are written and which ones the current engine fails.

#[path = "conformance/directives.rs"]
mod directives;
#[path = "conformance/fields.rs"]
mod fields;
#[path = "conformance/fixture.rs"]
mod fixture;
#[path = "conformance/fragments.rs"]
mod fragments;
#[path = "conformance/harness.rs"]
mod harness;
#[path = "conformance/introspection.rs"]
mod introspection;
#[path = "conformance/lists.rs"]
mod lists;
#[path = "conformance/nulls.rs"]
mod nulls;
#[path = "conformance/operations.rs"]
mod operations;
#[path = "conformance/response.rs"]
mod response;
#[path = "conformance/scalars.rs"]
mod scalars;
#[path = "conformance/variables.rs"]
mod variables;
