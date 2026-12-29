//! The seam between the GraphQL engine and the application: queries, writes, validation, hashing and rate limits.

use std::any::Any;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures_util::future::BoxFuture;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value as Json};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::query::{Aggregate, HasPivot, Partition, PartitionBatch, PartitionPage, QuerySpec};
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
    /// Match by configured columns first, then by a supplied primary key. Update the match or insert a new row.
    Upsert {
        /// The table.
        table: String,
        /// The key column.
        key: String,
        /// Columns that must all have non-null values. An empty list uses only the primary key.
        identifying: Vec<String>,
        /// The column values.
        values: Row,
    },
    /// Delete the rows that match and return them as they were. On a table with a `deleted_at` column this is a
    /// soft delete unless `force` is set.
    Delete {
        /// The rows to delete.
        query: QuerySpec,
        /// Remove the rows even from a soft-deleting table (`@forceDelete`).
        force: bool,
    },
    /// Clear `deleted_at` on the soft-deleted rows that match and return them (`@restore`).
    Restore {
        /// The rows to restore.
        query: QuerySpec,
    },
    /// Insert a row without reading it back, such as a pivot row.
    Insert {
        /// The table.
        table: String,
        /// The column values.
        values: Row,
    },
    /// Set columns on every row that matches, such as a foreign key when connecting relations.
    UpdateWhere {
        /// The rows to change.
        query: QuerySpec,
        /// The column values.
        values: Row,
    },
}

/// The result of one [`Mutation`].
#[derive(Debug, Clone, PartialEq)]
pub enum MutationOutput {
    /// The written row, or `None` when an update found nothing.
    One(Option<Row>),
    /// The deleted or restored rows.
    Many(Vec<Row>),
    /// The number of rows an insert or bulk update touched.
    Affected(u64),
}

/// Runs queries and writes for the GraphQL engine. The `laravel` feature implements it on the framework's query
/// builder; implement it yourself to serve a schema from another store.
pub trait DataSource: Send + Sync + 'static {
    /// Every row the query matches.
    fn select(&self, query: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>>;

    /// Filter and order the query as for [`Self::select`], then page each partition independently.
    /// The query has no global limit or offset. Omit keys with no matches, but keep the total for a
    /// page past the end when requested.
    ///
    /// Return `Ok(None)` when the query cannot be batched. The engine then loads each parent separately,
    /// as it does by default. Errors from executing a supported query propagate to the field.
    fn select_partitioned(
        &self,
        query: QuerySpec,
        partition: Partition,
    ) -> BoxFuture<'_, Result<Option<Vec<PartitionPage>>>> {
        let _ = (query, partition);
        Box::pin(async { Ok(None) })
    }

    /// Like [`Self::select_partitioned`], but page matches through a pivot or intermediate table.
    /// Group by the parent key on the pivot, count every matching link (including repeated links),
    /// and attach each link's attributes to its related row as `pivot`. Apply both queries' filters
    /// before paging.
    ///
    /// Return `Ok(None)` to decline the whole query. If only some parents need the original
    /// queries, list their keys in [`PartitionBatch::retry`]. Other omitted keys have no matches.
    fn select_partitioned_via(
        &self,
        query: QuerySpec,
        pivot: HasPivot,
        partition: Partition,
    ) -> BoxFuture<'_, Result<Option<PartitionBatch>>> {
        let _ = (query, pivot, partition);
        Box::pin(async { Ok(None) })
    }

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

    /// Run `work` atomically: every query it sends through this data source commits or rolls back together. The
    /// default runs it as is.
    fn transaction<'a>(&'a self, work: BoxFuture<'a, Result<Json>>) -> BoxFuture<'a, Result<Json>> {
        work
    }

    /// Learn about the tables a schema uses (timestamps, soft deletes) before any request needs them. The default
    /// does nothing.
    fn prepare(&self, tables: Vec<String>) -> BoxFuture<'_, Result<()>> {
        let _ = tables;
        Box::pin(async { Ok(()) })
    }

    /// Read a value from the cache for `@cache`. The default caches nothing.
    fn cache_get(&self, key: String) -> BoxFuture<'_, Result<Option<Json>>> {
        let _ = key;
        Box::pin(async { Ok(None) })
    }

    /// Store a value in the cache for `@cache`; `ttl` of `None` keeps it for a long time. The default does nothing.
    fn cache_put(&self, key: String, value: Json, ttl: Option<Duration>) -> BoxFuture<'_, Result<()>> {
        let _ = (key, value, ttl);
        Box::pin(async { Ok(()) })
    }

    /// Increment a cache counter, creating it, and return the new value; `@clearCache` bumps versions this way. The
    /// default returns 0.
    fn cache_increment(&self, key: String) -> BoxFuture<'_, Result<i64>> {
        let _ = key;
        Box::pin(async { Ok(0) })
    }

    /// Store an uploaded file (from a GraphQL multipart request) on a disk for `@upload` and return its path. The
    /// default fails.
    fn store_upload(
        &self,
        upload: Arc<dyn Any + Send + Sync>,
        disk: Option<String>,
        path: String,
        public: bool,
    ) -> BoxFuture<'_, Result<String>> {
        let _ = (upload, disk, path, public);
        Box::pin(async { Err(Error::internal("@upload needs a data source that stores files")) })
    }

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

