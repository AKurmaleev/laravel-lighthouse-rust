//! The [`Lighthouse`] builder: where the schema comes from, the settings, and the Rust code that directives call.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde_json::Value as Json;

use crate::datasource::{AuthUser, Context, Row};
use crate::error::Result;
use crate::query::{Condition, QuerySpec};
use crate::schema::extensions::{DirectiveExtension, Middleware, Next};
use crate::schema::operators::WhereOperatorFn;

/// Engine settings. The `laravel` feature fills them from the `lighthouse` config section.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Reject introspection queries.
    pub disable_introspection: bool,
    /// The maximum query complexity, `None` for no limit.
    pub max_query_complexity: Option<usize>,
    /// The maximum query depth, `None` for no limit.
    pub max_query_depth: Option<usize>,
    /// The page size when a client does not send `first` and the directive sets no `defaultCount`.
    pub pagination_default_count: Option<u64>,
    /// The largest page a client may request, unless the directive sets `maxCount`.
    pub pagination_max_count: Option<u64>,
    /// Show internal error messages to clients in `extensions.debugMessage`.
    pub debug: bool,
    /// Trim every string argument, like Lighthouse's default `TrimDirective` field middleware.
    pub trim_strings: bool,
    /// Turn empty string arguments into `null`, like Lighthouse's default `ConvertEmptyStringsToNull` middleware.
    pub convert_empty_strings_to_null: bool,
    /// Batch relation queries per request (the N+1 dataloader).
    pub batchload_relations: bool,
    /// The application environment, for `@show` and `@hide`.
    pub environment: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            disable_introspection: false,
            max_query_complexity: None,
            max_query_depth: None,
            pagination_default_count: None,
            pagination_max_count: None,
            debug: false,
            trim_strings: true,
            convert_empty_strings_to_null: true,
            batchload_relations: true,
            environment: "production".to_owned(),
        }
    }
}

/// What a `@field` resolver, a resolver directive or a field middleware receives.
///
/// The field identity is read-only, so middleware cannot redirect resolution to another field:
///
/// ```compile_fail,E0616
/// fn forge(mut info: laravel_lighthouse::ResolveInfo) {
///     info.field_name = "other".into();
/// }
/// ```
///
/// ```compile_fail,E0616
/// fn forge(mut info: laravel_lighthouse::ResolveInfo) {
///     info.parent_type = "Other".into();
/// }
/// ```
#[derive(Debug, Clone)]
pub struct ResolveInfo {
    /// The parent record, `None` on root fields.
    pub root: Option<Row>,
    /// The processed arguments: sanitized, validated, transformed, spread and renamed.
    pub args: Row,
    /// The request context.
    pub context: Context,
    parent_type: String,
    field_name: String,
    #[cfg(feature = "laravel")]
    pub(crate) enhancement: Option<Arc<crate::execution::enhancement::Snapshot>>,
}

impl ResolveInfo {
    pub(crate) fn new(
        root: Option<Row>,
        args: Row,
        context: Context,
        parent_type: impl Into<String>,
        field_name: impl Into<String>,
    ) -> Self {
        Self {
            root,
            args,
            context,
            parent_type: parent_type.into(),
            field_name: field_name.into(),
            #[cfg(feature = "laravel")]
            enhancement: None,
        }
    }

    /// The parent type name.
    #[must_use]
    pub fn parent_type(&self) -> &str {
        &self.parent_type
    }

    /// The field name.
    #[must_use]
    pub fn field_name(&self) -> &str {
        &self.field_name
    }
}

/// What a gate or policy receives from `@can`.
#[derive(Debug, Clone)]
pub struct GateCheck {
    /// The ability.
    pub ability: String,
    /// The model type the check is about.
    pub model: Option<String>,
    /// The model instance, for `find`, `root`, `query` and `resolved` checks.
    pub subject: Option<Row>,
    /// The static `args` and, with `injectArgs`, the client's arguments first.
    pub args: Vec<Json>,
    /// The signed-in user.
    pub user: Option<AuthUser>,
}

