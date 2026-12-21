use laravel_lighthouse::schema::{Document, Ty};
use laravel_lighthouse::{GraphQL, Lighthouse, SchemaError};

#[test]
fn generates_inputs_before_pagination_and_runs_in_registration_order() {
    let source = "
        type Query { version: String }
        extend type Query { users(filter: _ @filter): [User!]! @paginate }
        type User { id: ID! }
    ";
    let graph = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(source)
            .before_transform(|event| {
                let field = event.document.types["Query"].field("users").unwrap();
                assert_eq!(field.ty.base(), "User");
                let input = Document::parse("input UserFilter { name: String }")?;
                event.document.types.extend(input.types);
                Ok(())
            })
            .before_transform(|event| {
                assert!(event.document.types.contains_key("UserFilter"));
                let field = event.document.types["Query"]
                    .fields_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|f| f.name == "users")
                    .unwrap();
                let arg = &mut field.args[0];
                assert_eq!(arg.directives.remove(0).name, "filter");
                arg.ty = Ty::named("UserFilter");
                Ok(())
            })
            .manipulate_ast(|event| {
                assert_eq!(
                    event.document.types["Query"].field("users").unwrap().ty.base(),
                    "UserPaginator"
                );
                Ok(())
            }),
    )
    .unwrap();
    assert!(graph.sdl().contains("filter: UserFilter"));
}

#[test]
fn propagates_errors_and_validates_rewritten_documents() {
    let config = Lighthouse::new().schema_sdl("type Query { hello: String }");
    let result = GraphQL::build(
        config
            .clone()
            .before_transform(|_| Err(SchemaError::Definition("stop".into())))
            .before_transform(|_| panic!("must not run")),
    );
    assert!(matches!(result, Err(SchemaError::Definition(message)) if message == "stop"));
    assert!(
        GraphQL::build(config.before_transform(|event| {
            *event.document = Document::parse("type Query { hello: String @unknown }")?;
            Ok(())
        }))
        .is_err()
    );
}

#[test]
fn reserved_markers_cannot_be_hidden_or_forged() {
    let forged = "type Query { foo: Int @lighthouseNodeField }";
    let result = GraphQL::build(
        Lighthouse::new()
            .schema_sdl(forged)
            .before_transform(|_| panic!("source must be checked first")),
    );
    assert!(matches!(result, Err(SchemaError::Definition(message)) if message.contains("@lighthouseNodeField")));
    let result = GraphQL::build(
        Lighthouse::new()
            .schema_sdl("type Query { foo: Int }")
            .before_transform(move |event| {
                *event.document = Document::parse(forged)?;
                Ok(())
            }),
    );
    assert!(matches!(result, Err(SchemaError::Definition(message)) if message.contains("@lighthouseNodeField")));
}