/// Immutable server-projected roots for `@inject`, shared only within one logical request.
///
/// The trusted producer owns the size and contents of the projection. This value does not authenticate it;
/// create a fresh projection for each logical request. Root names are case-sensitive, and Debug output omits
/// projected keys and values. Every `@cache` key of a projected request includes a versioned fingerprint
/// of all its injection values. Object key order is ignored, but array order and scalar types are retained.
/// Original values are unchanged. This is cache partitioning, not authorization or blanket redaction.
///
/// ```
/// use laravel_lighthouse::{Context, InjectionValues, Result};
/// use serde_json::json;
///
/// fn project(context: Context) -> Result<Context> {
///     let values = InjectionValues::try_new(
///         json!({ "client": { "id": "server-a" } }).as_object().unwrap().clone(),
///     )?;
///     context.with_injection_values(values)
/// }
/// ```
#[derive(Clone)]
pub struct InjectionValues {
    values: Arc<Row>,
    fingerprint: Arc<str>,
}

// Sort borrowed entries, not the projection: resolvers can observe its original object order.
struct CanonicalObject<'a>(&'a Row);
struct CanonicalValue<'a>(&'a Json);

impl Serialize for CanonicalObject<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut entries: Vec<_> = self.0.iter().collect();
        entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
        let mut map = serializer.serialize_map(Some(entries.len()))?;
        for (key, value) in entries {
            map.serialize_entry(key, &CanonicalValue(value))?;
        }
        map.end()
    }
}

impl Serialize for CanonicalValue<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self.0 {
            Json::Object(row) => CanonicalObject(row).serialize(serializer),
            Json::Array(values) => {
                let mut sequence = serializer.serialize_seq(Some(values.len()))?;
                for value in values {
                    sequence.serialize_element(&Self(value))?;
                }
                sequence.end()
            }
            value => value.serialize(serializer),
        }
    }
}

struct FingerprintWriter(Sha256);

impl std::io::Write for FingerprintWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl InjectionValues {
    /// Consume an owned JSON object as a request's injection values.
    ///
    /// # Errors
    ///
    /// When a root is empty, contains `.` or `*`, is reserved for `user` or `request`, or fingerprint serialization fails.
    pub fn try_new(values: Row) -> Result<Self> {
        if values.keys().any(|root| {
            root.is_empty() || root.contains('.') || root.contains('*') || matches!(root.as_str(), "user" | "request")
        }) {
            return Err(Error::internal("Invalid injection value roots."));
        }
        let mut writer = FingerprintWriter(Sha256::new());
        writer.0.update(b"lighthouse:injection:v1\0");
        serde_json::to_writer(&mut writer, &CanonicalObject(&values))
            .map_err(|_| Error::internal("Unable to fingerprint injection values."))?;
        let fingerprint = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(writer.0.finalize());
        Ok(Self {
            values: Arc::new(values),
            fingerprint: Arc::from(fingerprint),
        })
    }
}

impl fmt::Debug for InjectionValues {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InjectionValues").finish_non_exhaustive()
    }
}

/// Per-request state that resolvers see.
#[derive(Clone)]
pub struct Context {
    pub(crate) source: Arc<dyn DataSource>,
    pub(crate) user: Option<AuthUser>,
    pub(crate) ip: Option<String>,
    pub(crate) spawner: Option<Spawner>,
    pub(crate) can_spawn: fn() -> bool,
    pub(crate) uploads: Vec<Arc<dyn Any + Send + Sync>>,
    pub(crate) injection_values: Option<InjectionValues>,
    /// Capture GraphQL response paths for the resolver infos in this request.
    pub(crate) resolver_paths: bool,
}

impl Context {
    /// A context for a request.
    pub fn new(source: Arc<dyn DataSource>) -> Self {
        Self {
            source,
            user: None,
            ip: None,
            spawner: None,
            can_spawn: || true,
            uploads: Vec::new(),
            injection_values: None,
            resolver_paths: false,
        }
    }

    /// Capture response paths in [`crate::ResolveInfo`] for this GraphQL operation.
    ///
    /// Disabled by default. When enabled, each field that needs resolver info captures its own path,
    /// even if the resolver or field middleware never calls [`crate::ResolveInfo::path`].
    #[must_use]
    pub fn with_resolver_paths(mut self) -> Self {
        self.resolver_paths = true;
        self
    }

    /// Replace the data source while preserving the rest of the context.
    ///
    /// Call this before execution so loaders bind to the new source.
    #[must_use]
    pub fn with_source(mut self, source: Arc<dyn DataSource>) -> Self {
        self.source = source;
        self
    }

    /// Attach frozen server-projected injection values once, including an empty projection.
    ///
    /// Clone the context only within the same logical request; a later request needs fresh values and context.
    ///
    /// # Errors
    ///
    /// When values were already attached. Existing user and request roots remain separate.
    pub fn with_injection_values(mut self, values: InjectionValues) -> Result<Self> {
        if self.injection_values.is_some() {
            return Err(Error::internal("Injection values are already attached."));
        }
        self.injection_values = Some(values);
        Ok(self)
    }

    /// Attach the files of a GraphQL multipart request. Variables refer to them with
    /// `{"__lighthouse_upload": index}`, which the `Upload` scalar accepts and `@upload` stores.
    #[must_use]
    pub fn with_uploads(mut self, uploads: Vec<Arc<dyn Any + Send + Sync>>) -> Self {
        self.uploads = uploads;
        self
    }

    /// An uploaded file by its index in the multipart request.
    #[must_use]
    pub fn upload(&self, index: usize) -> Option<&Arc<dyn Any + Send + Sync>> {
        self.uploads.get(index)
    }

    /// Set how batch loads run in the background. By default, requests use `tokio::spawn` inside a Tokio
    /// runtime and run without batching elsewhere. Frameworks with task-local state can pass their own spawner.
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

    pub(crate) fn injection_value(&self, root: &str) -> Option<&Json> {
        self.injection_values.as_ref()?.values.get(root)
    }

    pub(crate) fn injection_fingerprint(&self) -> Option<&str> {
        self.injection_values.as_ref().map(|values| values.fingerprint.as_ref())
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
