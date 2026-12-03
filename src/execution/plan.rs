//! Planning each field once, when the schema is built: which resolver runs, against which model, guarded how.

use serde_json::Value as Json;

use super::args::{has_builder_args, like_condition, parse_rules, where_condition};
use super::value::to_json;
use crate::error::SchemaError;
use crate::naming::{singular, snake, table_for};
use crate::query::{Aggregate, Condition, Order};
use crate::registry::{Lighthouse, ResolverFn};
use crate::schema::{Directive, Document, FieldDef, HasDirectives, InputValueDef, Pagination, TypeDef};

/// The model a type maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelRef {
    /// The model (class) name, such as `User`.
    pub(crate) name: String,
    /// The table.
    pub(crate) table: String,
    /// The key column.
    pub(crate) key: String,
}

fn class_basename(class: &str) -> &str {
    class.rsplit(['\\', '/', ':']).next().unwrap_or(class)
}

pub(crate) fn model_by_class(lighthouse: &Lighthouse, class: &str) -> ModelRef {
    let base = class_basename(class);
    let info = lighthouse.models.get(class).or_else(|| lighthouse.models.get(base));

    ModelRef {
        name: base.to_owned(),
        table: info.map_or_else(|| table_for(base), |info| info.table.clone()),
        key: info.map_or_else(|| "id".to_owned(), |info| info.key.clone()),
    }
}

pub(crate) fn model_for_type(document: &Document, lighthouse: &Lighthouse, type_name: &str) -> ModelRef {
    let directive = document.get(type_name).and_then(|ty| ty.directive("model"));
    let class = directive
        .and_then(|directive| directive.string("class"))
        .unwrap_or(type_name);
    let mut model = model_by_class(lighthouse, class);

    if let Some(table) = directive.and_then(|directive| directive.string("table")) {
        table.clone_into(&mut model.table);
    }

    model
}

/// The kinds of relation directives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelationKind {
    BelongsTo,
    HasOne,
    HasMany,
    BelongsToMany,
}

/// The pivot table of a many-to-many relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pivot {
    pub(crate) table: String,
    /// The pivot column that holds the parent's key.
    pub(crate) foreign_pivot_key: String,
    /// The pivot column that holds the related key.
    pub(crate) related_pivot_key: String,
}

/// How a relation field finds its rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Relation {
    pub(crate) kind: RelationKind,
    pub(crate) related: ModelRef,
    /// The parent column whose value identifies the related rows.
    pub(crate) parent_key: String,
    /// The related column matched against the parent value (unused with a pivot, where it is the related key).
    pub(crate) foreign: String,
    pub(crate) pivot: Option<Pivot>,
}

/// What resolves a field.
#[derive(Clone)]
pub(crate) enum Resolver {
    Attribute(String),
    Method(String),
    Custom(ResolverFn),
    All,
    Find,
    First,
    Paginate(Pagination),
    Count {
        relation: Option<Relation>,
        column: String,
        distinct: bool,
    },
    Aggregate {
        relation: Option<Relation>,
        column: String,
        function: Aggregate,
    },
    Relation(Relation, Option<Pagination>),
    Create,
    CreateMany,
    Update,
    UpdateMany,
    Upsert(Vec<String>),
    UpsertMany(Vec<String>),
    Delete,
    Auth,
}

/// Everything a field needs at run time.
#[derive(Clone)]
pub(crate) struct FieldPlan {
    pub(crate) parent: String,
    pub(crate) field: FieldDef,
    pub(crate) resolver: Resolver,
    /// The model that query and mutation resolvers work on.
    pub(crate) model: ModelRef,
    pub(crate) guards: Option<Vec<String>>,
    pub(crate) cans: Vec<Directive>,
    pub(crate) throttle: Option<Directive>,
    pub(crate) injects: Vec<(String, String)>,
    pub(crate) trim: bool,
    pub(crate) empty_to_null: bool,
    pub(crate) field_conditions: Vec<Condition>,
    pub(crate) field_orders: Vec<Order>,
    pub(crate) scopes: Vec<String>,
    pub(crate) builder: Option<String>,
    pub(crate) has_rules: bool,
    pub(crate) has_hash: bool,
}

