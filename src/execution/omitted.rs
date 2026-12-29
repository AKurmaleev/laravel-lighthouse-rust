//! Missing input fields in arguments that are written or handed to a resolver.
//!
//! Variables omitted by the request arrive as `null`. Fields absent from an input value remain absent. In both cases,
//! the argument or field's schema default applies when this resolver path allows it.

use std::collections::{HashMap, HashSet};

use serde_json::Value as Json;

use super::args::{final_name, input_fields, is_comparison_or_spread, overrides_scopes, owns_nested_defaults};
use super::nested::{ARG_RESOLVERS, is_write};
use super::plan::{FieldPlan, Resolver};
use super::resolve::Shared;
use crate::datasource::Row;
use crate::engine::{Name, QueryValue};
use crate::schema::{HasDirectives, InputValueDef};

/// Input fields to default, grouped by the path of their enclosing spread arguments. The flag tells whether an omitted
/// variable supplies the field.
pub(super) type SpreadFields<'a> = HashMap<Vec<&'a str>, HashMap<&'a str, bool>>;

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

/// Root spreads compete with arguments. Within an ordinary object, only its own spread fields
/// share output names. Each list item starts a new object.
enum Output<'a, 'r> {
    Arguments(Vec<&'a str>),
    Object,
    Shared(&'r mut HashSet<&'a str>),
}

impl<'a> Output<'a, '_> {
    fn claim(&mut self, def: &'a InputValueDef) -> bool {
        match self {
            Self::Shared(names) if !def.has_directive("spread") && !def.has_directive("drop") => {
                names.insert(final_name(def))
            }
            _ => true,
        }
    }

    fn child(&mut self, def: &'a InputValueDef) -> Output<'a, '_> {
        if !def.has_directive("spread") {
            return Output::Object;
        }
        match self {
            Self::Arguments(path) => {
                let mut path = path.clone();
                path.push(&def.name);
                Output::Arguments(path)
            }
            Self::Shared(names) if !def.has_directive("drop") => Output::Shared(names),
            _ => Output::Object,
        }
    }
}

/// Apply defaults for missing fields and omitted variables. Defaults inside `@spread` inputs are returned for argument
/// merging because they compete with other arguments of the same name.
pub(super) fn apply<'a>(
    shared: &'a Shared,
    plan: &'a FieldPlan,
    args: &mut Row,
    argument: &Literal<'_>,
    missing: &HashSet<Name>,
) -> SpreadFields<'a> {
    let mut walk = Walk {
        shared,
        plan,
        missing,
        spread_fields: SpreadFields::new(),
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
        Output::Arguments(Vec::new()),
        true,
    );
    walk.spread_fields
}

struct Walk<'a, 'm> {
    shared: &'a Shared,
    plan: &'a FieldPlan,
    missing: &'m HashSet<Name>,
    spread_fields: SpreadFields<'a>,
    expanding: Vec<&'a InputValueDef>,
    cyclic_default: Option<&'a InputValueDef>,
}

