//! The GraphQL engine boundary.
//!
//! This is the only module that names `async_graphql`. Everything else in the crate imports the engine's types
//! from here, so the list below is the full surface a second engine would have to provide.
//!
//! What each group is used for:
//! - request and response: [`Request`], [`Response`], [`Variables`], [`ServerError`], [`Error`] and the path types;
//! - values: [`Value`] for constants (schema defaults, directive arguments, results) and [`QueryValue`] for
//!   literals in a query, which may still hold variables;
//! - [`parser`]: SDL and query parsing, and the syntax tree types read from it;
//! - [`dynamic`]: building the executable schema at runtime;
//! - [`dataloader`]: batching relation loads within one request;
//! - [`extensions`]: the hook used for null propagation.

pub(crate) use async_graphql::async_trait::async_trait;
pub(crate) use async_graphql::{
    Context, Error, ErrorExtensions, Name, PathSegment, Positioned, QueryPathNode, QueryPathSegment, SDLExportOptions,
    ServerError, ServerResult, Value,
};
/// Still part of the public API (`laravel_lighthouse::{Request, Response, Variables}`).
pub use async_graphql::{Request, Response, Variables};
/// A value as written in a query, before variables are substituted.
pub(crate) use async_graphql_value::Value as QueryValue;

pub(crate) mod parser {
    pub(crate) use async_graphql::parser::{parse_query, parse_schema};

    pub(crate) mod types {
        pub(crate) use async_graphql::parser::types::{
            BaseType, ConstDirective, DirectiveLocation, DocumentOperations, ExecutableDocument, Field,
            FieldDefinition, FragmentDefinition, InputValueDefinition, OperationDefinition, OperationType, Selection,
            SelectionSet, ServiceDocument, Type, TypeKind, TypeSystemDefinition,
        };
    }
}

pub(crate) mod dynamic {
    pub(crate) use async_graphql::dynamic::{
        Enum, EnumItem, Field, FieldFuture, FieldValue, InputObject, InputValue, Interface, InterfaceField, Object,
        ObjectAccessor, Scalar, Schema, TypeRef, Union,
    };
}

pub(crate) mod dataloader {
    pub(crate) use async_graphql::dataloader::{DataLoader, Loader};
}

pub(crate) mod extensions {
    pub(crate) use async_graphql::extensions::{
        Extension, ExtensionContext, ExtensionFactory, NextExecute, NextResolve, ResolveInfo,
    };
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    fn sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    #[test]
    fn only_this_module_names_the_engine() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &mut files);
        let needle = ["async", "graphql"].join("_");
        let offenders: Vec<_> = files
            .iter()
            .filter(|path| !path.ends_with("engine.rs"))
            .filter(|path| std::fs::read_to_string(path).unwrap().contains(&needle))
            .collect();
        assert!(
            offenders.is_empty(),
            "import the engine through `crate::engine`: {offenders:?}"
        );
    }
}
