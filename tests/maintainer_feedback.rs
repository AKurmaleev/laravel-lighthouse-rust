//! Native regressions for PR #4 maintainer feedback; not PHP method ports.
use laravel_lighthouse::{DirectiveExtension, GraphQL, Lighthouse};

#[test]
fn repeated_annotations_do_not_depend_on_unreliable_repeatability_metadata() {
    for keyword in ["", "repeatable"] {
        GraphQL::build(
            Lighthouse::new()
                .schema_sdl("type Query @tag @tag { value: Int }")
                .directive(DirectiveExtension::metadata(format!(
                    "directive @tag {keyword} on OBJECT"
                ))),
        )
        .expect("repeatability enforcement is deferred until the released parser preserves the keyword");
    }
}

#[test]
fn stricter_schema_parsing_requires_a_directive_registration() {
    let mut outcomes = Vec::new();
    for sdl in [
        r#"schema @link(url: "https://specs.apollo.dev/link/v1.0") { query: Query } type Query { value: Int }"#,
        "directive @tag(value: Int) on OBJECT directive @tag(value: String) on OBJECT type Query { value: Int }",
    ] {
        let plain = GraphQL::build(Lighthouse::new().schema_sdl(sdl));
        let global = GraphQL::build(
            Lighthouse::new()
                .schema_sdl(sdl)
                .field_middleware(|info, next| next.run(info)),
        );
        eprintln!("plain={plain:?}, global={global:?}");
        outcomes.push((plain.is_ok(), global.is_ok()));
        assert!(
            GraphQL::build(
                Lighthouse::new()
                    .schema_sdl(sdl)
                    .directive(DirectiveExtension::metadata("directive @marker on OBJECT",))
            )
            .is_err(),
            "a directive registration must retain strict admission: {sdl}"
        );
    }
    assert_eq!(
        outcomes,
        [(true, true), (true, true)],
        "main-compatible SDL must build unless a DirectiveExtension enables stricter parsing"
    );
}
