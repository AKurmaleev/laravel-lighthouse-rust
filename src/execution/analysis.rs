//! Static analysis of a request before it runs: query complexity (with `@complexity`) and the `Cache-Control`
//! header from `@cacheControl`.

use std::collections::{HashMap, HashSet};

use crate::engine::parser::types::{
    DocumentOperations, ExecutableDocument, FragmentDefinition, OperationDefinition, OperationType, Selection,
    SelectionSet,
};
use crate::engine::{Name, Positioned, ServerError, Value, Variables};
use serde_json::Value as Json;

use super::resolve::Shared;
use super::value::to_json;
use crate::datasource::Row;
use crate::schema::{Directive, HasDirectives, Kind};

pub(super) type Fragments = HashMap<Name, Positioned<FragmentDefinition>>;

/// The operation a request runs.
pub(super) fn operation<'a>(document: &'a ExecutableDocument, name: Option<&str>) -> Option<&'a OperationDefinition> {
    match (&document.operations, name) {
        (DocumentOperations::Single(operation), None) => Some(&operation.node),
        (DocumentOperations::Multiple(operations), Some(name)) => operations.get(name).map(|operation| &operation.node),
        (DocumentOperations::Multiple(operations), None) if operations.len() == 1 => {
            operations.values().next().map(|operation| &operation.node)
        }
        _ => None,
    }
}

/// Add the selected operation's Boolean variable defaults for variables the request leaves out.
///
/// The engine reads only the request's variables for `@skip` and `@include`. Other defaults stay out, because a
/// variable in the request also turns on the engine's validation of every argument that uses it.
pub(super) fn apply_boolean_defaults(request: &mut crate::engine::Request) {
    let name = request.operation_name.clone();
    // The engine reports parse failures and unknown operations.
    let Ok(document) = request.parsed_query() else {
        return;
    };
    let Some(op) = operation(document, name.as_deref()) else {
        return;
    };
    let defaults: Vec<_> = op
        .variable_definitions
        .iter()
        .filter_map(|def| match def.node.default_value.as_ref()?.node {
            Value::Boolean(flag) => Some((def.node.name.node.clone(), Value::Boolean(flag))),
            _ => None,
        })
        .collect();
    for (name, value) in defaults {
        request.variables.entry(name).or_insert(value);
    }
}

/// Variables with neither an explicit value nor a default in the selected operation.
pub(super) struct MissingVariables(pub(super) HashSet<Name>);

pub(super) fn missing_variables(
    request: &mut crate::engine::Request,
    track_missing: bool,
) -> Result<Option<MissingVariables>, ServerError> {
    let name = request.operation_name.take();
    let variables = std::mem::take(&mut request.variables);
    let result = match request
        .parsed_query()
        .ok()
        .and_then(|document| operation(document, name.as_deref()))
    {
        Some(op) => missing_variables_for_operation(op, &variables, track_missing),
        None => Ok(None),
    };
    request.operation_name = name;
    request.variables = variables;
    result
}

fn missing_variables_for_operation(
    operation: &OperationDefinition,
    variables: &Variables,
    track_missing: bool,
) -> Result<Option<MissingVariables>, ServerError> {
    let mut missing = track_missing.then(HashSet::new);
    for def in &operation.variable_definitions {
        if variables.contains_key(&def.node.name.node) || def.node.default_value.is_some() {
            continue;
        }
        if !def.node.var_type.node.nullable {
            return Err(ServerError::new(
                format!(
                    "Variable \"${}\" of required type \"{}\" was not provided.",
                    def.node.name.node, def.node.var_type.node
                ),
                Some(def.pos),
            ));
        }
        if let Some(missing) = &mut missing {
            missing.insert(def.node.name.node.clone());
        }
    }

    Ok(missing.filter(|missing| !missing.is_empty()).map(MissingVariables))
}

pub(super) fn root_type(kind: OperationType) -> &'static str {
    match kind {
        OperationType::Query => "Query",
        OperationType::Mutation => "Mutation",
        OperationType::Subscription => "Subscription",
    }
}

/// A field and the type on which it was written, before runtime conditions are applied.
#[derive(Clone, Copy)]
pub(super) struct Selected<'a> {
    pub(super) parent: &'a str,
    pub(super) field: &'a Positioned<crate::engine::parser::types::Field>,
    pub(super) order: usize,
}