impl GateCheck {
    /// The signed-in user as a `U`.
    #[must_use]
    pub fn user<U: std::any::Any + Send + Sync>(&self) -> Option<Arc<U>> {
        self.user.as_ref().and_then(AuthUser::downcast::<U>)
    }
}

pub(crate) type ResolverFn = Arc<dyn Fn(ResolveInfo) -> BoxFuture<'static, Result<Json>> + Send + Sync>;
pub(crate) type MethodFn = Arc<dyn Fn(&Row, &Row) -> Result<Json> + Send + Sync>;
pub(crate) type ScopeFn = Arc<dyn Fn(&mut QuerySpec, &Json) + Send + Sync>;
pub(crate) type BuilderFn = Arc<dyn Fn(&mut QuerySpec, &Row) + Send + Sync>;
pub(crate) type GateFn = Arc<dyn Fn(GateCheck) -> BoxFuture<'static, Result<bool>> + Send + Sync>;
pub(crate) type SearchFn = Arc<dyn Fn(String) -> BoxFuture<'static, Result<Vec<Json>>> + Send + Sync>;
pub(crate) type ScalarFn = Arc<dyn Fn(&Json) -> bool + Send + Sync>;
type ParseScalar = Arc<dyn Fn(&async_graphql::Value) -> Result<Json> + Send + Sync>;
type SerializeScalar = Arc<dyn Fn(&Json) -> Result<async_graphql::Value> + Send + Sync>;

/// Shared directional callbacks for a named custom scalar.
///
/// Input callbacks receive GraphQL wire values; output callbacks receive domain JSON.
/// Callbacks may run concurrently, must not block, and propagate panics. Registration
/// itself invokes neither callback. Wire null values bypass conversion at execution
/// time. A successful parser result is opaque domain JSON: `Json::Null` is allowed
/// even when the non-null wire input was required.
#[derive(Clone)]
pub struct ScalarCodec {
    pub(crate) parse: ParseScalar,
    pub(crate) serialize: SerializeScalar,
}

impl ScalarCodec {
    /// Construct wire-to-domain and domain-to-wire callbacks.
    ///
    /// Return client-safe input errors with [`crate::Error::client`] and mask
    /// private output diagnostics with [`crate::Error::internal`]. Completed
    /// callback effects are not rolled back when another conversion fails.
    ///
    /// # Examples
    ///
    /// ```
    /// use async_graphql::Value;
    /// use laravel_lighthouse::{Error, GraphQL, Lighthouse, ScalarCodec};
    /// use serde_json::json;
    ///
    /// let codec = ScalarCodec::new(
    ///     |wire| match wire {
    ///         Value::String(text) => text.strip_prefix("in:")
    ///             .and_then(|text| text.parse::<i64>().ok())
    ///             .map(serde_json::Value::from)
    ///             .ok_or_else(|| Error::client("Expected in:integer")),
    ///         _ => Err(Error::client("Expected in:integer")),
    ///     },
    ///     |domain| domain.as_i64()
    ///         .map(|value| Value::String(format!("out:{value}")))
    ///         .ok_or_else(|| Error::internal("Invalid scalar domain")),
    /// );
    /// let graphql = GraphQL::build(Lighthouse::new()
    ///     .schema_sdl(r#"scalar Encoded type Query { value(input: Encoded!): Encoded! @field(resolver: "Value") }"#)
    ///     .scalar_codec("IntegerCodec", codec)
    ///     .scalar_alias("Encoded", "IntegerCodec")
    ///     .resolver("Value", |info| async move { Ok(json!(info.args["input"])) }))?;
    /// # let _ = graphql;
    /// # Ok::<(), laravel_lighthouse::SchemaError>(())
    /// ```
    ///
    /// Callbacks belong to a shared schema, not a thread-local request:
    ///
    /// ```compile_fail
    /// use laravel_lighthouse::ScalarCodec;
    /// let local = std::rc::Rc::new(7);
    /// let _codec = ScalarCodec::new(
    ///     move |_| Ok(serde_json::json!(*local)),
    ///     |_| Ok(async_graphql::Value::Null),
    /// );
    /// ```
    pub fn new<P, S>(parse: P, serialize: S) -> Self
    where
        P: Fn(&async_graphql::Value) -> Result<Json> + Send + Sync + 'static,
        S: Fn(&Json) -> Result<async_graphql::Value> + Send + Sync + 'static,
    {
        Self {
            parse: Arc::new(parse),
            serialize: Arc::new(serialize),
        }
    }
}
pub(crate) type GlobalScopeFn = Arc<dyn Fn(&mut QuerySpec) + Send + Sync>;
pub(crate) type TypeResolverFn = Arc<dyn Fn(&Row) -> Option<String> + Send + Sync>;
pub(crate) type EventFn = Arc<dyn Fn(Json, Context) -> BoxFuture<'static, Result<()>> + Send + Sync>;
pub(crate) type BuilderMethodFn = Arc<dyn Fn(&mut QuerySpec, &Json) + Send + Sync>;
pub(crate) type ValidatorFn = Arc<dyn Fn(&Row) -> Vec<(String, Vec<String>)> + Send + Sync>;
pub(crate) type ComplexityFn = Arc<dyn Fn(usize, &Row) -> usize + Send + Sync>;

