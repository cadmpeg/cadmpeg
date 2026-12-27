// SPDX-License-Identifier: Apache-2.0
//! The Design body map by the body entity that its rows name.

use std::collections::HashMap;

use super::DesignBodyBinding;
use crate::ids::native_stream;

pub struct BodyRows<'a>(HashMap<(&'a str, u64), Option<&'a DesignBodyBinding>>);

impl<'a> BodyRows<'a> {
    pub fn new(bindings: &'a [DesignBodyBinding]) -> Self {
        let mut rows = HashMap::with_capacity(bindings.len());
        for binding in bindings {
            let Some(stream) = native_stream(binding.id()) else {
                continue;
            };
            rows.entry((stream, binding.entity_suffix))
                .and_modify(|held: &mut Option<&DesignBodyBinding>| {
                    *held = held.filter(|held| held.brep_body() == binding.brep_body());
                })
                .or_insert(Some(binding));
        }
        Self(rows)
    }

    pub fn row(&self, stream: &str, suffix: u64) -> Option<&'a DesignBodyBinding> {
        self.0.get(&(stream, suffix)).copied().flatten()
    }

    pub fn is_ambiguous(&self, stream: &str, suffix: u64) -> bool {
        self.0.get(&(stream, suffix)).is_some_and(Option::is_none)
    }

    pub fn iter(
        &self,
    ) -> impl Iterator<Item = ((&'a str, u64), Option<&'a DesignBodyBinding>)> + '_ {
        self.0.iter().map(|(entity, row)| (*entity, *row))
    }
}

#[cfg(test)]
mod tests {
    use super::{BodyRows, DesignBodyBinding};

    fn component_body(suffix: u64, body: &str, component: u64) -> DesignBodyBinding {
        use super::super::DesignBodyBindingWire;
        use crate::records::body_ownership::{BodyOwnership, BodyOwnershipReferences};
        let reference = |target: u64| {
            let mut bytes = [0; 11];
            bytes[0] = 1;
            bytes[1..9].copy_from_slice(&target.to_le_bytes());
            cadmpeg_ir::native::bytes::NativeBytes::new(bytes)
        };
        let mut binding = DesignBodyBinding::try_from(DesignBodyBindingWire {
            id: "f3d:Design/BulkStream.dat:design-body-binding#10".to_owned(),
            stream: "Design/BulkStream.dat".to_owned(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 7,
            asm_body_key_offset: 10,
            entity_suffix: suffix,
            entity_suffix_offset: 18,
            blob_name: "BREP.body".to_owned(),
            blob_name_offset: 30,
            state: crate::records::bodies::DesignBodyBindingState {
                component_owner: None,
                component_owner_unresolved: false,
                history_only: false,
                selector_ordinal: false,
                consumers: Vec::new(),
                body: Some(cadmpeg_ir::ids::BodyId::try_from(body).unwrap()),
            },
        })
        .unwrap();
        binding.component_owner = Some(BodyOwnership {
            container_record_index: 7,
            byte_offset: 0,
            byte_end: 26,
            body_count: 1,
            body_ordinal: 0,
            references: BodyOwnershipReferences::LocalSingle {
                body: reference(suffix),
                owner: reference(component),
            },
            roster: None,
        });
        binding
    }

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
