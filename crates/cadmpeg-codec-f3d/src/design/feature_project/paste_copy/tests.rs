// SPDX-License-Identifier: Apache-2.0

use crate::design::feature_project::tests::body_selection::fixture;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(crate) fn component_body(suffix: u64, body: &str, component: u64) -> DesignBodyBinding {
    use cadmpeg_f3d_native::records::body_ownership::{BodyOwnership, BodyOwnershipReferences};
    let reference = |target: u64| {
        let mut bytes = [0; 11];
        bytes[0] = 1;
        bytes[1..9].copy_from_slice(&target.to_le_bytes());
        cadmpeg_ir::native::bytes::NativeBytes::new(bytes)
    };
    let (_, mut binding) = fixture();
    binding.entity_suffix = suffix;
    binding.body = Some(cadmpeg_ir::ids::BodyId::try_from(body).unwrap());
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

pub(crate) fn paste_scope(sources: &[u64], copies: &[u64]) -> DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::base_feature::{
        DesignBaseFeatureConstruction, DesignBaseFeatureEntry, DesignPasteSource,
    };
    let (mut scope, _) = fixture();
    let entry = |value: u64| DesignBaseFeatureEntry {
        value,
        offset: 0,
        field: [0; 6],
    };
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::BaseFeature(slot) =
        scope.payload_mut()
    {
        *slot = Some(DesignBaseFeatureConstruction::TimelineOwnedBodies {
            parameter_bodies: copies.iter().map(|copy| entry(copy + 100)).collect(),
            bodies: copies.iter().copied().map(entry).collect(),
            owner_record: 9,
            owner_reference_offset: 0,
            copy_sources: sources
                .iter()
                .map(|entity_suffix| DesignPasteSource {
                    entity_suffix: *entity_suffix,
                    node_guid_offset: 0,
                })
                .collect(),
            owner_timeline_name: None,
            moved_bodies: Vec::new(),
        });
    }
    scope
}
