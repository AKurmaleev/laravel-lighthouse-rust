//! Bound the work of following fragment spreads before the engine walks every operation.

use std::collections::HashMap;
use std::slice::Iter;

use crate::engine::parser::types::{ExecutableDocument, Selection};
use crate::engine::{Name, Positioned};

const MAX_EXPANDED_SELECTIONS: usize = 1_000_000;

pub(super) fn within_limit(document: &ExecutableDocument) -> bool {
    remaining_budget(document, MAX_EXPANDED_SELECTIONS).is_some()
}

struct Frame<'a> {
    items: Iter<'a, Positioned<Selection>>,
    /// The budget just after charging the spread, so only its contents are cached.
    fragment: Option<(&'a Name, usize)>,
}

fn remaining_budget(document: &ExecutableDocument, mut remaining: usize) -> Option<usize> {
    if document.fragments.is_empty() {
        return Some(remaining);
    }

    // The engine has not checked for cycles or excessive nesting yet. Walk iteratively and
    // distinguish fragments on the current path (None) from ones with a known cost (Some).
    let mut costs: HashMap<&Name, Option<usize>> = HashMap::new();
    let mut stack = Vec::new();
    for (_, operation) in document.operations.iter() {
        stack.push(Frame {
            items: operation.node.selection_set.node.items.iter(),
            fragment: None,
        });
        while let Some(frame) = stack.last_mut() {
            let Some(item) = frame.items.next() else {
                if let Some((name, before)) = frame.fragment {
                    costs.insert(name, Some(before - remaining));
                }
                stack.pop();
                continue;
            };

            remaining = remaining.checked_sub(1)?;
            let (set, fragment) = match &item.node {
                Selection::Field(field) => (&field.node.selection_set.node, None),
                Selection::InlineFragment(inline) => (&inline.node.selection_set.node, None),
                Selection::FragmentSpread(spread) => {
                    let name = &spread.node.fragment_name.node;
                    match costs.get(name) {
                        Some(Some(cost)) => {
                            remaining = remaining.checked_sub(*cost)?;
                            continue;
                        }
                        Some(None) => continue, // Leave cycle diagnostics to the engine.
                        None => {}
                    }
                    let Some(definition) = document.fragments.get(name) else {
                        continue;
                    };
                    costs.insert(name, None);
                    (&definition.node.selection_set.node, Some((name, remaining)))
                }
            };
            if !set.items.is_empty() {
                stack.push(Frame {
                    items: set.items.iter(),
                    fragment,
                });
            }
        }
    }
    Some(remaining)
}

#[cfg(test)]
mod tests {
    use super::remaining_budget;
    use crate::engine::parser::parse_query;

    fn assert_cost(query: &str, selections: usize) {
        let document = parse_query(query).unwrap();
        assert_eq!(remaining_budget(&document, selections), Some(0));
        assert_eq!(remaining_budget(&document, selections - 1), None);
    }

    #[test]
    fn each_spread_counts_its_contents_even_when_skipped() {
        // Each F costs a spread, an inline fragment, a field and two spreads of G with one field each.
        assert_cost(
            "{ ...F ...F @skip(if: true) } fragment F on Query { ... on Query { obj { ...G ...G } } }
             fragment G on Obj { a }",
            14,
        );
    }

    #[test]
    fn all_operations_share_the_limit() {
        assert_cost("query A { ...F } query B { ...F } fragment F on Query { a }", 4);
    }

    #[test]
    fn unknown_and_cyclic_spreads_are_left_to_the_engine() {
        assert_cost("{ ...Missing } fragment Unused on Query { a b c }", 1);
        assert_cost("{ ...A } fragment A on Query { ...B } fragment B on Query { ...A }", 3);
    }

    #[test]
    fn documents_without_named_fragments_skip_the_limit() {
        let document = parse_query("{ a ... on Query { b } }").unwrap();
        assert_eq!(remaining_budget(&document, 0), Some(0));
    }
}