/// Where a model type's rows live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    /// The table.
    pub table: String,
    /// The primary key column.
    pub key: String,
}

#[cfg(feature = "laravel")]
#[derive(Debug, Clone)]
pub(crate) struct ModelBinding {
    pub(crate) type_id: std::any::TypeId,
    pub(crate) name: String,
    pub(crate) table: String,
    pub(crate) key: String,
    pub(crate) columns: Vec<String>,
    pub(crate) deleted_at: Option<String>,
    pub(crate) canonical: bool,
}

/// Where the schema SDL comes from.
#[derive(Debug, Clone)]
pub enum SchemaSource {
    /// A file, with `#import` support.
    Path(PathBuf),
    /// SDL text.
    Sdl(String),
}

/// The engine configuration: schema source, settings, and the Rust functions that directives reference.
///
/// ```
/// use laravel_lighthouse::Lighthouse;
/// use serde_json::json;
///
/// let lighthouse = Lighthouse::new()
///     .schema_sdl("type Query { hello(name: String!): String! @field(resolver: \"Hello\") }")
///     .resolver("Hello", |info| async move {
///         Ok(json!(format!("Hello, {}!", info.args["name"].as_str().unwrap_or("world"))))
///     });
/// # let _ = lighthouse;
/// ```
#[derive(Clone, Default)]
pub struct Lighthouse {
    pub(crate) source: Option<SchemaSource>,
    pub(crate) settings: Settings,
    pub(crate) resolvers: HashMap<String, ResolverFn>,
    pub(crate) directives: Vec<DirectiveExtension>,
    pub(crate) field_middleware: Vec<Middleware>,
    pub(crate) directive_map: HashMap<String, DirectiveExtension>,
    pub(crate) methods: HashMap<(String, String), MethodFn>,
    pub(crate) scopes: HashMap<(String, String), ScopeFn>,
    pub(crate) builders: HashMap<String, BuilderFn>,
    pub(crate) gates: HashMap<String, GateFn>,
    pub(crate) searches: HashMap<String, SearchFn>,
    pub(crate) models: HashMap<String, ModelInfo>,
    #[cfg(feature = "laravel")]
    pub(crate) model_bindings: Vec<ModelBinding>,
    pub(crate) scalars: HashMap<String, ScalarFn>,
    pub(crate) scalar_codecs: HashMap<String, ScalarCodec>,
    pub(crate) scalar_aliases: HashMap<String, String>,
    pub(crate) morphs: HashMap<String, String>,
    pub(crate) global_scopes: HashMap<String, Vec<(String, GlobalScopeFn)>>,
    pub(crate) type_resolvers: HashMap<String, TypeResolverFn>,
    pub(crate) events: HashMap<String, EventFn>,
    pub(crate) builder_methods: HashMap<String, BuilderMethodFn>,
    pub(crate) where_operators: Vec<(String, WhereOperatorFn)>,
    pub(crate) validators: HashMap<String, ValidatorFn>,
    pub(crate) complexities: HashMap<String, ComplexityFn>,
    pub(crate) before_transform_hooks: Vec<crate::lifecycle::AstHook>,
    pub(crate) ast_hooks: Vec<crate::lifecycle::AstHook>,
    pub(crate) lifecycle: Vec<crate::lifecycle::LifecycleFactory>,
}

