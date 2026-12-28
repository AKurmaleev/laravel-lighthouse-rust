//! Check variable declarations against input positions before substituting runtime values (§5.8.5).

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use super::analysis::{Fragments, root_type};
use crate::engine::parser::types::{
    BaseType, Directive, ExecutableDocument, OperationDefinition, Selection, Type, VariableDefinition,
};
use crate::engine::registry::{MetaInputValue, MetaType, MetaTypeName, Registry};
use crate::engine::{Name, Pos, Positioned, QueryValue, ServerError, Value};

/// The parser keeps positions only on argument roots. For a nested value, remember which
/// variable token within the argument caused the error.
pub(super) struct InvalidUsage {
    error: ServerError,
    argument: Pos,
    occurrence: Option<usize>,
}

pub(super) fn locate(invalid: Vec<InvalidUsage>, query: &str) -> Vec<ServerError> {
    let mut tokens = None;
    let mut errors = Vec::with_capacity(invalid.len());
    for mut usage in invalid {
        let mut pos = usage.argument;
        if let Some(occurrence) = usage.occurrence {
            // Scan the source once, and only if a nested variable failed validation.
            let tokens = tokens.get_or_insert_with(|| variable_tokens(query));
            let first = tokens.partition_point(|token| *token < pos);
            if let Some(token) = tokens.get(first + occurrence) {
                pos = *token;
            }
        }
        usage.error.locations.push(pos);
        errors.push(usage.error);
    }
    // Operations are stored in a hash map. Report errors in source order.
    errors.sort_by(|left, right| left.locations.cmp(&right.locations));
    errors
}

/// The executable schema also describes the arguments of built-in directives and introspection fields.
pub(super) fn invalid_usages(schema: &Registry, document: &ExecutableDocument) -> Vec<InvalidUsage> {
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
    errors
}

struct Checker<'a, 'e> {
    schema: &'a Registry,
    variables: HashMap<&'a Name, &'a Positioned<VariableDefinition>>,
    errors: &'e mut Vec<InvalidUsage>,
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
        // Count all variable tokens in source order, even in untyped parts of a custom scalar.
        let mut occurrence = 0;
        let mut pending = Vec::new();
        let mut next = Some((&value.node, Some(input.ty.as_str()), input.default_value.is_some()));
        while let Some((literal, ty, has_default)) = next {
            match literal {
                QueryValue::Variable(name) => {
                    if let Some(ty) = ty {
                        let nested = (!matches!(value.node, QueryValue::Variable(_))).then_some(occurrence);
                        self.usage(name, ty, has_default, value.pos, nested);
                    }
                    occurrence += 1;
                }
                QueryValue::List(items) => {
                    // A custom scalar can itself accept a list literal. Its elements keep the scalar type.
                    let item = ty.map(|ty| match MetaTypeName::create(ty).unwrap_non_null() {
                        MetaTypeName::List(item) => item,
                        _ => MetaTypeName::concrete_typename(ty),
                    });
                    pending.extend(items.iter().rev().map(|value| (value, item, false)));
                }
                QueryValue::Object(fields) => {
                    let parent = ty.and_then(|ty| self.schema.types.get(MetaTypeName::concrete_typename(ty)));
                    for (name, value) in fields.iter().rev() {
                        let field = match parent {
                            Some(MetaType::InputObject { input_fields, .. }) => input_fields.get(name.as_str()),
                            _ => None,
                        };
                        pending.push((
                            value,
                            field.map(|f| f.ty.as_str()),
                            field.is_some_and(|f| f.default_value.is_some()),
                        ));
                    }
                }
                _ => {}
            }
            next = pending.pop();
        }
    }

    fn usage(&mut self, name: &Name, ty: &str, location_default: bool, argument: Pos, occurrence: Option<usize>) {
        let Some(def) = self.variables.get(name) else {
            return; // Undefined variables have their own validation rule.
        };
        let declared = &def.node.var_type.node;
        let variable_default = !matches!(def.node.default_value(), None | Some(Value::Null));
        if !compatible(declared, ty, variable_default || location_default) {
            let error = ServerError::new(
                format!(r#"Variable "${name}" of type "{declared}" used in position expecting type "{ty}"."#),
                Some(def.pos),
            );
            self.errors.push(InvalidUsage {
                error,
                argument,
                occurrence,
            });
        }
    }
}

/// Find the dollar signs in an already parsed document, ignoring comments and string contents.
fn variable_tokens(query: &str) -> Vec<Pos> {
    #[derive(Clone, Copy)]
    enum Mode {
        Code,
        Comment,
        Quoted,
        Block,
    }
    use Mode::*;

    let mut tokens = Vec::new();
    let mut mode = Code;
    let mut pos = Pos::from((1, 1));
    let mut chars = query.chars();
    while let Some(ch) = chars.next() {
        match (mode, ch) {
            (Code, '$') => tokens.push(pos),
            (Code, '#') => mode = Comment,
            (Comment, '\r' | '\n') => mode = Code,
            (Code | Block, '"') if chars.as_str().starts_with("\"\"") => {
                mode = if matches!(mode, Code) { Block } else { Code };
                chars.nth(1);
                pos.column += 2;
            }
            (Code, '"') => mode = Quoted,
            (Quoted, '"') => mode = Code,
            (Quoted, '\\') => {
                chars.next();
                pos.column += 1;
            }
            (Block, '\\') if chars.as_str().starts_with("\"\"\"") => {
                chars.nth(2);
                pos.column += 3;
            }
            _ => {}
        }
        match ch {
            '\n' => pos = Pos::from((pos.line + 1, 1)),
            '\r' => pos.column = 1,
            _ => pos.column += 1,
        }
    }
    tokens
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
