//! Opt-in additive composition on canonical typed model queries.

use crate::query::{Condition, QuerySpec, Trashed};
use crate::{Error, ResolveInfo, Result};
use laravel::db::{Builder, col};
use laravel::model::Model;
use serde_json::Value as Json;
use std::any::TypeId;

fn invalid() -> Error {
    Error::internal("Query enhancement requires a canonical registered model and supported additive operations.")
}

fn validate(previous: &QuerySpec, next: &QuerySpec, columns: &[String]) -> Result<()> {
    // Every field is named here, so a field added to `QuerySpec` later fails to compile until it is checked.
    let QuerySpec {
        table,
        conditions,
        orders,
        limit,
        offset,
        trashed,
    } = next;
    if *table != previous.table
        || *trashed != Trashed::Without
        || limit.is_some()
        || offset.is_some()
        || *orders != previous.orders
        || !conditions.starts_with(&previous.conditions)
        || conditions[previous.conditions.len()..].iter().any(|condition| {
            !matches!(condition,
            Condition::Compare { column, part: None, .. } if columns.contains(column))
        })
    {
        return Err(invalid());
    }
    Ok(())
}

impl ResolveInfo {
    /// Add the supported Lighthouse constraints to a caller-owned canonical model query.
    ///
    /// This opt-in helper is for ordinary named `@field` resolvers on `Query`. Basic
    /// `@eq`, grouped `@whereConditions` with built-in or registered non-relation leaf
    /// operators, and plain argument `@orderBy` are supported directly or through `@spread`;
    /// plain input data may remain nested. Registered leaves dispatch per helper call with
    /// their optional input value unchanged, including opaque JSON data. Their scalar or
    /// nested `All`/`Any` output must use known model columns and supported non-relation
    /// operations. Registration does not establish authorization.
    /// Custom whole-tree handlers, HAS/relations, JSON-specific conditions, other query-builder
    /// directives, field constraints and resolver-directive replacements remain unsupported,
    /// not silently ignored.
    /// Classification follows final schema definitions, including omitted input branches;
    /// it is not limited to directives on values supplied by the current request.
    ///
    /// The provider must have an unambiguous canonical registration for `M`, such as
    /// [`model::<M>()`](crate::LighthouseServiceProvider::model). The builder must originate
    /// from unaliased canonical `M::query()`, without a replacement/derived source, union,
    /// relation source or prior enhancement. Arbitrary source changes and prior enhancement
    /// cannot be detected through the ORM public API; these remain caller preconditions.
    /// Existing caller joins, predicates, ordering and other builder state are retained;
    /// appended leaf columns and order terms are qualified to the canonical model table.
    /// Client orders append after caller orders in supplied order, without deduplication.
    /// A single value at a declared list is prepared as a one-item list, the same as in native
    /// queries.
    /// Empty groups emit no predicate; mixed nodes combine their leaf and groups with AND,
    /// unlike the inherited PHP boolean inside OR. Leaves admit scalar comparisons, scalar
    /// IN/NOT_IN lists, exactly two BETWEEN/NOT_BETWEEN bounds and null checks. Missing
    /// comparison values differ from explicit null; a null operator uses native equality.
    /// LIKE/NOT_LIKE reuse native Rust
    /// case-insensitive matching, not PostgreSQL PHP LIKE semantics.
    ///
    /// Explicit named scopes run in order with an immutable object of finalized arguments,
    /// then registered global scopes run. Scopes may only append flat native comparisons
    /// on known model columns; they cannot replace predicates, change the table or add
    /// ordering, limits, offsets or trashed overrides. Default soft-delete exclusion is
    /// added only when the registered table has its deleted column. Native value/null
    /// binding is reused; this does not guarantee every value fits every driver/column.
    ///
    /// Schema policy is shared; supported resolver invocations retain owned prepared inputs.
    /// Each helper call copies arguments/predicates and checks each scope's growing
    /// protected prefix, so many scopes can cause quadratic copying/validation work.
    /// Trusted synchronous callbacks must not perform I/O; synchrony does not bound their
    /// output or make external effects reversible. Independently constructed count/row
    /// builders may each be enhanced; repeated enhancement is not promised idempotent.
    /// When this method is called, before recursive construction of supplied built-in grouped
    /// inputs, a guard permits at most 16 condition objects along a branch (32 generated wrapper/leaf
    /// levels) and value depth 32 from each grouped root (33 including its argument-map wrapper).
    /// Unrelated finalized scope arguments and existing flat comparisons are not traversed or
    /// restricted by this guard, and it never changes the field's arguments that `@can`, `@cache`
    /// and the resolver see. Flat width is not capped. These helper-only limits do not bound
    /// earlier parsing/copies, opaque caller queries, trusted callback output or total work;
    /// they are not an end-to-end stack-safety guarantee. This method does not execute, count,
    /// paginate or open a transaction.
    ///
    /// # Errors
    ///
    /// Returns a fixed client-safe nesting error when the structural input guard is exceeded.
    /// If an `@orderBy` list entry has a blank column, or input trimming turned its column into
    /// null, this method returns an error before any scope or database read runs.
    /// Returns an internal error for unsupported operations, missing/conflicting canonical
    /// registration, unknown columns/scopes, malformed built-in conditions or non-additive
    /// scope output. Registered operator callback errors propagate before scopes or database
    /// reads. All helper validation finishes before predicates are appended to the passed builder.
    /// Errors return no builder and never trigger fallback reads; earlier callback effects are
    /// not rolled back.
    pub fn enhance_builder<M: Model>(&self, builder: Builder<M>, scopes: &[&str]) -> Result<Builder<M>> {
        let snapshot = self.enhancement.as_ref().ok_or_else(invalid)?;
        snapshot.check_depth()?;
        let args = &snapshot.builder;
        if args.invalid_orders
            || args.limit.is_some()
            || !args.scopes.is_empty()
            || !args.searches.is_empty()
            || !args.key_sets.is_empty()
            || !args.builder_methods.is_empty()
            || args.trashed.is_some()
            || !args.without_scopes.is_empty()
        {
            return Err(invalid());
        }
        let binding = snapshot.state.bindings.get(&TypeId::of::<M>()).ok_or_else(invalid)?;
        if binding.name != M::META.name || binding.table != M::META.table || binding.key != M::META.key.name() {
            return Err(invalid());
        }
        if args.conditions.iter().any(|condition| {
            !matches!(condition,
            Condition::Compare { operator: crate::query::Operator::Eq, part: None, column, .. }
                if binding.columns.contains(column))
        }) {
            return Err(invalid());
        }
        if args.orders.iter().any(|order| !binding.columns.contains(&order.column)) {
            return Err(invalid());
        }
        let mut spec = QuerySpec::table(binding.table.clone());
        spec.orders.extend(args.orders.iter().cloned());
        spec.conditions.extend(args.conditions.iter().cloned());
        spec.conditions.extend(snapshot.grouped_conditions(&binding.columns)?);
        let finalized = Json::Object(snapshot.args.clone());
        for name in scopes {
            let scope = snapshot
                .state
                .scopes
                .get(&(binding.name.clone(), (*name).to_owned()))
                .ok_or_else(invalid)?;
            let previous = spec.clone();
            scope(&mut spec, &finalized);
            validate(&previous, &spec, &binding.columns)?;
        }
        for (_, scope) in snapshot.state.global_scopes.get(&binding.name).into_iter().flatten() {
            let previous = spec.clone();
            scope(&mut spec);
            validate(&previous, &spec, &binding.columns)?;
        }
        let builder = super::source::append_filters(builder, &spec)?;
        Ok(match &binding.deleted_at {
            Some(column) => builder.filter(col(format!("{}.{}", binding.table, column)).is_null()),
            None => builder,
        })
    }
}
