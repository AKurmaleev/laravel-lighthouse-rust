//! Loading, checking and transforming the SDL schema.

pub mod directives;
pub mod document;
pub mod manipulate;
pub mod source;

pub use document::{Directive, Document, FieldDef, HasDirectives, InputValueDef, Kind, Ty, TypeDef};
pub use manipulate::{Pagination, PaginationKind};
pub use source::load_schema_file;
