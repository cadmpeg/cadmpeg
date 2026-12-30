// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;

const META_STREAM: &str = "f3d:Design/MetaStream.dat";

#[test]
fn a_mirror_plane_that_is_no_origin_of_its_own_component_is_an_assumption() {
    for (components, identity, assumed) in [
        (vec![1], 44, false),
        (vec![1, 2], 44, true),
        (vec![1, 2], 41, false),
        (vec![1, 2], 900, false),
    ] {
        let mut document = mirror_document(None, identity);
        document.records.design_types = origin_design_types(META_STREAM, 40);
        document
            .records
            .design_types
            .push(component_row(META_STREAM, components));
        let stated = document.stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureMirrorOriginPlaneFrameAssumed),
            assumed
        );
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("expected a pattern")
        };
        let PatternLayout::Mirror(mirror) = &pattern.layout else {
            panic!("expected a mirror layout")
        };
        assert!(mirror.plane.resolved.is_some());
    }
}

#[test]
fn a_mirror_plane_that_is_an_origin_of_the_root_component_is_its_own_for_the_document() {
    // The root component states its planes at 43 to 45, the other one at 1924 to 1926.
    for (identity, assumed) in [(44, false), (1925, true)] {
        let mut document = mirror_document(Some(DesignScopeOwner::Document), identity);
        document.records.design_types = origin_design_types(META_STREAM, 40);
        document
            .records
            .design_types
            .extend(origin_design_types(META_STREAM, 1921));
        document
            .records
            .design_types
            .push(component_row(META_STREAM, [4, 1887]));
        document.records.design_component_naming_spaces = [
            (4, "aaaaaaaa-bbbb-4ccc-8ddd-000000000001"),
            (1887, "aaaaaaaa-bbbb-4ccc-8ddd-000000000002"),
        ]
        .into_iter()
        .map(|(component, uuid)| DesignComponentNamingSpace {
            id: format!("{STREAM}:design-component-naming-space#{component}"),
            byte_offset: 0,
            component_record_index: component,
            context_uuid: DesignRelaxedGuidText::try_from(uuid.to_owned()).unwrap(),
            context_uuid_offset: 0,
            name: None,
            name_offset: None,
            body_context: None,
        })
        .collect();
        assert_eq!(
            document
                .stated()
                .noted(F3dLossCode::FeatureMirrorOriginPlaneFrameAssumed),
            assumed
        );
    }
}

/// A Mirror of `owner` whose plane selection names `identity`.
fn mirror_document(owner: Option<DesignScopeOwner>, identity: u64) -> Document {
    use cadmpeg_f3d_native::records::feature::mirror::DesignMirrorConstruction;
    let mut scope = scope(DesignFeatureKind::Mirror);
    let DesignScopePayloadMut::Mirror(slot) = scope.payload_mut() else {
        panic!("mirror scope")
    };
    *slot = Some(DesignMirrorConstruction {
        count_record_index: Some(Located {
            value: 11,
            offset: 0,
        }),
        stitch_tolerance: None,
        seed_group_record_index: 20,
        plane_group_record_index: 30,
        seed_feature_scope_record_index: None,
        plane_scope_record_index: None,
        plane_selection_record_index: Some(31),
        plane: cadmpeg_f3d_native::records::feature::patterns::DesignPlane::from_parts(
            FinitePoint3::ZERO,
            cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        ),
        plane_frame: None,
        construction_plane_scope: None,
        assumed_plane_scope: None,
        combine: None,
    });
    scope.product_owner = owner;
    Document::new([scope])
        .groups([group(0, 20, &[21], DesignOperandRole::BODIES_B)])
        .entities([entity(31, identity, None)])
}