impl fmt::Debug for Lighthouse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lighthouse")
            .field("source", &self.source)
            .field("settings", &self.settings)
            .field("resolvers", &self.resolvers.keys().collect::<Vec<_>>())
            .field("models", &self.models)
            .finish_non_exhaustive()
    }
}

impl Lighthouse {
    /// An empty configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load the schema from a file. `#import` lines are resolved relative to it.
    #[must_use]
    pub fn schema_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.source = Some(SchemaSource::Path(path.into()));
        self
    }

    /// Use SDL text as the schema, such as `include_str!("../graphql/schema.graphql")`.
    #[must_use]
    pub fn schema_sdl(mut self, sdl: impl Into<String>) -> Self {
        self.source = Some(SchemaSource::Sdl(sdl.into()));
        self
    }

    /// Manipulate the schema after parsing and merging extensions, before directive registration and built-in transforms.
    ///
    /// Hooks run once in registration order. A returned error rejects the build; completed external
    /// effects are not rolled back. Synchronous hooks must not block or perform I/O.
    #[must_use]
    pub fn before_transform<F>(mut self, hook: F) -> Self
    where
        F: Fn(crate::lifecycle::ManipulateAST<'_>) -> std::result::Result<(), crate::SchemaError>
            + Send
            + Sync
            + 'static,
    {
        self.before_transform_hooks.push(Arc::new(hook));
        self
    }

    /// Manipulate the schema after built-in transforms, before final checks and field planning.
    ///
    /// Hooks run once in registration order. A returned error rejects the build; completed external
    /// effects are not rolled back. Synchronous hooks must not block or perform I/O.
    #[must_use]
    pub fn manipulate_ast<F>(mut self, hook: F) -> Self
    where
        F: Fn(crate::lifecycle::ManipulateAST<'_>) -> std::result::Result<(), crate::SchemaError>
            + Send
            + Sync
            + 'static,
    {
        self.ast_hooks.push(Arc::new(hook));
        self
    }

    /// Register a factory invoked once per parsed operation, including each valid batch member.
    ///
    /// The shared factory must not retain request-specific state. Put that state in its fresh callbacks.
    #[must_use]
    pub fn lifecycle<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> crate::lifecycle::ExecutionHooks + Send + Sync + 'static,
    {
        self.lifecycle.push(Arc::new(factory));
        self
    }

    /// Replace the settings.
    #[must_use]
    pub fn settings(mut self, settings: Settings) -> Self {
        self.settings = settings;
        self
    }

    /// The current settings, to change single fields.
    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    /// Wrap every field, in registration order, after native input processing and pre-authorization.
    /// Callback errors propagate; later failures do not roll back completed side effects.
    #[must_use]
    pub fn field_middleware<F>(mut self, middleware: F) -> Self
    where
        F: for<'a> Fn(ResolveInfo, Next<'a>) -> BoxFuture<'a, Result<Json>> + Send + Sync + 'static,
    {
        self.field_middleware.push(Arc::new(middleware));
        self
    }

    /// Register an executable directive with its SDL contract.
    #[must_use]
    pub fn directive(mut self, directive: DirectiveExtension) -> Self {
        self.directives.push(directive);
        self
    }

    /// Register a `@field(resolver: "name")` resolver. The name is matched as written, so both `"Hello"` and
    /// Lighthouse-style `"App\\GraphQL\\Queries\\Hello@__invoke"` work.
    #[must_use]
    pub fn resolver<F, Fut>(mut self, name: impl Into<String>, resolver: F) -> Self
    where
        F: Fn(ResolveInfo) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Json>> + Send + 'static,
    {
        self.resolvers
            .insert(name.into(), Arc::new(move |info| Box::pin(resolver(info))));
        self
    }

    /// Register a `@method(name: "...")` for a type: a computed attribute of the parent record.
    #[must_use]
    pub fn method<F>(mut self, type_name: impl Into<String>, name: impl Into<String>, method: F) -> Self
    where
        F: Fn(&Row, &Row) -> Result<Json> + Send + Sync + 'static,
    {
        self.methods.insert((type_name.into(), name.into()), Arc::new(method));
        self
    }

    /// Register a query scope for a model type, used by `@scope` arguments and `scopes: [...]` directive arguments.
    #[must_use]
    pub fn scope<F>(mut self, type_name: impl Into<String>, name: impl Into<String>, scope: F) -> Self
    where
        F: Fn(&mut QuerySpec, &Json) + Send + Sync + 'static,
    {
        self.scopes.insert((type_name.into(), name.into()), Arc::new(scope));
        self
    }

    /// Register a query builder for `@all(builder: "name")` and `@paginate(builder: "name")`.
    #[must_use]
    pub fn builder<F>(mut self, name: impl Into<String>, builder: F) -> Self
    where
        F: Fn(&mut QuerySpec, &Row) + Send + Sync + 'static,
    {
        self.builders.insert(name.into(), Arc::new(builder));
        self
    }

    /// Register a gate for `@can(ability: "name")`, checked for every model type.
    #[must_use]
    pub fn gate<F, Fut>(mut self, ability: impl Into<String>, gate: F) -> Self
    where
        F: Fn(GateCheck) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool>> + Send + 'static,
    {
        self.gates
            .insert(ability.into(), Arc::new(move |check| Box::pin(gate(check))));
        self
    }

    /// Register a policy ability for one model type; it takes precedence over a [`gate`](Self::gate) of the same
    /// name.
    #[must_use]
    pub fn policy<F, Fut>(mut self, type_name: &str, ability: &str, policy: F) -> Self
    where
        F: Fn(GateCheck) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool>> + Send + 'static,
    {
        self.gates.insert(
            format!("{type_name}.{ability}"),
            Arc::new(move |check| Box::pin(policy(check))),
        );
        self
    }

    /// Register the search for `@search` on a model type: it returns the keys of the matching rows.
    #[must_use]
    pub fn search<F, Fut>(mut self, type_name: impl Into<String>, search: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Vec<Json>>> + Send + 'static,
    {
        self.searches
            .insert(type_name.into(), Arc::new(move |terms| Box::pin(search(terms))));
        self
    }

    /// Map a model type (or a `@model(class: "...")` name) to its table and key. Unmapped types use Laravel's
    /// conventions: `BlogPost` lives in `blog_posts` with the key `id`.
    #[must_use]
    pub fn model_table(
        mut self,
        type_name: impl Into<String>,
        table: impl Into<String>,
        key: impl Into<String>,
    ) -> Self {
        let type_name = type_name.into();
        #[cfg(feature = "laravel")]
        for binding in &mut self.model_bindings {
            if binding.name == type_name {
                binding.canonical = false;
            }
        }
        self.models.insert(
            type_name,
            ModelInfo {
                table: table.into(),
                key: key.into(),
            },
        );
        self
    }

    /// Register a custom scalar for `@scalar(class: "name")`: the function accepts or rejects input values.
    #[must_use]
    pub fn scalar<F>(mut self, name: impl Into<String>, validate: F) -> Self
    where
        F: Fn(&Json) -> bool + Send + Sync + 'static,
    {
        self.scalars.insert(name.into(), Arc::new(validate));
        self
    }

    /// Register a directional codec by scalar or `@scalar(class:)` binding name.
    /// Later registrations replace the same exact name.
    #[must_use]
    pub fn scalar_codec(mut self, name: impl Into<String>, codec: ScalarCodec) -> Self {
        self.scalar_codecs.insert(name.into(), codec);
        self
    }

    /// Bind an SDL scalar to a registered codec name, not another alias.
    #[must_use]
    pub fn scalar_alias(mut self, scalar: impl Into<String>, codec: impl Into<String>) -> Self {
        self.scalar_aliases.insert(scalar.into(), codec.into());
        self
    }

    pub(crate) fn scalar_predicate(&self, ty: &crate::schema::TypeDef) -> Option<&ScalarFn> {
        use crate::schema::HasDirectives;
        match ty.directive("scalar").and_then(|directive| directive.string("class")) {
            Some(class) => self
                .scalars
                .get(class)
                .or_else(|| self.scalars.get(class.rsplit(['\\', '/', ':']).next().unwrap_or(class))),
            None => self.scalars.get(&ty.name),
        }
    }

    pub(crate) fn codec_for(&self, document: &crate::schema::Document, name: &str) -> Option<&ScalarCodec> {
        use crate::schema::HasDirectives;
        if matches!(name, "Int" | "Float" | "String" | "Boolean" | "ID")
            || !matches!(document.get(name).map(|ty| &ty.kind), Some(crate::schema::Kind::Scalar))
        {
            return None;
        }
        if let Some(binding) = self.scalar_aliases.get(name) {
            return self.scalar_codecs.get(binding);
        }
        let binding = document
            .get(name)
            .and_then(|ty| ty.directive("scalar"))
            .and_then(|directive| directive.string("class"))
            .unwrap_or(name);
        self.scalar_codecs.get(binding).or_else(|| {
            self.scalar_codecs
                .get(binding.rsplit(['\\', '/', ':']).next().unwrap_or(binding))
        })
    }

    pub(crate) fn validate_scalar_aliases(
        &self,
        document: &crate::schema::Document,
    ) -> std::result::Result<(), crate::SchemaError> {
        for (name, target) in &self.scalar_aliases {
            if matches!(name.as_str(), "Int" | "Float" | "String" | "Boolean" | "ID")
                || !matches!(document.get(name).map(|ty| &ty.kind), Some(crate::schema::Kind::Scalar))
            {
                return Err(crate::SchemaError::definition(format!(
                    "Scalar alias [{name}] must name a declared custom scalar."
                )));
            }
            if !self.scalar_codecs.contains_key(target) {
                return Err(crate::SchemaError::definition(format!(
                    "No scalar codec [{target}] is registered for alias [{name}]."
                )));
            }
        }
        Ok(())
    }

    /// Set the value a model type's rows hold in polymorphic `*_type` columns. The default is the model name in
    /// snake case (`BlogPost` to `blog_post`), as Laravel Rust stores it.
    #[must_use]
    pub fn morph_map(mut self, type_name: impl Into<String>, value: impl Into<String>) -> Self {
        self.morphs.insert(type_name.into(), value.into());
        self
    }

    /// Register a global scope for a model type: it applies to every query on the model, unless an argument with
    /// `@withoutGlobalScopes(names: ["name"])` is `true`.
    #[must_use]
    pub fn global_scope<F>(mut self, type_name: impl Into<String>, name: impl Into<String>, scope: F) -> Self
    where
        F: Fn(&mut QuerySpec) + Send + Sync + 'static,
    {
        self.global_scopes
            .entry(type_name.into())
            .or_default()
            .push((name.into(), Arc::new(scope)));
        self
    }

    /// Register the type resolver for `@interface(resolveType: "name")` or `@union(resolveType: "name")`: it names
    /// the object type of a record.
    #[must_use]
    pub fn type_resolver<F>(mut self, name: impl Into<String>, resolve: F) -> Self
    where
        F: Fn(&Row) -> Option<String> + Send + Sync + 'static,
    {
        self.type_resolvers.insert(name.into(), Arc::new(resolve));
        self
    }

    /// Register the listener for `@event(dispatch: "name")`: it receives the field's result, such as the created
    /// model, after the field resolved. Dispatch a framework event from it.
    #[must_use]
    pub fn event<F, Fut>(mut self, name: impl Into<String>, listener: F) -> Self
    where
        F: Fn(Json, Context) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.events.insert(
            name.into(),
            Arc::new(move |value, context| Box::pin(listener(value, context))),
        );
        self
    }

    /// Register a callback shared by `@builder(method:)` and `@whereConditions(handler:)`, using exact,
    /// case-sensitive keys without PHP class lookup. `@builder` passes the argument value (or the directive's
    /// `value` on a field). A where-conditions handler replaces the built-in tree at the conditions step,
    /// receiving the current query and prepared non-null input once per handled argument per query
    /// construction, not per request. Omitted input without a default and null input skip the handler.
    ///
    /// The synchronous callback owns payload validation and condition semantics; its unit return cannot report
    /// GraphQL errors. `@whereHasConditions(handler:)` is rejected at schema build.
    #[must_use]
    pub fn builder_method<F>(mut self, name: impl Into<String>, method: F) -> Self
    where
        F: Fn(&mut QuerySpec, &Json) + Send + Sync + 'static,
    {
        self.builder_methods.insert(name.into(), Arc::new(method));
        self
    }

    /// Register a custom operator for `@whereConditions` and `@whereHasConditions`. The name is added to
    /// `SQLOperator` and is case-sensitive.
    ///
    /// The callback gets the column and the value and returns the condition to apply. The value is `None` when the
    /// client left it out and `Some(Json::Null)` for an explicit null. An error from the callback fails the field.
    ///
    /// The operator also works inside `AND`, `OR` and `HAS` conditions, but not as the operator of a `HAS` count.
    /// A `handler` on `@whereConditions` still replaces the whole tree. Schema construction fails when the name is
    /// not a valid enum name, is registered twice or matches a built-in operator, and when an AST hook removes or
    /// remaps the entry in `SQLOperator`.
    #[must_use]
    pub fn where_operator<F>(mut self, name: impl Into<String>, operator: F) -> Self
    where
        F: Fn(&str, Option<&Json>) -> Result<Condition> + Send + Sync + 'static,
    {
        self.where_operators.push((name.into(), Arc::new(operator)));
        self
    }

    /// Register a validator for `@validator(class: "name")`: given the input, it returns Laravel rule strings per
    /// field, such as `("email", vec!["required", "email"])`.
    /// Callback rules with unsupported names or missing required parameters fail field execution with an
    /// internal error.
    #[must_use]
    pub fn validator<F>(mut self, name: impl Into<String>, rules: F) -> Self
    where
        F: Fn(&Row) -> Vec<(String, Vec<String>)> + Send + Sync + 'static,
    {
        self.validators.insert(name.into(), Arc::new(rules));
        self
    }

    /// Register a complexity function for `@complexity(resolver: "name")`: it receives the complexity of the
    /// selected children and the arguments, and returns the field's complexity.
    #[must_use]
    pub fn complexity<F>(mut self, name: impl Into<String>, complexity: F) -> Self
    where
        F: Fn(usize, &Row) -> usize + Send + Sync + 'static,
    {
        self.complexities.insert(name.into(), Arc::new(complexity));
        self
    }

    pub(crate) fn gate_for(&self, model: Option<&str>, ability: &str) -> Option<&GateFn> {
        model
            .and_then(|model| self.gates.get(&format!("{model}.{ability}")))
            .or_else(|| self.gates.get(ability))
    }
}
