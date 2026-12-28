//! Missing input fields in arguments that are written or handed to a resolver.
//!
//! Variables omitted by the request arrive as `null`. Fields absent from an input value remain absent. In both cases,
//! the argument or field's schema default applies when this resolver path allows it.

use std::collections::HashSet;

use serde_json::Value as Json;

use super::args::{final_name, input_fields, is_comparison_or_spread, overrides_scopes, owns_nested_defaults};
use super::nested::{ARG_RESOLVERS, is_write};
use super::plan::{FieldPlan, Resolver};
use super::resolve::Shared;
use crate::datasource::Row;
use crate::engine::{Name, QueryValue};
use crate::schema::{HasDirectives, InputValueDef};

/// A `@spread` input field whose default applies, with the names of its spread inputs.
pub(super) type SpreadField<'a> = (Vec<&'a str>, &'a InputValueDef);

type Literal<'q> = dyn Fn(&str) -> Option<&'q QueryValue> + 'q;

/// What the fields of an input describe.
#[derive(Clone, Copy)]
enum Scope<'a> {
    Fields {
        model: Option<&'a str>,
        context: FieldContext,
    },
    /// The operations on a relation, and its model type.
    Operations(Option<&'a str>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FieldContext {
    Plain,
    ModelFields,
    NestedWrite,
    BulkInput,
}

/// Apply defaults for missing fields and omitted variables. Defaults inside `@spread` inputs are returned for argument
/// merging because they compete with other arguments of the same name.
pub(super) fn apply<'a>(
    shared: &'a Shared,
    plan: &'a FieldPlan,
    args: &mut Row,
    argument: &Literal<'_>,
    missing: &HashSet<Name>,
) -> Vec<SpreadField<'a>> {
    let mut walk = Walk {
        shared,
        plan,
        missing,
        spread_fields: Vec::new(),
        expanding: Vec::new(),
        cyclic_default: None,
    };
    let model = plan.is_mutation().then_some(plan.model_type.as_str());
    let context = if model.is_none() {
        FieldContext::Plain
    } else if matches!(
        plan.resolver,
        Resolver::CreateMany | Resolver::UpdateMany | Resolver::UpsertMany(_)
    ) {
        FieldContext::BulkInput
    } else {
        FieldContext::ModelFields
    };
    walk.row(
        &plan.field.args,
        args,
        argument,
        Scope::Fields { model, context },
        Some(&[]),
        true,
    );
    walk.spread_fields
}

struct Walk<'a, 'm> {
    shared: &'a Shared,
    plan: &'a FieldPlan,
    missing: &'m HashSet<Name>,
    spread_fields: Vec<SpreadField<'a>>,
    expanding: Vec<&'a InputValueDef>,
    cyclic_default: Option<&'a InputValueDef>,
}