impl FieldPlan {
    pub(crate) fn reference(&self) -> String {
        format!("{}.{}", self.parent, self.field.name)
    }
}

fn error(ty: &TypeDef, field: &FieldDef, message: impl std::fmt::Display) -> SchemaError {
    SchemaError::definition(format!("[{}.{}]: {message}", ty.name, field.name))
}

fn relation(
    document: &Document,
    lighthouse: &Lighthouse,
    parent: &TypeDef,
    field: &FieldDef,
    directive: &Directive,
    kind: RelationKind,
    related_type: &str,
) -> Relation {
    let parent_model = model_for_type(document, lighthouse, &parent.name);
    let related = model_for_type(document, lighthouse, related_type);
    let relation_name = directive.string("relation").unwrap_or(&field.name);
    let parent_snake = snake(&parent_model.name);

    match kind {
        RelationKind::BelongsTo => Relation {
            kind,
            parent_key: directive
                .string("foreignKey")
                .map_or_else(|| format!("{}_id", snake(relation_name)), str::to_owned),
            foreign: directive
                .string("ownerKey")
                .map_or_else(|| related.key.clone(), str::to_owned),
            related,
            pivot: None,
        },
        RelationKind::HasOne | RelationKind::HasMany => Relation {
            kind,
            parent_key: directive
                .string("localKey")
                .map_or_else(|| parent_model.key.clone(), str::to_owned),
            foreign: directive
                .string("foreignKey")
                .map_or_else(|| format!("{parent_snake}_id"), str::to_owned),
            related,
            pivot: None,
        },
        RelationKind::BelongsToMany => {
            let related_snake = snake(&related.name);
            let mut names = [singular(&parent_snake), singular(&related_snake)];
            names.sort();

            Relation {
                kind,
                parent_key: directive
                    .string("parentKey")
                    .map_or_else(|| parent_model.key.clone(), str::to_owned),
                foreign: directive
                    .string("relatedKey")
                    .map_or_else(|| related.key.clone(), str::to_owned),
                pivot: Some(Pivot {
                    table: directive.string("table").map_or_else(|| names.join("_"), str::to_owned),
                    foreign_pivot_key: directive
                        .string("foreignPivotKey")
                        .map_or_else(|| format!("{parent_snake}_id"), str::to_owned),
                    related_pivot_key: directive
                        .string("relatedPivotKey")
                        .map_or_else(|| format!("{related_snake}_id"), str::to_owned),
                }),
                related,
            }
        }
    }
}

fn check_args(
    document: &Document,
    lighthouse: &Lighthouse,
    model: &ModelRef,
    defs: &[InputValueDef],
    place: &str,
    depth: usize,
) -> Result<(bool, bool), SchemaError> {
    let mut rules = false;
    let mut hash = false;

    if depth > 16 {
        return Ok((rules, hash));
    }

    for def in defs {
        let sets = parse_rules(def)
            .map_err(|message| SchemaError::definition(format!("{place}({}:): {message}", def.name)))?;
        rules |= !sets.is_empty();
        hash |= def.has_directive("hash");

        for directive in def.directives_named("scope") {
            let name = directive.string("name").unwrap_or(&def.name);
            if !lighthouse.scopes.contains_key(&(model.name.clone(), name.to_owned())) {
                return Err(SchemaError::definition(format!(
                    "{place}({}:): no scope [{name}] is registered for the model [{}].",
                    def.name, model.name
                )));
            }
        }

        if def.has_directive("search") && !lighthouse.searches.contains_key(&model.name) {
            return Err(SchemaError::definition(format!(
                "{place}({}:): @search needs a search registered for the model [{}].",
                def.name, model.name
            )));
        }

        if let Some(directive) = def.directive("where")
            && let Some(operator) = directive.string("operator")
            && crate::query::Operator::parse(operator).is_none()
        {
            return Err(SchemaError::definition(format!(
                "{place}({}:): the @where operator [{operator}] is not supported.",
                def.name
            )));
        }

        if let Some(ty) = document.get(def.ty.base())
            && let crate::schema::Kind::Input { fields } = &ty.kind
        {
            let (nested_rules, nested_hash) = check_args(document, lighthouse, model, fields, place, depth + 1)?;
            rules |= nested_rules;
            hash |= nested_hash;
        }
    }

    Ok((rules, hash))
}

