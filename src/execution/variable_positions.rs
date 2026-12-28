//! Check variable declarations against input positions before substituting runtime values (§5.8.5).

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::analysis::{Fragments, root_type};
use crate::engine::parser::types::{
    BaseType, Directive, ExecutableDocument, OperationDefinition, Selection, Type, VariableDefinition,
};
use crate::engine::registry::{MetaInputValue, MetaType, MetaTypeName, Registry};
use crate::engine::{Name, Pos, Positioned, QueryValue, ServerError, Value};

/// The executable schema also describes the arguments of built-in directives and introspection fields.
pub(super) fn validate(schema: &Registry, document: &ExecutableDocument) -> Result<(), Vec<ServerError>> {
    let mut errors = Vec::new();
    for (_, operation) in document.operations.iter() {
        let definitions = &operation.node.variable_definitions;
        if definitions.is_empty() {
            continue;
        }
        let mut checker = Checker {
            schema,
            variables: definitions.iter().map(|def| (&def.node.name.node, def)).collect(),
            errors: &mut errors,
        };
        checker.operation(&operation.node, &document.fragments);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        // Operations are stored in a hash map. Report errors in source order.
        errors.sort_by(|left, right| left.locations.cmp(&right.locations));
        Err(errors)
    }
}

struct Checker<'a, 'e> {
    schema: &'a Registry,
    variables: HashMap<&'a Name, &'a Positioned<VariableDefinition>>,
    errors: &'e mut Vec<ServerError>,
}

impl<'a> Checker<'a, '_> {
    fn operation(&mut self, operation: &'a OperationDefinition, fragments: &'a Fragments) {
        self.directives(&operation.directives);
        // A shared fragment is checked once in each operation's variable scope, even when skipped.
        let mut visited = HashSet::new();
        let mut pending = vec![(&operation.selection_set.node, root_type(operation.ty))];
        while let Some((set, parent)) = pending.pop() {
            let parent_type = self.schema.types.get(parent);
            for selection in &set.items {
                self.directives(selection.node.directives());
                match &selection.node {
                    Selection::Field(field) => {
                        let field = &field.node;
                        if field.arguments.is_empty() && field.selection_set.node.items.is_empty() {
                            continue;
                        }
                        let Some(def) = parent_type.and_then(|ty| ty.field_by_name(&field.name.node)) else {
                            continue;
                        };
                        self.arguments(&field.arguments, &def.args);
                        if !field.selection_set.node.items.is_empty() {
                            pending.push((&field.selection_set.node, MetaTypeName::concrete_typename(&def.ty)));
                        }
                    }
                    Selection::FragmentSpread(spread) => {
                        let name = &spread.node.fragment_name.node;
                        if visited.insert(name)
                            && let Some(fragment) = fragments.get(name)
                        {
                            self.directives(&fragment.node.directives);
                            pending.push((
                                &fragment.node.selection_set.node,
                                fragment.node.type_condition.node.on.node.as_str(),
                            ));
                        }
                    }
                    Selection::InlineFragment(fragment) => {
                        let on = fragment
                            .node
                            .type_condition
                            .as_ref()
                            .map_or(parent, |condition| condition.node.on.node.as_str());
                        pending.push((&fragment.node.selection_set.node, on));
                    }
                }
            }
        }
    }

    fn directives(&mut self, directives: &[Positioned<Directive>]) {
        for directive in directives {
            if let Some(def) = self.schema.directives.get(directive.node.name.node.as_str()) {
                self.arguments(&directive.node.arguments, &def.args);
            }
        }
    }

    fn arguments(
        &mut self,
        arguments: &[(Positioned<Name>, Positioned<QueryValue>)],
        inputs: &IndexMap<String, MetaInputValue>,
    ) {
        for (name, value) in arguments {
            if let Some(input) = inputs.get(name.node.as_str()) {
                self.value(value, input);
            }
        }
    }

    fn value(&mut self, value: &Positioned<QueryValue>, input: &MetaInputValue) {
        // Only argument roots have positions in the parser. Keep that anchor for nested literals.
        let mut pending = Vec::new();
        let mut next = Some((&value.node, input.ty.as_str(), input.default_value.is_some()));
        while let Some((literal, ty, has_default)) = next {
            match literal {
                QueryValue::Variable(name) => self.usage(name, ty, has_default, value.pos),
                QueryValue::List(items) => {
                    // A custom scalar can itself accept a list literal. Its elements keep the scalar type.
                    let item = match MetaTypeName::create(ty).unwrap_non_null() {
                        MetaTypeName::List(item) => item,
                        _ => MetaTypeName::concrete_typename(ty),
                    };
                    pending.extend(items.iter().rev().map(|value| (value, item, false)));
                }
                QueryValue::Object(fields) => {
                    let parent = MetaTypeName::concrete_typename(ty);
                    if let Some(MetaType::InputObject { input_fields, .. }) = self.schema.types.get(parent) {
                        for (name, value) in fields.iter().rev() {
                            if let Some(field) = input_fields.get(name.as_str()) {
                                pending.push((value, field.ty.as_str(), field.default_value.is_some()));
                            }
                        }
                    }
                }
                _ => {}
            }
            next = pending.pop();
        }
    }

    fn usage(&mut self, name: &Name, ty: &str, location_default: bool, pos: Pos) {
        let Some(def) = self.variables.get(name) else {
            return; // Undefined variables have their own validation rule.
        };
        let declared = &def.node.var_type.node;
        let variable_default = !matches!(def.node.default_value(), None | Some(Value::Null));
        if !compatible(declared, ty, variable_default || location_default) {
            let mut error = ServerError::new(
                format!(r#"Variable "${name}" of type "{declared}" used in position expecting type "{ty}"."#),
                Some(def.pos),
            );
            error.locations.push(pos);
            self.errors.push(error);
        }
    }
}

/// A default can relax only the outer non-null requirement, never that of a list's elements.
fn compatible(variable: &Type, expected: &str, has_default: bool) -> bool {
    let expected = MetaTypeName::create(expected);
    if expected.is_non_null() && variable.nullable && !has_default {
        return false;
    }
    match (&variable.base, expected.unwrap_non_null()) {
        (BaseType::Named(actual), MetaTypeName::Named(expected)) => actual == expected,
        (BaseType::List(actual), MetaTypeName::List(expected)) => compatible(actual, expected, false),
        _ => false,
    }
}