impl<'a> Walk<'a, '_> {
    /// `path` holds the `@spread` inputs around this row, or `None` below an ordinary input.
    fn row(
        &mut self,
        defs: &'a [InputValueDef],
        row: &mut Row,
        literal: &Literal<'_>,
        scope: Scope<'a>,
        path: Option<&[&'a str]>,
        literal_defaults: bool,
    ) {
        let root = path.is_some_and(|path| path.is_empty());
        for def in defs {
            let raw = literal(&def.name);
            let spread_without_priority = def.has_directive("spread") && path.is_none();
            // These directives own nested defaults. Continue walking so omitted-variable defaults retain their rules.
            let child_literal_defaults = literal_defaults
                && !(root && self.plan.is_mutation() && raw.is_none())
                && !owns_nested_defaults(def)
                && !spread_without_priority;
            let write = self.scope_write(scope, def);
            let inner = self.inner_scope(def, scope, write);
            let nested_path = path.filter(|_| def.has_directive("spread")).map(|path| {
                let mut path = path.to_vec();
                path.push(&def.name);
                path
            });
            let implicit_model_container = self.is_implicit_model_container(scope, def);
            if !self.expanding.is_empty() && (write || overrides_scopes(def)) {
                row.remove(&def.name);
                continue;
            }
            if matches!(raw, Some(QueryValue::Variable(name)) if self.missing.contains(name)) {
                // The default of an input field must not start a nested write, and no default may lift a scope
                // from a write.
                let applies = self.missing_default_applies(def, scope, root);
                match (def.default.as_ref().filter(|_| applies), path) {
                    (Some(_), Some(path)) if !path.is_empty() => {
                        row.remove(&def.name);
                        self.spread_fields.push((path.to_vec(), def));
                    }
                    (Some(default), _) => {
                        if root && self.plan.is_mutation() {
                            row.insert(def.name.clone(), default.to_json());
                        } else {
                            self.insert_default(
                                def,
                                row,
                                default.to_json(),
                                inner,
                                nested_path.as_deref(),
                                child_literal_defaults,
                            );
                        }
                    }
                    (None, _) => {
                        row.remove(&def.name);
                    }
                }
                continue;
            }

            // Fill omitted fields on existing input objects only when this resolver path allows new defaults.
            if raw.is_none()
                && !root
                && !row.contains_key(&def.name)
                && literal_defaults
                && !spread_without_priority
                && self.allows_literal_field_default(path)
                && !matches!(
                    scope,
                    Scope::Fields {
                        context: FieldContext::NestedWrite,
                        ..
                    }
                )
                && !implicit_model_container
                && !write
                && (!self.plan.is_mutation() || !overrides_scopes(def) || is_comparison_or_spread(def))
                && let Some(default) = &def.default
                && !self.supplied_output_name(defs, row, literal, scope, final_name(def))
            {
                match path {
                    Some(path) if !path.is_empty() => {
                        self.spread_fields.push((path.to_vec(), def));
                        continue;
                    }
                    _ => {
                        self.insert_default(
                            def,
                            row,
                            default.to_json(),
                            inner,
                            nested_path.as_deref(),
                            child_literal_defaults,
                        );
                        continue;
                    }
                }
            }

            let Some(fields) = input_fields(&self.shared.document, &def.ty) else {
                continue;
            };
            let Some(value) = row.get_mut(&def.name) else { continue };
            self.value(
                fields,
                value,
                raw,
                inner,
                nested_path.as_deref(),
                child_literal_defaults,
            );
        }
    }

    fn scope_write(&self, scope: Scope<'a>, def: &InputValueDef) -> bool {
        match scope {
            Scope::Operations(_) => true,
            Scope::Fields { model, .. } => model.is_some_and(|model| is_write(&self.shared.document, model, def)),
        }
    }

    fn missing_default_applies(&self, def: &InputValueDef, scope: Scope<'a>, root: bool) -> bool {
        let write = self.scope_write(scope, def);
        let implicit_model_container = self.is_implicit_model_container(scope, def);
        (root || (!write && !implicit_model_container))
            && (!self.plan.is_mutation() || !overrides_scopes(def) || is_comparison_or_spread(def))
    }

    fn supplied_output_name(
        &self,
        defs: &'a [InputValueDef],
        row: &Row,
        literal: &Literal<'_>,
        scope: Scope<'a>,
        name: &str,
    ) -> bool {
        for sibling in defs {
            if sibling.has_directive("drop") {
                continue;
            }
            let spread = sibling.has_directive("spread");
            if !spread && final_name(sibling) != name {
                continue;
            }
            let raw = literal(&sibling.name);
            let write = self.scope_write(scope, sibling);
            let inner = self.inner_scope(sibling, scope, write);
            if matches!(raw, Some(QueryValue::Variable(variable)) if self.missing.contains(variable)) {
                let Some(default) = sibling
                    .default
                    .as_ref()
                    .filter(|_| self.missing_default_applies(sibling, scope, false))
                else {
                    continue;
                };
                if !spread {
                    return true;
                }
                if let (Some(fields), Json::Object(default)) =
                    (input_fields(&self.shared.document, &sibling.ty), default.to_json())
                    && self.supplied_output_name(fields, &default, &|_| None, inner, name)
                {
                    return true;
                }
                continue;
            }
            let Some(value) = row.get(&sibling.name) else { continue };
            if !spread {
                return true;
            }
            let Some(fields) = input_fields(&self.shared.document, &sibling.ty) else {
                continue;
            };
            match (raw, value) {
                (Some(QueryValue::Object(input)), Json::Object(child)) => {
                    if self.supplied_output_name(fields, child, &|name| input.get(name), inner, name) {
                        return true;
                    }
                }
                (Some(QueryValue::Variable(_)) | None, Json::Object(child))
                    if self.supplied_output_name(fields, child, &|_| None, inner, name) =>
                {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn allows_literal_field_default(&self, path: Option<&[&str]>) -> bool {
        matches!(self.plan.resolver, Resolver::Create | Resolver::CreateMany)
            || (!self.plan.is_mutation() && (path.is_none_or(|path| path.is_empty()) || self.plan.coerce_spread))
    }

    fn is_implicit_model_container(&self, scope: Scope<'a>, def: &InputValueDef) -> bool {
        matches!(
            scope,
            Scope::Fields {
                model: Some(_),
                context: FieldContext::BulkInput
            }
        ) && def.ty.is_list()
            && self.shared.document.is_input(def.ty.base())
    }

    fn insert_default(
        &mut self,
        def: &'a InputValueDef,
        row: &mut Row,
        value: Json,
        inner: Scope<'a>,
        path: Option<&[&'a str]>,
        literal_defaults: bool,
    ) {
        if self.expanding.iter().any(|expanded| std::ptr::eq(*expanded, def)) {
            self.cyclic_default = Some(def);
            return;
        }
        self.expanding.push(def);
        row.insert(def.name.clone(), value);
        if let Some(fields) = input_fields(&self.shared.document, &def.ty)
            && let Some(value) = row.get_mut(&def.name)
        {
            self.value(fields, value, None, inner, path, literal_defaults);
        }
        self.expanding.pop();
        if self.cyclic_default.is_some_and(|cycle| std::ptr::eq(cycle, def)) {
            row.remove(&def.name);
            self.cyclic_default = None;
        }
    }

    fn value(
        &mut self,
        fields: &'a [InputValueDef],
        value: &mut Json,
        raw: Option<&QueryValue>,
        scope: Scope<'a>,
        path: Option<&[&'a str]>,
        literal_defaults: bool,
    ) {
        match (raw, value) {
            (Some(QueryValue::Object(input)), Json::Object(row)) => {
                self.row(fields, row, &|name| input.get(name), scope, path, literal_defaults);
            }
            // An omitted variable as a list item stays null. Only fields inside items can be left out.
            (Some(QueryValue::List(items)), Json::Array(values)) => {
                for (raw, value) in items.iter().zip(values) {
                    self.value(fields, value, Some(raw), scope, None, literal_defaults);
                }
            }
            // Variables and schema defaults contain JSON values rather than query literals. Existing row keys,
            // including explicit nulls, stay supplied. Absent fields can take their schema defaults.
            (Some(QueryValue::Variable(_)) | None, Json::Object(row)) => {
                self.row(fields, row, &|_| None, scope, path, literal_defaults);
            }
            (Some(QueryValue::Variable(_)) | None, Json::Array(values)) => {
                for value in values {
                    self.value(fields, value, None, scope, None, literal_defaults);
                }
            }
            _ => {}
        }
    }

    /// The scope of the fields inside an input of type `def`.
    fn inner_scope(&self, def: &InputValueDef, scope: Scope<'a>, write: bool) -> Scope<'a> {
        let (model, context) = match scope {
            Scope::Operations(related) => {
                return Scope::Fields {
                    model: related,
                    context: FieldContext::NestedWrite,
                };
            }
            Scope::Fields { model, context } => (model, context),
        };
        if context == FieldContext::BulkInput && def.ty.is_list() && self.shared.document.is_input(def.ty.base()) {
            return Scope::Fields {
                model,
                context: FieldContext::ModelFields,
            };
        }
        if def.has_directive("spread") || def.has_directive("nest") {
            return scope;
        }
        if !write {
            return match context {
                FieldContext::BulkInput => scope,
                FieldContext::NestedWrite => Scope::Fields { model: None, context },
                _ => Scope::Fields {
                    model: None,
                    context: FieldContext::Plain,
                },
            };
        }
        let explicit = def
            .directives()
            .iter()
            .find(|directive| ARG_RESOLVERS.contains(&directive.name.as_str()));
        let relation = explicit
            .and_then(|directive| directive.string("relation"))
            .unwrap_or_else(|| final_name(def));
        let related = model
            .and_then(|model| self.shared.relation(model, relation))
            .map(|relation| relation.related_type.as_str());
        if explicit.is_some() {
            Scope::Fields {
                model: related,
                context: FieldContext::NestedWrite,
            }
        } else {
            Scope::Operations(related)
        }
    }
}
