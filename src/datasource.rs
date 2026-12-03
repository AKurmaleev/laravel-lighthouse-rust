//! The seam between the GraphQL engine and the application: queries, writes, validation, hashing and rate limits.

use std::any::Any;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Map, Value as Json};

use crate::error::{Error, Result};
use crate::query::{Aggregate, QuerySpec};
use crate::rules::FieldRules;

/// A database row, or any record a resolver returns: column or attribute names mapped to values.
pub type Row = Map<String, Json>;

/// A write that [`DataSource::mutate`] performs. All writes of one mutation field run in one transaction.
#[derive(Debug, Clone, PartialEq)]
pub enum Mutation {
    /// Insert a row and return it as stored.
    Create {
        /// The table.
        table: String,
        /// The key column.
        key: String,
        /// The column values.
        values: Row,
    },
    /// Update the row whose key is `id` and return it as stored, or `None` when it does not exist.
    Update {
        /// The table.
        table: String,
        /// The key column.
        key: String,
        /// The key value.
        id: Json,
        /// The column values to change.
        values: Row,
    },
    /// Update the row that the identifying columns match, or insert a new one, and return it.
    Upsert {
        /// The table.
        table: String,
        /// The key column.
        key: String,
        /// The columns that find an existing row; the key column when empty.
        identifying: Vec<String>,
        /// The column values.
        values: Row,
    },
    /// Delete the rows that match and return them as they were.
    Delete {
        /// The rows to delete.
        query: QuerySpec,
    },
}

/// The result of one [`Mutation`].
#[derive(Debug, Clone, PartialEq)]
pub enum MutationOutput {
    /// The written row, or `None` when an update found nothing.
    One(Option<Row>),
    /// The deleted rows.
    Many(Vec<Row>),
}

/// Runs queries and writes for the GraphQL engine. The `laravel` feature implements it on the framework's query
/// builder; implement it yourself to serve a schema from another store.
pub trait DataSource: Send + Sync + 'static {
    /// Every row the query matches.
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>>;

    /// An aggregate over the rows the query matches, per value of `group_by` when given.
    ///
    /// Without `group_by` the result has one entry whose key is `null`.
    fn aggregate(
        &self,
        query: QuerySpec,
        function: Aggregate,
        column: String,
        group_by: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>>;

    /// Perform writes atomically, in order.
    fn mutate(&self, mutations: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>>;

    /// Validate input against `@rules`. The default accepts everything.
    fn validate(&self, rules: Vec<FieldRules>, input: Row) -> BoxFuture<'_, Result<()>> {
        let _ = (rules, input);
        Box::pin(async { Ok(()) })
    }

    /// Hash a value for `@hash`. The default fails, because there is no safe framework-independent default.
    fn hash(&self, value: String) -> BoxFuture<'_, Result<String>> {
        let _ = value;
        Box::pin(async { Err(Error::internal("@hash needs a data source that can hash values")) })
    }

    /// Record an attempt for `@throttle` and report whether it is within the limit. The default allows everything.
    fn throttle(&self, key: String, max_attempts: u32, decay: Duration) -> BoxFuture<'_, Result<bool>> {
        let _ = (key, max_attempts, decay);
        Box::pin(async { Ok(true) })
    }
}

/// The signed-in user: its serialized attributes for `@auth` and `@inject`, and the typed value for gates.
#[derive(Clone)]
pub struct AuthUser {
    attributes: Row,
    value: Arc<dyn Any + Send + Sync>,
}

impl AuthUser {
    /// Wrap a user.
    pub fn new<U: Any + Send + Sync>(attributes: Row, user: U) -> Self {
        Self {
            attributes,
            value: Arc::new(user),
        }
    }

    /// Wrap a serializable user, using its serialized form as the attributes.
    ///
    /// # Errors
    ///
    /// When the user does not serialize to a JSON object.
    pub fn from_serialize<U: serde::Serialize + Any + Send + Sync>(user: U) -> Result<Self> {
        match serde_json::to_value(&user).map_err(Error::internal)? {
            Json::Object(attributes) => Ok(Self::new(attributes, user)),
            _ => Err(Error::internal("the authenticated user must serialize to an object")),
        }
    }

    /// The serialized attributes.
    #[must_use]
    pub fn attributes(&self) -> &Row {
        &self.attributes
    }

    /// The typed user, when it is a `U`.
    #[must_use]
    pub fn downcast<U: Any + Send + Sync>(&self) -> Option<Arc<U>> {
        Arc::clone(&self.value).downcast::<U>().ok()
    }
}

impl fmt::Debug for AuthUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthUser").finish_non_exhaustive()
    }
}

/// Runs a background task, such as a batch of relation loads, in the application's context.
pub type Spawner = Arc<dyn Fn(BoxFuture<'static, ()>) + Send + Sync>;

/// Per-request state that resolvers see.
#[derive(Clone)]
pub struct Context {
    pub(crate) source: Arc<dyn DataSource>,
    pub(crate) user: Option<AuthUser>,
    pub(crate) ip: Option<String>,
    pub(crate) spawner: Option<Spawner>,
}

impl Context {
    /// A context for a request.
    pub fn new(source: Arc<dyn DataSource>) -> Self {
        Self {
            source,
            user: None,
            ip: None,
            spawner: None,
        }
    }

    /// Set how batch loads run in the background; the default is `tokio::spawn`. Frameworks that keep state in
    /// task-local context pass their own spawner.
    #[must_use]
    pub fn with_spawner(mut self, spawner: Spawner) -> Self {
        self.spawner = Some(spawner);
        self
    }

    /// Set the signed-in user.
    #[must_use]
    pub fn with_user(mut self, user: Option<AuthUser>) -> Self {
        self.user = user;
        self
    }

    /// Set the client IP address, which `@throttle` keys on.
    #[must_use]
    pub fn with_ip(mut self, ip: impl Into<String>) -> Self {
        self.ip = Some(ip.into());
        self
    }

    /// The data source.
    #[must_use]
    pub fn source(&self) -> &Arc<dyn DataSource> {
        &self.source
    }

    /// The signed-in user.
    #[must_use]
    pub fn user(&self) -> Option<&AuthUser> {
        self.user.as_ref()
    }

    /// The client IP address.
    #[must_use]
    pub fn ip(&self) -> Option<&str> {
        self.ip.as_deref()
    }
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("user", &self.user.is_some())
            .field("ip", &self.ip)
            .finish_non_exhaustive()
    }
}