/// Visit each occurrence in source order. Complexity and cache policy use every occurrence.
/// Field merging also keeps the conditions of each occurrence for execution.
pub(super) fn fields<'a>(
    set: &'a SelectionSet,
    parent: &'a str,
    fragments: &'a Fragments,
    variables: Option<&Variables>,
    mut visit: impl FnMut(Selected<'a>, Option<&[&'a str]>),
) {
    struct Walk<'a, 'v, F> {
        fragments: &'a Fragments,
        variables: Option<&'v Variables>,
        visit: F,
        stack: HashSet<&'a str>,
        conditions: Vec<&'a str>,
        order: usize,
    }

    impl<'a, F: FnMut(Selected<'a>, Option<&[&'a str]>)> Walk<'a, '_, F> {
        fn walk(&mut self, set: &'a SelectionSet, parent: &'a str, active: bool) {
            for item in &set.items {
                let active = active && self.variables.is_none_or(|variables| included(&item.node, variables));
                let (nested, condition, name) = match &item.node {
                    Selection::Field(field) => {
                        let selected = Selected {
                            parent,
                            field,
                            order: self.order,
                        };
                        (self.visit)(selected, active.then_some(&self.conditions));
                        self.order += 1;
                        continue;
                    }
                    Selection::InlineFragment(fragment) => (
                        &fragment.node.selection_set.node,
                        fragment.node.type_condition.as_ref(),
                        None,
                    ),
                    Selection::FragmentSpread(spread) => {
                        let name = spread.node.fragment_name.node.as_str();
                        let Some(fragment) = self.fragments.get(name) else {
                            continue;
                        };
                        if !self.stack.insert(name) {
                            continue;
                        }
                        (
                            &fragment.node.selection_set.node,
                            Some(&fragment.node.type_condition),
                            Some(name),
                        )
                    }
                };
                if let Some(condition) = condition {
                    let on = condition.node.on.node.as_str();
                    self.conditions.push(on);
                    self.walk(nested, on, active);
                    self.conditions.pop();
                } else {
                    self.walk(nested, parent, active);
                }
                if let Some(name) = name {
                    self.stack.remove(name);
                }
            }
        }
    }

    Walk {
        fragments,
        variables,
        visit: &mut visit,
        stack: HashSet::new(),
        conditions: Vec::new(),
        order: 0,
    }
    .walk(set, parent, true);
}

fn included(selection: &Selection, variables: &Variables) -> bool {
    use crate::engine::QueryValue;
    selection.directives().iter().all(|directive| {
        let include = match directive.node.name.node.as_str() {
            "include" => true,
            "skip" => false,
            _ => return true,
        };
        let Some(value) = directive.node.get_argument("if") else {
            return true;
        };
        let flag = match &value.node {
            QueryValue::Boolean(flag) => *flag,
            QueryValue::Variable(name) => matches!(variables.get(name), Some(Value::Boolean(true))),
            _ => false,
        };
        include == flag
    })
}

fn arguments(field: &crate::engine::parser::types::Field, variables: &Variables) -> Row {
    field
        .arguments
        .iter()
        .filter_map(|(name, value)| {
            let value = value
                .node
                .clone()
                .into_const_with(|variable| Ok::<_, ()>(variables.get(&variable).cloned().unwrap_or_default()))
                .ok()?;
            Some((name.node.to_string(), to_json(value)))
        })
        .collect()
}

/// The complexity of a request, counting each field as 1 plus its children, paginated fields as their children
/// times the page size, and `@complexity` fields through their registered function.
pub(crate) fn complexity(
    shared: &Shared,
    document: &ExecutableDocument,
    operation_name: Option<&str>,
    variables: &Variables,
) -> usize {
    let Some(operation) = operation(document, operation_name) else {
        return 0;
    };

    let mut effective = variables.clone();
    for variable in &operation.variable_definitions {
        if !effective.contains_key(&variable.node.name.node)
            && let Some(default) = &variable.node.default_value
        {
            effective.insert(variable.node.name.node.clone(), default.node.clone());
        }
    }
    selection_complexity(
        shared,
        &operation.selection_set.node,
        root_type(operation.ty),
        &document.fragments,
        &effective,
        0,
    )
}

