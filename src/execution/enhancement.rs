//! Immutable native inputs for opt-in caller-owned query composition.

use super::args::{ARG_BUILDERS, BuilderArgs, WhereConditions};
use super::plan::{FieldPlan, model_for_type};
use crate::Row;
use crate::registry::{GlobalScopeFn, Lighthouse, ModelBinding, ScopeFn};
use crate::schema::{Document, HasDirectives, InputValueDef};
use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

// Scoped native SQLite observations exercised 32 alternating objects / 64 Condition levels.
// Keep helper-generated Clone/PartialEq/drop and ORM inputs at half that observed depth.
const MAX_CONDITION_LEVELS: usize = 16;
const MAX_VALUE_DEPTH: usize = MAX_CONDITION_LEVELS * 2 + 1; // Grouped input plus its argument-map wrapper.

fn grouped_depth(value: &serde_json::Value) -> bool {
    let mut nodes = vec![(std::slice::from_ref(value).iter(), 1)];
    while let Some((items, level)) = nodes.last_mut() {
        let level = *level;
        let Some(node) = items.next() else {
            nodes.pop();
            continue;
        };
        // Every condition object can emit its own All wrapper and a leaf/group level.
        if level > MAX_CONDITION_LEVELS {
            return false;
        }
        if let Some(object) = node.as_object() {
            for key in ["AND", "OR"] {
                if let Some(children) = object.get(key).and_then(serde_json::Value::as_array) {
                    nodes.push((children.iter(), level + 1));
                }
            }
        }
    }
    enum Children<'a> {
        Array(std::slice::Iter<'a, serde_json::Value>),
        Object(serde_json::map::Values<'a>),
    }
    // Iterator frames retain only active containers, not a reference for every sibling.
    let mut values = vec![(Children::Array(std::slice::from_ref(value).iter()), 2)];
    while let Some((children, depth)) = values.last_mut() {
        let depth = *depth;
        let next = match children {
            Children::Array(items) => items.next(),
            Children::Object(items) => items.next(),
        };
        let Some(value) = next else {
            values.pop();
            continue;
        };
        if depth > MAX_VALUE_DEPTH {
            return false;
        }
        match value {
            serde_json::Value::Array(items) => values.push((Children::Array(items.iter()), depth + 1)),
            serde_json::Value::Object(object) => values.push((Children::Object(object.values()), depth + 1)),
            _ => {}
        }
    }
    true
}

fn supported_depth(builder: &BuilderArgs) -> bool {
    // No traversal/allocation for existing flat arguments or unrelated finalized scope data.
    builder.where_conditions.iter().all(|input| match input {
        WhereConditions::BuiltIn { value, relation: None } => grouped_depth(value),
        _ => true, // Unsupported handler/relation variants retain their existing rejection path.
    })
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub(crate) state: Arc<State>,
    pub(crate) builder: BuilderArgs,
    pub(crate) args: Row,
    excessive_depth: bool,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot").finish_non_exhaustive()
    }
}

fn supported_args(
    document: &Document,
    args: &[InputValueDef],
    visited: &mut HashSet<(String, bool)>,
    allow_eq: bool,
) -> bool {
    args.iter().all(|arg| {
        if arg
            .directive("whereConditions")
            .is_some_and(|directive| super::args::where_handler(directive.args.get("handler")).is_some())
        {
            return false;
        }
        if ARG_BUILDERS
            .iter()
            .any(|name| arg.has_directive(name) && !(allow_eq && matches!(*name, "eq" | "whereConditions" | "orderBy")))
        {
            return false;
        }
        let name = arg.ty.base();
        if let Some(ty) = document.get(name)
            && let crate::schema::Kind::Input { fields } = &ty.kind
        {
            let allow_eq = allow_eq && arg.has_directive("spread");
            // The same input can be reached through both spread and non-spread edges.
            if !visited.insert((name.to_owned(), allow_eq)) {
                return true;
            }
            return supported_args(document, fields, visited, allow_eq);
        }
        true
    })
}

/// Final canonical policies are reconciled once, after AST manipulation.
pub(crate) struct State {
    pub(crate) bindings: HashMap<TypeId, ModelBinding>,
    pub(crate) scopes: HashMap<(String, String), ScopeFn>,
    pub(crate) global_scopes: HashMap<String, Vec<(String, GlobalScopeFn)>>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("models", &self.bindings.len())
            .finish_non_exhaustive()
    }
}

impl State {
    pub(crate) fn new(document: &Document, lighthouse: &Lighthouse) -> Self {
        let mut identities = HashMap::new();
        let mut conflicts = HashSet::new();
        for binding in &lighthouse.model_bindings {
            let identity = (binding.type_id, &binding.table, &binding.key);
            if let Some(previous) = identities.insert(&binding.name, identity)
                && previous != identity
            {
                conflicts.insert(&binding.name);
            }
        }
        let mut bindings = HashMap::new();
        let mut names = HashSet::new();
        for binding in &lighthouse.model_bindings {
            if !binding.canonical || conflicts.contains(&binding.name) {
                continue;
            }
            let model = model_for_type(document, lighthouse, &binding.name);
            if model.name == binding.name && model.table == binding.table && model.key == binding.key {
                names.insert(binding.name.clone());
                bindings.entry(binding.type_id).or_insert_with(|| binding.clone());
            }
        }
        Self {
            bindings,
            scopes: lighthouse
                .scopes
                .iter()
                .filter(|((name, _), _)| names.contains(name))
                .map(|(key, scope)| (key.clone(), Arc::clone(scope)))
                .collect(),
            global_scopes: lighthouse
                .global_scopes
                .iter()
                .filter(|(name, _)| names.contains(*name))
                .map(|(name, scopes)| (name.clone(), scopes.clone()))
                .collect(),
        }
    }
}

pub(crate) fn supported(document: &Document, lighthouse: &Lighthouse, plan: &FieldPlan) -> bool {
    plan.parent == "Query"
        && plan.field.has_directive("field")
        && !lighthouse.directive_map.contains_key("field")
        && plan.field_conditions.is_empty()
        && plan.field_orders.is_empty()
        && plan.field_builders.is_empty()
        && plan.where_auth.is_none()
        && plan.scopes.is_empty()
        && plan.builder.is_none()
        && supported_args(document, &plan.field.args, &mut HashSet::new(), true)
}

impl Snapshot {
    pub(crate) fn check_depth(&self) -> crate::Result<()> {
        if self.excessive_depth {
            return Err(crate::Error::client(
                "Query enhancement input nesting exceeds supported depth.",
            ));
        }
        Ok(())
    }

    pub(crate) fn grouped_conditions(&self, columns: &[String]) -> crate::Result<Vec<crate::query::Condition>> {
        let mut conditions = Vec::new();
        for input in &self.builder.where_conditions {
            let WhereConditions::BuiltIn { value, relation: None } = input else {
                return Err(crate::Error::internal(
                    "Query enhancement requires built-in conditions without handlers or relations.",
                ));
            };
            if let Some(condition) = super::conditions::enhancement_conditions(value, columns)? {
                conditions.push(condition);
            }
        }
        Ok(conditions)
    }

    pub(crate) fn capture(state: &Arc<State>, builder: &BuilderArgs, args: &Row) -> Self {
        let excessive_depth = !supported_depth(builder);
        Self {
            state: Arc::clone(state),
            builder: if excessive_depth {
                BuilderArgs::default()
            } else {
                builder.clone()
            },
            args: if excessive_depth { Row::new() } else { args.clone() },
            excessive_depth,
        }
    }
}