impl<'a> Walk<'a, '_> {
    fn row(
        &mut self,
        defs: &'a [InputValueDef],
        row: &mut Row,
        literal: &Literal<'_>,
        scope: Scope<'a>,
        output: Output<'a, '_>,
        literal_defaults: bool,
    ) {
        let root = matches!(&output, Output::Arguments(path) if path.is_empty());
        let fill = literal_defaults
            && !root
            && self.allows_literal_field_default(&output)
            && !matches!(
                scope,
                Scope::Fields {
                    context: FieldContext::NestedWrite,
                    ..
                }
            );
        let mut names = HashSet::new();
        let mut output = if matches!(output, Output::Object)
            && (fill || !self.missing.is_empty())
            && defs
                .iter()
                .any(|def| def.has_directive("spread") || def.has_directive("rename"))
        {
            self.reserve_names(defs, row, literal, &mut names, false);
            Output::Shared(&mut names)
        } else {
            output
        };
        let mut defaults = HashMap::new();
        for def in defs {
            let raw = literal(&def.name);
            // These directives own nested defaults. Continue walking so omitted-variable defaults retain their rules.
            let child_literal_defaults =
                literal_defaults && !(root && self.plan.is_mutation() && raw.is_none()) && !owns_nested_defaults(def);
            let write = self.scope_write(scope, def);
            let inner = self.inner_scope(def, scope, write);
            if !self.expanding.is_empty() && (write || overrides_scopes(def)) {
                row.remove(&def.name);
                continue;
            }
            let missing = matches!(raw, Some(QueryValue::Variable(name)) if self.missing.contains(name));
            if missing {
                row.remove(&def.name);
            }
            if missing || (fill && raw.is_none() && !row.contains_key(&def.name)) {
                let Some(default) = &def.default else { continue };
                if !self.default_applies(def, scope, root, missing) {
                    continue;
                }
                if !root && matches!(output, Output::Arguments(_)) {
                    if !self.plan.coerce_spread {
                        defaults.insert(def.name.as_str(), missing);
                    }
                    continue;
                }
                if root && self.plan.is_mutation() {
                    row.insert(def.name.clone(), default.to_json());
                    continue;
                }
                // Fill fields inside a supplied spread object, but do not manufacture the object.
                if (!missing && def.has_directive("spread")) || !output.claim(def) {
                    continue;
                }
                self.insert_default(
                    def,
                    row,
                    default.to_json(),
                    inner,
                    output.child(def),
                    child_literal_defaults,
                );
                continue;
            }

            let Some(fields) = input_fields(&self.shared.document, &def.ty) else {
                continue;
            };
            let Some(value) = row.get_mut(&def.name) else { continue };
            self.value(fields, value, raw, inner, output.child(def), child_literal_defaults);
        }
        if let Output::Arguments(path) = output
            && !defaults.is_empty()
        {
            self.spread_fields.insert(path, defaults);
        }
    }

    fn scope_write(&self, scope: Scope<'a>, def: &InputValueDef) -> bool {
        match scope {
            Scope::Operations(_) => true,
            Scope::Fields { model, .. } => model.is_some_and(|model| is_write(&self.shared.document, model, def)),
        }
    }

    /// An input default must never start a nested write or lift a scope on a write. The rows of a bulk write take
    /// their default only from an omitted variable.
    fn default_applies(&self, def: &InputValueDef, scope: Scope<'a>, root: bool, missing: bool) -> bool {
        let write = self.scope_write(scope, def);
        let implicit_model_container = !missing && self.is_implicit_model_container(scope, def);
        (root || (!write && !implicit_model_container))
            && (!self.plan.is_mutation() || !overrides_scopes(def) || is_comparison_or_spread(def))
    }

    /// Reserve sent values (including null) once per object. When an omitted variable restores a
    /// spread object, its contents can only occupy names that are still free.
    fn reserve_names(
        &self,
        defs: &'a [InputValueDef],
        row: &mut Row,
        literal: &Literal<'_>,
        names: &mut HashSet<&'a str>,
        restored: bool,
    ) {
        for sibling in defs {
            let raw = literal(&sibling.name);
            if sibling.has_directive("drop")
                || matches!(raw, Some(QueryValue::Variable(variable)) if self.missing.contains(variable))
            {
                continue;
            }
            let Some(value) = row.get_mut(&sibling.name) else {
                continue;
            };
            if !sibling.has_directive("spread") {
                if !names.insert(final_name(sibling)) && restored {
                    row.remove(&sibling.name);
                }
                continue;
            }
            if let Json::Object(child) = value
                && let Some(fields) = input_fields(&self.shared.document, &sibling.ty)
            {
                let field = |name: &str| match raw {
                    Some(QueryValue::Object(input)) => input.get(name),
                    _ => None,
                };
                self.reserve_names(fields, child, &field, names, restored);
            }
        }
    }

    fn allows_literal_field_default(&self, output: &Output<'_, '_>) -> bool {
        matches!(self.plan.resolver, Resolver::Create | Resolver::CreateMany)
            || (!self.plan.is_mutation() && (!matches!(output, Output::Arguments(_)) || self.plan.coerce_spread))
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
        mut output: Output<'a, '_>,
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
            if let Output::Shared(names) = &mut output
                && let Json::Object(child) = value
            {
                self.reserve_names(fields, child, &|_| None, names, true);
            }
            self.value(fields, value, None, inner, output, literal_defaults);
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
        output: Output<'a, '_>,
        literal_defaults: bool,
    ) {
        match (raw, value) {
            (Some(QueryValue::Object(input)), Json::Object(row)) => {
                self.row(fields, row, &|name| input.get(name), scope, output, literal_defaults);
            }
            // An omitted variable as a list item stays null. Only fields inside items can be left out.
            (Some(QueryValue::List(items)), Json::Array(values)) => {
                for (raw, value) in items.iter().zip(values) {
                    self.value(fields, value, Some(raw), scope, Output::Object, literal_defaults);
                }
            }
            // Variables and schema defaults contain JSON values rather than query literals. Existing row keys,
            // including explicit nulls, stay supplied. Absent fields can take their schema defaults.
            (Some(QueryValue::Variable(_)) | None, Json::Object(row)) => {
                self.row(fields, row, &|_| None, scope, output, literal_defaults);
            }
            (Some(QueryValue::Variable(_)) | None, Json::Array(values)) => {
                for value in values {
                    self.value(fields, value, None, scope, Output::Object, literal_defaults);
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