fn selection_complexity(
    shared: &Shared,
    set: &SelectionSet,
    parent: &str,
    fragments: &Fragments,
    variables: &Variables,
    depth: usize,
) -> usize {
    if depth > 64 {
        return 0;
    }

    let mut selected = Vec::new();
    fields(set, parent, fragments, None, |field, _| selected.push(field));

    selected
        .iter()
        .map(|selected| {
            let definition = shared
                .document
                .get(selected.parent)
                .and_then(|ty| ty.field(&selected.field.node.name.node));
            let child_type = definition.map_or("", |definition| definition.ty.base());
            let children = selection_complexity(
                shared,
                &selected.field.node.selection_set.node,
                child_type,
                fragments,
                variables,
                depth + 1,
            );
            let Some(definition) = definition else {
                return 1 + children;
            };
            let args = arguments(&selected.field.node, variables);

            if let Some(function) = definition
                .directive("complexity")
                .and_then(|directive| directive.string("resolver"))
                .and_then(|name| shared.lighthouse.complexities.get(name))
            {
                return function(children, &args);
            }

            if shared
                .document
                .paginated
                .contains_key(&(selected.parent.to_owned(), selected.field.node.name.node.to_string()))
            {
                let first = args
                    .get("first")
                    .and_then(Json::as_u64)
                    .or_else(|| {
                        definition
                            .arg("first")
                            .and_then(|arg| arg.default.clone())
                            .and_then(|value| value.into_json().as_u64())
                    })
                    .unwrap_or(1);
                return 1 + children.saturating_mul(usize::try_from(first).unwrap_or(usize::MAX));
            }

            1 + children
        })
        .fold(0usize, usize::saturating_add)
}

/// `Cache-Control` settings collected from the selected fields.
#[derive(Debug, Default)]
struct CacheControl {
    max_age: Option<i64>,
    private: bool,
}

impl CacheControl {
    fn add_max_age(&mut self, max_age: i64) {
        self.max_age = Some(self.max_age.map_or(max_age, |current| current.min(max_age)));
    }

    fn apply(&mut self, directive: &Directive) {
        if !directive.bool("inheritMaxAge").unwrap_or(false) {
            self.add_max_age(directive.int("maxAge").unwrap_or(0));
        }
        if directive.string("scope") == Some("PRIVATE") {
            self.private = true;
        }
    }
}

/// The `Cache-Control` header for a request, as Lighthouse computes it from `@cacheControl`.
pub(crate) fn cache_control(shared: &Shared, document: &ExecutableDocument, operation_name: Option<&str>) -> String {
    let mut control = CacheControl::default();

    if let Some(operation) = operation(document, operation_name) {
        visit_cache(
            shared,
            &operation.selection_set.node,
            root_type(operation.ty),
            &document.fragments,
            &mut control,
            0,
        );
    }

    let scope = if control.private { "private" } else { "public" };
    match control.max_age.unwrap_or(0) {
        age if age > 0 => format!("max-age={age}, {scope}"),
        _ => format!("no-cache, {scope}"),
    }
}

fn visit_cache(
    shared: &Shared,
    set: &SelectionSet,
    parent: &str,
    fragments: &Fragments,
    control: &mut CacheControl,
    depth: usize,
) {
    if depth > 64 {
        return;
    }

    let mut selected = Vec::new();
    fields(set, parent, fragments, None, |field, _| selected.push(field));
    let root = matches!(parent, "Query" | "Mutation" | "Subscription");

    for item in selected {
        let Some(definition) = shared
            .document
            .get(item.parent)
            .and_then(|ty| ty.field(&item.field.node.name.node))
        else {
            continue;
        };

        if let Some(directive) = definition.directive("cacheControl") {
            control.apply(directive);
        } else if root {
            control.add_max_age(0);
            control.private = true;
        } else {
            let node = shared.document.get(definition.ty.base());
            match node.and_then(|ty| ty.directive("cacheControl")) {
                Some(directive) => control.apply(directive),
                None if node.is_some_and(|ty| !matches!(ty.kind, Kind::Scalar | Kind::Enum { .. })) => {
                    control.add_max_age(0)
                }
                None => {}
            }
        }

        visit_cache(
            shared,
            &item.field.node.selection_set.node,
            definition.ty.base(),
            fragments,
            control,
            depth + 1,
        );
    }
}
