//! Typed scalar leaves and omitted input defaults before the business pipeline.

use std::collections::HashSet;

use async_graphql::dynamic::ObjectAccessor;
use async_graphql::{Name, Value};
use indexmap::IndexMap;
use serde_json::Value as Json;

use super::plan::{FieldPlan, Resolver};
use super::resolve::Shared;
use crate::datasource::Row;
use crate::error::{Error, Result};
use crate::registry::Lighthouse;
use crate::schema::{Document, HasDirectives, InputValueDef, Kind, Ty};

type Values = IndexMap<Name, Value>;

// Provenance is request-local and structural, never inferred from value equality.
// Default propagates through explicit leaves of a restored constant as well.
enum Origin {
    Default,
    Object(IndexMap<Name, Origin>),
    List(Vec<Option<Origin>>),
}

impl Origin {
    fn field(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Default => Some(self),
            Self::Object(fields) => fields.get(name),
            Self::List(_) => None,
        }
    }

    fn item(&self, index: usize) -> Option<&Self> {
        match self {
            Self::Default => Some(self),
            Self::List(items) => items.get(index).and_then(Option::as_ref),
            Self::Object(_) => Some(self),
        }
    }
}

pub(super) struct Arguments {
    values: Values,
    origins: Origin,
}

pub(super) fn needed(document: &Document, lighthouse: &Lighthouse, defs: &[InputValueDef]) -> bool {
    let mut pending: Vec<_> = defs.iter().collect();
    let mut visited = HashSet::new();
    while let Some(def) = pending.pop() {
        let name = def.ty.base();
        if lighthouse.codec_for(document, name).is_some() {
            return true;
        }
        if visited.insert(name)
            && let Some(Kind::Input { fields }) = document.get(name).map(|def| &def.kind)
        {
            if fields.iter().any(|field| field.default.is_some()) {
                return true;
            }
            pending.extend(fields);
        }
    }
    false
}

// Retain engine Value kinds while honoring omissions already selected by the
// native model-filter path. Never recreate an enum from a JSON string.
fn align(value: &mut Value, retained: &Json, document: &Document, def: &InputValueDef) -> Option<Origin> {
    if value == &Value::Null && !retained.is_null() {
        if let Some(default) = &def.default {
            *value = default.clone();
            return Some(Origin::Default);
        }
        return None;
    }
    align_value(value, retained, document, &def.ty)
}

fn align_value(value: &mut Value, retained: &Json, document: &Document, ty: &Ty) -> Option<Origin> {
    match (value, retained) {
        (Value::Object(values), Json::Object(row)) => {
            let Some(Kind::Input { fields }) = document.get(ty.base()).map(|def| &def.kind) else {
                return None;
            };
            let mut origins = IndexMap::new();
            values.retain(|name, value| {
                let Some(retained) = row.get(name.as_str()) else {
                    return false;
                };
                if let Some(def) = fields.iter().find(|def| def.name == name.as_str())
                    && let Some(origin) = align(value, retained, document, def)
                {
                    origins.insert(name.clone(), origin);
                }
                true
            });
            (!origins.is_empty()).then_some(Origin::Object(origins))
        }
        (Value::List(values), Json::Array(items)) => {
            let item = ty.item()?;
            let origins: Vec<_> = values
                .iter_mut()
                .zip(items)
                .map(|(value, retained)| align_value(value, retained, document, item))
                .collect();
            origins.iter().any(Option::is_some).then_some(Origin::List(origins))
        }
        _ => None,
    }
}

fn supplied(literal: Option<&async_graphql_value::Value>, value: &mut Value, missing: &HashSet<Name>) -> bool {
    use async_graphql_value::Value as Literal;
    match (literal, value) {
        (Some(Literal::Variable(name)), Value::Null) => return !missing.contains(name),
        (Some(Literal::Object(fields)), Value::Object(values)) => {
            values.retain(|name, value| supplied(fields.get(name.as_str()), value, missing));
        }
        (Some(Literal::List(fields)), Value::List(values)) => {
            for (literal, value) in fields.iter().zip(values) {
                // A missing variable in a list remains null; never shift item indices.
                supplied(Some(literal), value, missing);
            }
        }
        _ => {}
    }
    true
}

