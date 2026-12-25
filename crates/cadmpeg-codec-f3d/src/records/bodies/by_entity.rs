// SPDX-License-Identifier: Apache-2.0
//! The Design body map by the body entity that its rows name.

use std::collections::HashMap;

use super::DesignBodyBinding;
use crate::ids::native_stream;

/// The body-map row of each `(stream, entity suffix)`. Rows of one entity that
/// name one B-rep body are one row, the first of them. An entity whose rows
/// name several bodies has `None`.
pub(crate) struct BodyRows<'a>(HashMap<(&'a str, u64), Option<&'a DesignBodyBinding>>);

impl<'a> BodyRows<'a> {
    pub(crate) fn new(bindings: &'a [DesignBodyBinding]) -> Self {
        let mut rows = HashMap::with_capacity(bindings.len());
        for binding in bindings {
            let Some(stream) = native_stream(binding.id()) else {
                continue;
            };
            rows.entry((stream, binding.entity_suffix))
                .and_modify(|held: &mut Option<&DesignBodyBinding>| {
                    *held = held.filter(|held| {
                        (held.blob_name(), held.asm_body_key)
                            == (binding.blob_name(), binding.asm_body_key)
                    });
                })
                .or_insert(Some(binding));
        }
        Self(rows)
    }

    /// The row of the entity `suffix` of `stream`.
    pub(crate) fn row(&self, stream: &str, suffix: u64) -> Option<&'a DesignBodyBinding> {
        self.0.get(&(stream, suffix)).copied().flatten()
    }

    /// Whether the rows of the entity `suffix` of `stream` name several bodies.
    pub(crate) fn is_ambiguous(&self, stream: &str, suffix: u64) -> bool {
        self.0.get(&(stream, suffix)).is_some_and(Option::is_none)
    }

    pub(crate) fn iter(
        &self,
    ) -> impl Iterator<Item = ((&'a str, u64), Option<&'a DesignBodyBinding>)> + '_ {
        self.0.iter().map(|(entity, row)| (*entity, *row))
    }
}

#[cfg(test)]
mod tests {
    use super::BodyRows;
    use crate::design::feature_project::paste_copy::tests::component_body;

    #[test]
    fn an_entity_has_one_row_where_its_rows_name_one_body() {
        let stream = "f3d:Design/BulkStream.dat";
        let first = component_body(20, "f3d:model:body#1", 3);
        let mut other = first.clone();
        other.asm_body_key += 1;

        let rows = [first.clone(), first.clone()];
        let rows = BodyRows::new(&rows);
        assert_eq!(rows.row(stream, 20), Some(&first));
        assert!(!rows.is_ambiguous(stream, 20));
        assert_eq!(rows.row("f3d:Other/BulkStream.dat", 20), None);
        assert_eq!(rows.row(stream, 21), None);
        assert!(!rows.is_ambiguous(stream, 21));

        let rows = [first.clone(), other, first];
        let rows = BodyRows::new(&rows);
        assert_eq!(rows.row(stream, 20), None);
        assert!(rows.is_ambiguous(stream, 20));
    }
}
