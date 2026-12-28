//! Read-only information about one field selected by a GraphQL operation.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, OnceLock};

use indexmap::IndexMap;

use crate::Location;

/// One source occurrence of a field for a concrete parent type.
#[derive(Debug)]
pub(crate) struct Occurrence {
    pub(crate) parent_type: String,
    pub(crate) name: String,
    pub(crate) alias: Option<String>,
    pub(crate) location: Location,
    pub(crate) shape: usize,
    pub(crate) children: Vec<SelectionField>,
}

/// A field in the operation's collected selection tree.
///
/// Clones share their immutable data, including the lazily built child set.
#[derive(Clone)]
pub struct SelectionField(Arc<SelectionData>);

struct SelectionData {
    locations: Vec<Location>,
    occurrences: Vec<Arc<Occurrence>>,
    children: OnceLock<Vec<SelectionField>>,
}

impl fmt::Debug for SelectionField {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SelectionField")
            .field("parent_type", &self.parent_type())
            .field("name", &self.name())
            .field("alias", &self.alias())
            .field("locations", &self.0.locations)
            .finish_non_exhaustive()
    }
}

#[derive(Default)]
struct FieldGroup {
    occurrences: Vec<Arc<Occurrence>>,
    seen_locations: HashSet<(usize, usize)>,
}

impl SelectionField {
    /// Make a field from one collected source occurrence.
    pub(crate) fn single(source: Occurrence) -> Self {
        Self::from_occurrences(vec![Arc::new(source)])
    }

    /// Reconcile the already collected child groups of repeated parents. The same source
    /// location can be reached through more than one spread of a named fragment.
    fn merge_children(&self) -> Vec<Self> {
        let mut parents = IndexMap::<&str, IndexMap<&str, FieldGroup>>::new();
        for field in self.occurrences().iter().flat_map(|source| &source.children) {
            let group = parents
                .entry(field.parent_type())
                .or_default()
                .entry(field.response_key())
                .or_default();
            for occurrence in field.occurrences() {
                let location = occurrence.location;
                if group.seen_locations.insert((location.line, location.column)) {
                    group.occurrences.push(Arc::clone(occurrence));
                }
            }
        }
        parents
            .into_values()
            .flat_map(|fields| {
                fields
                    .into_values()
                    .map(|field| Self::from_occurrences(field.occurrences))
            })
            .collect()
    }

    pub(crate) fn from_occurrences(occurrences: Vec<Arc<Occurrence>>) -> Self {
        let locations = occurrences.iter().map(|occurrence| occurrence.location).collect();

        Self(Arc::new(SelectionData {
            locations,
            occurrences,
            children: OnceLock::new(),
        }))
    }

    /// The schema field name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.0.occurrences[0].name
    }

    /// The response alias, if the operation supplied one.
    #[must_use]
    pub fn alias(&self) -> Option<&str> {
        self.0.occurrences[0].alias.as_deref()
    }

    /// The key used for this field in the response.
    #[must_use]
    pub fn response_key(&self) -> &str {
        self.alias().unwrap_or_else(|| self.name())
    }

    /// The concrete parent type for this occurrence of the field.
    #[must_use]
    pub fn parent_type(&self) -> &str {
        &self.0.occurrences[0].parent_type
    }

    /// The source locations of the field occurrences merged into this field.
    #[must_use]
    pub fn locations(&self) -> &[Location] {
        &self.0.locations
    }

    /// The collected child fields.
    #[must_use]
    pub fn selection_set(&self) -> &[SelectionField] {
        match self.occurrences() {
            [source] => &source.children,
            _ => self.0.children.get_or_init(|| self.merge_children()),
        }
    }

    pub(crate) fn occurrences(&self) -> &[Arc<Occurrence>] {
        &self.0.occurrences
    }
}