/// Pure omission normalization; no application callback runs before guards.
pub(super) fn arguments(
    ctx: &async_graphql::Context<'_>,
    raw: &ObjectAccessor<'_>,
    retained: &Row,
    plan: &FieldPlan,
    document: &Document,
) -> Arguments {
    let mut values = raw.as_index_map().clone();
    let mut origins = IndexMap::new();
    values.retain(|name, value| {
        let Some(json) = retained.get(name.as_str()) else {
            return false;
        };
        if let Some(def) = plan.field.args.iter().find(|def| def.name == name.as_str()) {
            let origin = if ctx.item.node.get_argument(&def.name).is_none() && def.default.is_some() {
                Some(Origin::Default)
            } else {
                align(value, json, document, def)
            };
            if let Some(origin) = origin {
                origins.insert(name.clone(), origin);
            }
        }
        true
    });
    if let Some(missing) = ctx.data_opt::<super::analysis::MissingVariables>() {
        let model_read = !plan.is_mutation() && !matches!(plan.resolver, Resolver::Custom(_));
        for def in &plan.field.args {
            let literal = ctx.item.node.get_argument(&def.name).map(|value| &value.node);
            let missing_argument =
                matches!(literal, Some(async_graphql_value::Value::Variable(name)) if missing.0.contains(name));
            let omitted = values
                .get_mut(def.name.as_str())
                .is_some_and(|value| !supplied(literal, value, &missing.0));
            if omitted || (missing_argument && !values.contains_key(def.name.as_str())) {
                values.shift_remove(def.name.as_str());
                origins.shift_remove(def.name.as_str());
                let allow_scope = !super::args::overrides_scopes(def)
                    || super::args::is_comparison_or_spread(def)
                    || (model_read && def.has_directive("trashed") && !def.has_directive("withoutGlobalScopes"));
                let allow_spread = model_read || !def.has_directive("spread");
                let allow_write = !plan.is_mutation() || !super::nested::is_write(document, &plan.model_type, def);
                if allow_scope
                    && allow_spread
                    && allow_write
                    && let Some(default) = &def.default
                {
                    values.insert(Name::new(&def.name), default.clone());
                    origins.insert(Name::new(&def.name), Origin::Default);
                }
            }
        }
    }
    Arguments {
        values,
        origins: Origin::Object(origins),
    }
}

#[derive(Clone, Copy)]
enum InputContext<'a> {
    Model(&'a str),
    Bulk(&'a str),
    Operations(&'a str),
    Links,
}

impl InputContext<'_> {
    fn protects(self, document: &Document, def: &InputValueDef) -> bool {
        match self {
            Self::Model(model) | Self::Bulk(model) => super::nested::is_write(document, model, def),
            // An implicit relation envelope contains operations, not model attributes.
            Self::Operations(_) => matches!(
                def.name.as_str(),
                "create" | "update" | "upsert" | "delete" | "connect" | "disconnect" | "sync" | "syncWithoutDetaching"
            ),
            Self::Links => matches!(def.name.as_str(), "connect" | "disconnect" | "delete"),
        }
    }
}

#[derive(Clone, Copy)]
struct InputLocation<'a> {
    origin: Option<&'a Origin>,
    retained: Option<&'a Json>,
    spread: bool,
}

