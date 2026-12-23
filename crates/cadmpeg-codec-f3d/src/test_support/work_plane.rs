// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

pub(crate) fn scope(
    placement: &crate::records::placement_construction::DesignPlacementConstruction,
) -> crate::records::feature::scope::DesignParameterScope {
    scope_referencing(&[placement.record_index])
}

/// A `WorkPlane` scope whose member references name the given record indices.
pub(crate) fn scope_referencing(
    record_indices: &[u64],
) -> crate::records::feature::scope::DesignParameterScope {
    scope_named(
        "f3d:Design/BulkStream.dat:design-parameter-scope#1",
        1,
        record_indices
            .iter()
            .map(|index| u32::try_from(*index).unwrap())
            .collect(),
    )
}

/// The `WorkPlane` scope `id` of record `record_index` whose member references
/// name `references`.
pub(crate) fn scope_named(
    id: &str,
    record_index: u32,
    references: Vec<u32>,
) -> crate::records::feature::scope::DesignParameterScope {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut scope = DesignParameterScope::empty(id, DesignFeatureKind::WorkPlane, record_index);
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(references);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// A zeroed record of `frame_length` bytes under `class_tag`, closed by the
/// paired header of `paired_class_tag`. Both headers name `record_index`.
pub(crate) fn paired_record(
    frame_length: usize,
    class_tag: &[u8; 3],
    paired_class_tag: &[u8; 3],
    record_index: u32,
) -> Vec<u8> {
    let mut bytes = vec![0; frame_length];
    bytes[0..4].copy_from_slice(&3u32.to_le_bytes());
    bytes[4..7].copy_from_slice(class_tag);
    bytes[7..11].copy_from_slice(&record_index.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(paired_class_tag);
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes
}

/// Write the rows of `transform` at `at`.
pub(crate) fn write_matrix(bytes: &mut [u8], at: usize, transform: [[f64; 4]; 4]) {
    for (ordinal, value) in transform.into_iter().flatten().enumerate() {
        let at = at + ordinal * 8;
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
}

pub(crate) fn placements(
) -> Vec<crate::records::placement_construction::DesignPlacementConstruction> {
    crate::test_support::placement_construction::frames()
        .iter()
        .map(|fixture| {
            let fixture: serde_json::Value = serde_json::from_str(fixture).unwrap();
            let mut placement: crate::records::placement_construction::DesignPlacementConstruction =
                json::from_value(fixture["native"].clone()).unwrap();
            placement.fields.inferred_x_axis.value = 0;
            placement.fields.inferred_z_axis.value = 0;
            placement.fields.z_flip.value = 0;
            if let Some(value) = &mut placement.fields.axis_flipped {
                value.value = 0;
            }
            if let Some(value) = &mut placement.fields.use_u_direction {
                value.value = 0;
            }
            placement
        })
        .collect()
}