/// Plan a field of an object type.
pub(crate) fn plan_field(
    document: &Document,
    lighthouse: &Lighthouse,
    ty: &TypeDef,
    field: &FieldDef,
) -> Result<FieldPlan, SchemaError> {
    let pagination = document.paginated.get(&(ty.name.clone(), field.name.clone())).cloned();
    let return_type = pagination
        .as_ref()
        .map_or_else(|| field.ty.base().to_owned(), |pagination| pagination.node.clone());

    let model_directive = field
        .directives()
        .iter()
        .find_map(|directive| directive.string("model").filter(|_| directive.name != "can"));
    let mut model = match model_directive {
        Some(class) => model_by_class(lighthouse, class),
        None => model_for_type(document, lighthouse, &return_type),
    };
    if model_directive.is_none()
        && let Some(table) = document
            .get(&return_type)
            .and_then(|ty| ty.directive("model"))
            .and_then(|directive| directive.string("table"))
    {
        table.clone_into(&mut model.table);
    }

    let mut resolver = None;
    let mut scopes = Vec::new();
    let mut builder = None;

    for directive in field.directives() {
        let found = match directive.name.as_str() {
            "all" => Some(Resolver::All),
            "find" => Some(Resolver::Find),
            "first" => Some(Resolver::First),
            "paginate" => pagination.clone().map(Resolver::Paginate),
            "count" | "aggregate" => {
                let relation_def = directive.string("relation").map(|relation_name| {
                    let related_type = field_type_of_relation(document, ty, relation_name);
                    let kind = relation_kind_of(ty, relation_name);
                    (relation_name, related_type, kind)
                });

                let relation_value = match relation_def {
                    Some((relation_name, related_type, kind)) => {
                        let (Some(related_type), Some(kind)) = (related_type, kind) else {
                            return Err(error(
                                ty,
                                field,
                                format!(
                                    "@{} needs a relation field [{relation_name}] with a relation directive on the same type.",
                                    directive.name
                                ),
                            ));
                        };
                        let relation_field = ty
                            .field(relation_name)
                            .ok_or_else(|| error(ty, field, "unknown relation"))?;
                        let relation_directive = relation_field
                            .directives()
                            .iter()
                            .find(|d| matches!(d.name.as_str(), "belongsTo" | "hasOne" | "hasMany" | "belongsToMany"))
                            .ok_or_else(|| error(ty, field, "unknown relation"))?;
                        let relation_value = relation(
                            document,
                            lighthouse,
                            ty,
                            relation_field,
                            relation_directive,
                            kind,
                            &related_type,
                        );
                        model = relation_value.related.clone();
                        Some(relation_value)
                    }
                    None => {
                        if let Some(class) = directive.string("model") {
                            model = model_by_class(lighthouse, class);
                        } else {
                            return Err(error(
                                ty,
                                field,
                                format!("@{} needs a `relation` or a `model`.", directive.name),
                            ));
                        }
                        None
                    }
                };

                if directive.name == "count" {
                    let columns = directive.strings("columns").unwrap_or_else(|| vec!["*".to_owned()]);
                    Some(Resolver::Count {
                        relation: relation_value,
                        column: columns.first().cloned().unwrap_or_else(|| "*".to_owned()),
                        distinct: directive.bool("distinct").unwrap_or(false),
                    })
                } else {
                    let function_name = directive.string("function").unwrap_or("COUNT");
                    let function = Aggregate::parse(function_name)
                        .ok_or_else(|| error(ty, field, format!("unknown aggregate function [{function_name}]")))?;
                    Some(Resolver::Aggregate {
                        relation: relation_value,
                        column: directive.string("column").unwrap_or("*").to_owned(),
                        function,
                    })
                }
            }
            "belongsTo" | "hasOne" | "hasMany" | "belongsToMany" => {
                let kind = match directive.name.as_str() {
                    "belongsTo" => RelationKind::BelongsTo,
                    "hasOne" => RelationKind::HasOne,
                    "hasMany" => RelationKind::HasMany,
                    _ => RelationKind::BelongsToMany,
                };
                let relation_value = relation(document, lighthouse, ty, field, directive, kind, &return_type);
                model = relation_value.related.clone();
                Some(Resolver::Relation(relation_value, pagination.clone()))
            }
            "create" => Some(Resolver::Create),
            "createMany" => Some(Resolver::CreateMany),
            "update" => Some(Resolver::Update),
            "updateMany" => Some(Resolver::UpdateMany),
            "upsert" => Some(Resolver::Upsert(
                directive.strings("identifyingColumns").unwrap_or_default(),
            )),
            "upsertMany" => Some(Resolver::UpsertMany(
                directive.strings("identifyingColumns").unwrap_or_default(),
            )),
            "delete" => Some(Resolver::Delete),
            "auth" => Some(Resolver::Auth),
            "field" => {
                let name = directive.string("resolver").unwrap_or_default();
                let found = lighthouse
                    .resolvers
                    .get(name)
                    .or_else(|| {
                        name.strip_suffix("@__invoke")
                            .and_then(|short| lighthouse.resolvers.get(short))
                    })
                    .ok_or_else(|| error(ty, field, format!("no resolver [{name}] is registered for @field.")))?;
                Some(Resolver::Custom(found.clone()))
            }
            "method" => {
                let name = directive.string("name").unwrap_or(&field.name).to_owned();
                let parent_model = model_for_type(document, lighthouse, &ty.name);
                if !lighthouse.methods.contains_key(&(ty.name.clone(), name.clone()))
                    && !lighthouse
                        .methods
                        .contains_key(&(parent_model.name.clone(), name.clone()))
                {
                    return Err(error(
                        ty,
                        field,
                        format!("no method [{name}] is registered for the type [{}].", ty.name),
                    ));
                }
                Some(Resolver::Method(name))
            }
            _ => None,
        };

        if let Some(found) = found {
            if resolver.is_some() {
                return Err(error(ty, field, "a field can have only one resolver directive."));
            }
            resolver = Some(found);
        }

        if let Some(names) = directive.strings("scopes") {
            scopes.extend(names);
        }

        if let Some(name) = directive
            .string("builder")
            .filter(|_| matches!(directive.name.as_str(), "all" | "paginate"))
        {
            if !lighthouse.builders.contains_key(name) {
                return Err(error(ty, field, format!("no builder [{name}] is registered.")));
            }
            builder = Some(name.to_owned());
        }
    }

    let resolver = resolver.unwrap_or_else(|| {
        let attribute = field
            .directive("rename")
            .and_then(|directive| directive.string("attribute"))
            .unwrap_or(&field.name);
        Resolver::Attribute(attribute.to_owned())
    });

    for scope in &scopes {
        if !lighthouse.scopes.contains_key(&(model.name.clone(), scope.clone())) {
            return Err(error(
                ty,
                field,
                format!("no scope [{scope}] is registered for the model [{}].", model.name),
            ));
        }
    }

    let (has_rules, has_hash) = check_args(
        document,
        lighthouse,
        &model,
        &field.args,
        &format!("[{}.{}]", ty.name, field.name),
        0,
    )?;

    if matches!(resolver, Resolver::Delete) && field.args.is_empty() {
        return Err(error(
            ty,
            field,
            "@delete needs an argument that identifies the models.",
        ));
    }

    let guards = field
        .directive("guard")
        .or_else(|| ty.directive("guard"))
        .map(|directive| directive.strings("with").unwrap_or_default());

    // `@canFind`, `@canRoot`, `@canResolved`, `@canQuery` and `@canModel` are `@can` with one mode each.
    let cans: Vec<Directive> = field
        .directives()
        .iter()
        .filter_map(|directive| {
            let flag = match directive.name.as_str() {
                "can" | "canFind" | "canModel" => None,
                "canRoot" => Some("root"),
                "canResolved" => Some("resolved"),
                "canQuery" => Some("query"),
                _ => return None,
            };
            let mut can = directive.clone();
            can.name = "can".to_owned();
            if let Some(flag) = flag {
                can = can.arg(flag, true);
            }
            Some(can)
        })
        .collect();

    for can in &cans {
        let can_model = match can.string("model") {
            Some(class) => class_basename(class).to_owned(),
            None if can.bool("root").unwrap_or(false) => model_for_type(document, lighthouse, &ty.name).name,
            None => model.name.clone(),
        };
        for ability in can.strings("ability").unwrap_or_default() {
            if lighthouse.gate_for(Some(&can_model), &ability).is_none() {
                return Err(error(
                    ty,
                    field,
                    format!("no gate or policy is registered for the ability [{ability}]."),
                ));
            }
        }
        if let Some(action) = can.string("action")
            && !matches!(action, "EXCEPTION_PASS" | "EXCEPTION_NOT_AUTHORIZED" | "RETURN_VALUE")
        {
            return Err(error(ty, field, format!("unknown @can action [{action}].")));
        }
    }

    let mut field_conditions = Vec::new();
    let mut field_orders = Vec::new();

    for directive in field.directives() {
        match directive.name.as_str() {
            "eq" | "where" | "like" => {
                let Some(column) = directive.string("key") else {
                    return Err(error(
                        ty,
                        field,
                        format!("@{} on a field needs a `key`.", directive.name),
                    ));
                };
                let value = directive.args.get("value").cloned().map(to_json).unwrap_or(Json::Null);
                let condition = match directive.name.as_str() {
                    "eq" => Some(Condition::eq(column, value)),
                    "like" => like_condition(column.to_owned(), directive.string("template"), &value),
                    _ => Some(where_condition(column.to_owned(), directive, value).map_err(|e| error(ty, field, e))?),
                };
                field_conditions.extend(condition);
            }
            "orderBy" => {
                let Some(column) = directive.string("column") else {
                    return Err(error(ty, field, "@orderBy on a field needs a `column`."));
                };
                field_orders.push(Order {
                    column: column.to_owned(),
                    descending: directive
                        .string("direction")
                        .is_some_and(|d| d.eq_ignore_ascii_case("DESC")),
                });
            }
            _ => {}
        }
    }

    if matches!(resolver, Resolver::Find | Resolver::First)
        && !has_builder_args(document, &field.args)
        && field_conditions.is_empty()
        && scopes.is_empty()
        && matches!(resolver, Resolver::Find)
    {
        return Err(error(
            ty,
            field,
            "@find needs arguments with query directives such as @eq to find a model.",
        ));
    }

    Ok(FieldPlan {
        parent: ty.name.clone(),
        field: field.clone(),
        resolver,
        model,
        guards,
        cans,
        throttle: field.directive("throttle").cloned(),
        injects: field
            .directives_named("inject")
            .filter_map(|directive| {
                Some((
                    directive.string("context")?.to_owned(),
                    directive.string("name")?.to_owned(),
                ))
            })
            .collect(),
        trim: field.has_directive("trim") || lighthouse.settings.trim_strings,
        empty_to_null: field.has_directive("convertEmptyStringsToNull")
            || lighthouse.settings.convert_empty_strings_to_null,
        field_conditions,
        field_orders,
        scopes,
        builder,
        has_rules,
        has_hash,
    })
}

fn field_type_of_relation(document: &Document, ty: &TypeDef, relation_name: &str) -> Option<String> {
    let field = ty.field(relation_name)?;
    let pagination = document.paginated.get(&(ty.name.clone(), field.name.clone()));
    Some(pagination.map_or_else(|| field.ty.base().to_owned(), |pagination| pagination.node.clone()))
}

fn relation_kind_of(ty: &TypeDef, relation_name: &str) -> Option<RelationKind> {
    let field = ty.field(relation_name)?;
    field
        .directives()
        .iter()
        .find_map(|directive| match directive.name.as_str() {
            "belongsTo" => Some(RelationKind::BelongsTo),
            "hasOne" => Some(RelationKind::HasOne),
            "hasMany" => Some(RelationKind::HasMany),
            "belongsToMany" => Some(RelationKind::BelongsToMany),
            _ => None,
        })
}
