//! Omitted variables in the arguments that are written or handed to a resolver.
//!
//! The engine turns a variable that the request leaves out into `null`. The specification leaves out the argument
//! or input field that uses it, so that its own default applies.

use std::collections::HashSet;

use serde_json::Value as Json;

use super::args::{final_name, input_fields, is_comparison_or_spread, overrides_scopes};
use super::nested::{ARG_RESOLVERS, is_write};
use super::plan::{FieldPlan, Resolver};
use super::resolve::Shared;
use crate::datasource::Row;
use crate::engine::{Name, QueryValue};
use crate::schema::{HasDirectives, InputValueDef};

/// A field inside `@spread` inputs whose default applies, with the names of those inputs.
pub(super) type SpreadField<'a> = (Vec<&'a str>, &'a InputValueDef);

type Literal<'q> = dyn Fn(&str) -> Option<&'q QueryValue> + 'q;

/// What the fields of an input describe.
#[derive(Clone, Copy)]
enum Scope<'a> {
    /// The columns and relations of a model type, or plain data.
    Fields(Option<&'a str>),
    /// The operations on a relation, and its model type.
    Operations(Option<&'a str>),
}

/// Leave out what an omitted variable supplies and apply the schema default. The defaults of fields inside `@spread`
/// inputs are returned instead, because they compete with other arguments of the same name.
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
    };
    let model = plan.is_mutation().then_some(plan.model_type.as_str());
    walk.row(&plan.field.args, args, argument, Scope::Fields(model), Some(&[]), true);
    walk.spread_fields
}

struct Walk<'a, 'm> {
    shared: &'a Shared,
    plan: &'a FieldPlan,
    missing: &'m HashSet<Name>,
    spread_fields: Vec<SpreadField<'a>>,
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
        root: bool,
    ) {
        for def in defs {
            let Some(raw) = literal(&def.name) else { continue };
            let write = match scope {
                Scope::Operations(_) => true,
                Scope::Fields(model) => model.is_some_and(|model| is_write(&self.shared.document, model, def)),
            };
            if matches!(raw, QueryValue::Variable(name) if self.missing.contains(name)) {
                // The default of an input field must not start a nested write, and no default may lift a scope
                // from a write.
                let applies = (root || !write)
                    && (!self.plan.is_mutation() || !overrides_scopes(def) || is_comparison_or_spread(def));
                match (def.default.as_ref().filter(|_| applies), path) {
                    (Some(_), Some(path)) if !path.is_empty() => {
                        row.remove(&def.name);
                        self.spread_fields.push((path.to_vec(), def));
                    }
                    (Some(default), _) => {
                        row.insert(def.name.clone(), default.to_json());
                    }
                    (None, _) => {
                        row.remove(&def.name);
                    }
                }
                continue;
            }
            let Some(fields) = input_fields(&self.shared.document, &def.ty) else {
                continue;
            };
            let Some(value) = row.get_mut(&def.name) else { continue };
            let inner = self.inner_scope(def, scope, write, root);
            let path = path.filter(|_| def.has_directive("spread")).map(|path| {
                let mut path = path.to_vec();
                path.push(&def.name);
                path
            });
            self.value(fields, value, raw, inner, path.as_deref());
        }
    }

    fn value(
        &mut self,
        fields: &'a [InputValueDef],
        value: &mut Json,
        raw: &QueryValue,
        scope: Scope<'a>,
        path: Option<&[&'a str]>,
    ) {
        match (raw, value) {
            (QueryValue::Object(input), Json::Object(row)) => {
                self.row(fields, row, &|name| input.get(name), scope, path, false);
            }
            // An omitted variable as a list item stays null. Only fields inside items can be left out.
            (QueryValue::List(items), Json::Array(values)) => {
                for (raw, value) in items.iter().zip(values) {
                    self.value(fields, value, raw, scope, None);
                }
            }
            _ => {}
        }
    }

    /// The scope of the fields inside an input of type `def`.
    fn inner_scope(&self, def: &InputValueDef, scope: Scope<'a>, write: bool, root: bool) -> Scope<'a> {
        let model = match scope {
            Scope::Operations(related) => return Scope::Fields(related),
            Scope::Fields(model) => model,
        };
        if def.has_directive("spread") || def.has_directive("nest") {
            return scope;
        }
        if !write {
            // Each item of a bulk write holds the attributes of one model.
            let bulk = matches!(
                self.plan.resolver,
                Resolver::CreateMany | Resolver::UpdateMany | Resolver::UpsertMany(_)
            );
            return Scope::Fields(model.filter(|_| root && bulk));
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
            Scope::Fields(related)
        } else {
            Scope::Operations(related)
        }
    }
}
