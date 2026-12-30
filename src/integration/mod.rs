//! The Laravel Rust integration, behind the `laravel` feature.
//!
//! Everything that touches the framework's API lives in this module so beta changes stay local. The core
//! ([`crate::GraphQL`], [`crate::Lighthouse`], [`crate::DataSource`]) never depends on it.

mod command;
mod config;
mod enhancement;
mod http;
mod provider;
mod server;
mod source;
mod testing;

pub use config::LighthouseConfig;
pub use http::{HttpBatch, HttpOperation, HttpOperations, ParsedHttpRequest};
pub use provider::LighthouseServiceProvider;
pub use server::{LighthouseServer, graphql};
pub use testing::{AssertsGraphQL, MakesGraphQLRequests};

/// Resolvers can use `?` to propagate Laravel errors as [internal errors](crate::Error::internal).
impl From<::laravel::Error> for crate::Error {
    fn from(error: ::laravel::Error) -> Self {
        Self::internal(error)
    }
}
