//! Bound recursion and fragment expansion before validation, complexity analysis and cache header calculation.

use std::collections::HashMap;

use super::analysis::Fragments;
use crate::engine::parser::types::{ExecutableDocument, Selection, SelectionSet};
use crate::engine::{Name, Positioned, ServerError};

const MAX_EXPANDED_SELECTIONS: usize = 1_000_000;
pub(super) const MAX_RECURSIVE_DEPTH: usize = 32;

type Checked<T> = Result<T, Box<ServerError>>;

pub(super) fn check(document: &ExecutableDocument) -> Checked<()> {
    remaining_budget(document, MAX_EXPANDED_SELECTIONS).map(|_| ())
}

fn remaining_budget(document: &ExecutableDocument, remaining: usize) -> Checked<usize> {
    let mut budget = Budget {
        fragments: &document.fragments,
        costs: HashMap::new(),
        remaining,
    };
    for (_, operation) in document.operations.iter() {
        budget.visit(&operation.node.selection_set, None, 0)?;
    }
    // Validation also visits each definition as a root, even if no operation uses it.
    for (name, fragment) in &document.fragments {
        budget.visit(&fragment.node.selection_set, Some(name), 0)?;
    }
    Ok(budget.remaining)
}

struct Budget<'a> {
    fragments: &'a Fragments,
    costs: HashMap<&'a Name, Cost>,
    remaining: usize,
}

#[derive(Clone, Copy)]
struct Cost {
    selections: usize,
    /// Levels below the fragment's selection set, independent of where it is spread.
    height: usize,
}

impl<'a> Budget<'a> {
    fn spend(&mut self, selections: usize) -> Checked<()> {
        self.remaining = self
            .remaining
            .checked_sub(selections)
            .ok_or_else(|| Box::new(ServerError::new("Fragment expansion limit exceeded.", None)))?;
        Ok(())
    }

    fn visit(&mut self, set: &'a Positioned<SelectionSet>, fragment: Option<&'a Name>, depth: usize) -> Checked<usize> {
        // Match the engine's depth check and error location, including for fragment cycles.
        if depth > MAX_RECURSIVE_DEPTH {
            return Err(Box::new(ServerError::new(
                format!("The recursion depth of the query cannot be greater than `{MAX_RECURSIVE_DEPTH}`"),
                Some(set.pos),
            )));
        }
        // If a cached fragment is too deep here, descend to the first offending selection set.
        if let Some(&cost) = fragment.and_then(|name| self.costs.get(name))
            && depth + cost.height <= MAX_RECURSIVE_DEPTH
        {
            self.spend(cost.selections)?;
            return Ok(cost.height);
        }

        let before = self.remaining;
        // Without named fragments there is no expansion, but fields and inline fragments still nest.
        if !self.fragments.is_empty() {
            self.spend(set.node.items.len())?;
        }
        let mut height = 0;
        for item in &set.node.items {
            let (child, name) = match &item.node {
                Selection::Field(field) => (&field.node.selection_set, None),
                Selection::InlineFragment(inline) => (&inline.node.selection_set, None),
                Selection::FragmentSpread(spread) => {
                    let name = &spread.node.fragment_name.node;
                    let Some(definition) = self.fragments.get(name) else {
                        continue; // Leave unknown fragment names to the engine.
                    };
                    (&definition.node.selection_set, Some(name))
                }
            };
            if !child.node.items.is_empty() {
                height = height.max(1 + self.visit(child, name, depth + 1)?);
            }
        }
        if let Some(name) = fragment {
            self.costs.insert(
                name,
                Cost {
                    selections: before - self.remaining,
                    height,
                },
            );
        }
        Ok(height)
    }
}

#[cfg(test)]
mod tests {
    use super::{check, remaining_budget};
    use crate::engine::parser::parse_query;

    fn assert_cost(query: &str, selections: usize) {
        let document = parse_query(query).unwrap();
        assert_eq!(remaining_budget(&document, selections).unwrap(), 0);
        assert_eq!(
            remaining_budget(&document, selections - 1).unwrap_err().message,
            "Fragment expansion limit exceeded."
        );
    }

    #[test]
    fn each_spread_counts_its_contents_even_when_skipped() {
        // Two spreads of F cost 7 each. The definitions of F and G add 6 and 1.
        assert_cost(
            "{ ...F ...F @skip(if: true) } fragment F on Query { ... on Query { obj { ...G ...G } } }
             fragment G on Obj { a }",
            21,
        );
    }

    #[test]
    fn all_operations_and_definitions_share_the_limit() {
        assert_cost("query A { ...F } query B { ...F } fragment F on Query { a }", 5);
        assert_cost(
            "{ a } fragment Outer on Query { ...Inner } fragment Inner on Query { a }",
            4,
        );
        assert_cost("{ ...Missing } fragment Unused on Query { a b c }", 4);
    }

    #[test]
    fn unused_definitions_check_the_depth_of_a_previously_counted_fragment() {
        // The operation sees F0 at depth 1. Unused definitions reuse it up to depth 32.
        let mut query = "{ ...F0 } fragment F0 on Query { obj\n{ a } }".to_owned();
        for level in 1..=31 {
            query += &format!(" fragment F{level} on Query {{ ...F{} }}", level - 1);
        }
        check(&parse_query(&query).unwrap()).unwrap();

        query += " fragment F32 on Query { ...F31 }";
        let error = check(&parse_query(&query).unwrap()).unwrap_err();
        assert_eq!(
            error.message,
            "The recursion depth of the query cannot be greater than `32`"
        );
        assert_eq!(error.locations[0].line, 2);
    }

    #[test]
    fn cyclic_spreads_stop_at_the_engine_depth_limit() {
        let document = parse_query("{ ...A } fragment A on Query { ...B } fragment B on Query { ...A }").unwrap();
        assert_eq!(
            check(&document).unwrap_err().message,
            "The recursion depth of the query cannot be greater than `32`"
        );
    }

    #[test]
    fn documents_without_named_fragments_skip_only_the_selection_budget() {
        let document = parse_query("{ a ... on Query { b } }").unwrap();
        assert_eq!(remaining_budget(&document, 0).unwrap(), 0);

        let query = format!(
            "query A {{ ping }} query B {{ {}ping{} }}",
            "node { ".repeat(33),
            " }".repeat(33)
        );
        let error = remaining_budget(&parse_query(&query).unwrap(), 0).unwrap_err();
        assert_eq!(
            error.message,
            "The recursion depth of the query cannot be greater than `32`"
        );
    }
}