pub(super) fn coerce(shared: &Shared, plan: &FieldPlan, arguments: &Arguments, retained: Row) -> Result<Row> {
    let retained = Json::Object(retained);
    let context = if matches!(
        plan.resolver,
        Resolver::CreateMany | Resolver::UpdateMany | Resolver::UpsertMany(_)
    ) {
        Some(InputContext::Bulk(plan.model_type.as_str()))
    } else {
        (plan.is_mutation() && !matches!(plan.resolver, Resolver::Custom(_)))
            .then_some(InputContext::Model(plan.model_type.as_str()))
    };
    Coercer {
        shared,
        expanding: Vec::new(),
        filter_defaults: plan.has_where_key,
        preserve_write_omissions: plan.is_mutation()
            && !plan.has_where_key
            && super::args::has_where_key(&shared.document, &plan.field.args, None),
    }
    .row(
        &plan.field.args,
        &arguments.values,
        context,
        InputLocation {
            origin: Some(&arguments.origins),
            retained: Some(&retained),
            spread: false,
        },
        None,
        true,
    )
}

struct Coercer<'a> {
    shared: &'a Shared,
    expanding: Vec<&'a InputValueDef>,
    filter_defaults: bool,
    preserve_write_omissions: bool,
}

impl<'a> Coercer<'a> {
    fn child_context(&self, context: Option<InputContext<'a>>, def: &InputValueDef) -> Option<InputContext<'a>> {
        let context = context?;
        let model = match context {
            InputContext::Operations(model) => return Some(InputContext::Model(model)),
            InputContext::Links => return None,
            InputContext::Model(model) | InputContext::Bulk(model) => model,
        };
        if def.has_directive("spread") || def.has_directive("nest") {
            return Some(InputContext::Model(model));
        }
        let explicit = def
            .directives()
            .iter()
            .find(|directive| matches!(directive.name.as_str(), "create" | "update" | "upsert" | "delete"));
        let name = def
            .directive("rename")
            .and_then(|directive| directive.string("attribute"))
            .unwrap_or(&def.name);
        let relation_name = explicit
            .and_then(|directive| directive.string("relation"))
            .unwrap_or(name);
        if let Some(relation) = self.shared.relation(model, relation_name) {
            return Some(if explicit.is_some() {
                InputContext::Model(&relation.related_type)
            } else {
                InputContext::Operations(&relation.related_type)
            });
        }
        if self
            .shared
            .document
            .get(model)
            .and_then(|ty| ty.field(relation_name))
            .is_some_and(|field| field.has_directive("morphTo"))
        {
            return Some(InputContext::Links);
        }
        matches!(context, InputContext::Bulk(_)).then_some(InputContext::Model(model))
    }

    fn row(
        &mut self,
        defs: &'a [InputValueDef],
        values: &Values,
        context: Option<InputContext<'a>>,
        location: InputLocation<'_>,
        input_type: Option<&str>,
        wrap: bool,
    ) -> Result<Row> {
        let defaults = input_type.is_some();
        // Existing key-filter coercion already materialized these defaults. Other paths
        // must not acquire a synthetic orphan operator merely by traversing typed inputs.
        let columnless_condition = !self.filter_defaults
            && input_type.is_some_and(|name| self.shared.condition_inputs.contains(name))
            && !values.get("column").is_some_and(|value| value != &Value::Null);
        let mut row = Row::new();
        let default_origin = Origin::Default;
        for def in defs {
            let materialized = location.origin.and_then(|origin| origin.field(&def.name));
            let retained = location
                .retained
                .and_then(Json::as_object)
                .and_then(|row| row.get(&def.name));
            let protected = super::args::overrides_scopes(def)
                || context.is_some_and(|context| context.protects(&self.shared.document, def));
            let (value, materialized, added) = if let Some(value) = values.get(def.name.as_str()) {
                if protected && matches!(materialized, Some(Origin::Default)) && (defaults || context.is_some()) {
                    continue;
                }
                (value, materialized, false)
            } else {
                // Authorization-only @whereKey writes do not use recursive filter
                // coercion. Typed traversal must not enlarge their model write set.
                if !defaults
                    || protected
                    || (self.preserve_write_omissions && context.is_some())
                    // Spread defaults use the native query namespace and precedence;
                    // typed traversal must not create additional spread arguments.
                    || (location.spread && !self.filter_defaults && context.is_none() && retained.is_none())
                    || (columnless_condition && def.name == "operator")
                {
                    continue;
                }
                let Some(default) = &def.default else { continue };
                if self.expanding.contains(&def) {
                    return Err(Error::internal("Cyclic input field default."));
                }
                (default, Some(&default_origin), true)
            };
            if matches!(materialized, Some(Origin::Default))
                && !crate::schema::directives::valid_constant(&self.shared.document, &def.ty, value)
            {
                return Err(Error::client("Invalid input field default."));
            }
            let wrap = wrap
                && def
                    .directive("whereConditions")
                    .is_none_or(|directive| super::args::where_handler(directive.args.get("handler")).is_none());
            let child = self.child_context(context, def);
            if added {
                self.expanding.push(def);
            }
            let result = self.value(
                &def.ty,
                value,
                child,
                InputLocation {
                    origin: materialized,
                    retained,
                    spread: def.has_directive("spread"),
                },
                wrap,
            );
            if added {
                self.expanding.pop();
            }
            row.insert(def.name.clone(), result?);
        }
        // Preserve values injected by the native omission path without inventing types.
        for (name, value) in values {
            if !defs.iter().any(|def| def.name == name.as_str()) {
                row.insert(name.to_string(), super::value::to_json(value.clone()));
            }
        }
        Ok(row)
    }

    fn value(
        &mut self,
        ty: &'a Ty,
        value: &Value,
        context: Option<InputContext<'a>>,
        location: InputLocation<'_>,
        wrap: bool,
    ) -> Result<Json> {
        if value == &Value::Null {
            return Ok(Json::Null);
        }
        match ty.nullable() {
            Ty::List(item) => match value {
                Value::List(values) => values
                    .iter()
                    .enumerate()
                    .map(|(index, value)| {
                        self.value(
                            item,
                            value,
                            context,
                            InputLocation {
                                origin: location.origin.and_then(|origin| origin.item(index)),
                                retained: location
                                    .retained
                                    .and_then(Json::as_array)
                                    .and_then(|items| items.get(index)),
                                spread: location.spread,
                            },
                            wrap,
                        )
                    })
                    .collect::<Result<Vec<_>>>()
                    .map(Json::Array),
                value => {
                    let value = self.value(item, value, context, location, wrap)?;
                    Ok(if wrap { Json::Array(vec![value]) } else { value })
                }
            },
            Ty::Named(name) => {
                if let Some(codec) = self.shared.lighthouse.codec_for(&self.shared.document, name) {
                    // Non-null constrains the wire value. A codec's domain JSON is opaque,
                    // including a successful Json::Null; it is not validated as wire input.
                    return (codec.parse)(value);
                }
                if let Some(Kind::Input { fields }) = self.shared.document.get(name).map(|def| &def.kind)
                    && let Value::Object(values) = value
                {
                    return self
                        .row(fields, values, context, location, Some(name), wrap)
                        .map(Json::Object);
                }
                if matches!(location.origin, Some(Origin::Default)) {
                    self.validate_leaf(name, value)?;
                }
                Ok(super::value::to_json(value.clone()))
            }
            Ty::NonNull(_) => Err(Error::internal("Unexpected nested non-null input type.")),
        }
    }

    fn validate_leaf(&self, name: &str, value: &Value) -> Result<()> {
        let Some(def) = self.shared.document.get(name) else {
            return Ok(());
        };
        if !matches!(def.kind, Kind::Scalar) {
            return Ok(());
        }
        let valid = if let Some(kind) = super::value::date_scalar(&self.shared.document, name) {
            super::value::valid_date_input(kind, value)
        } else {
            self.shared
                .lighthouse
                .scalar_predicate(def)
                .is_none_or(|predicate| predicate(&super::value::to_json(value.clone())))
        };
        if valid {
            Ok(())
        } else {
            Err(Error::client(format!("Invalid default value for scalar [{name}].")))
        }
    }
}
