// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_mirror_plane_that_is_no_origin_of_its_own_component_is_an_assumption() {
    use crate::records::feature::mirror::DesignMirrorConstruction;
    use crate::test_support::origin_types::{component_row, origin_design_types};
    let meta_stream = "f3d:Design/MetaStream.dat";
    // An origin run from 40 states its axes at 40 to 42 and its planes at 43 to 45.
    for (components, identity, assumed) in [
        (vec![1], 44, false),
        (vec![1, 2], 44, true),
        (vec![1, 2], 41, false),
        (vec![1, 2], 900, false),
    ] {
        let mut scope = scope(DesignFeatureKind::Mirror);
        let DesignScopePayloadMut::Mirror(slot) = scope.payload_mut() else {
            panic!("mirror scope")
        };
        *slot = Some(DesignMirrorConstruction {
            count_record_index: 11,
            count_offset: 0,
            stitch_tolerance: None,
            seed_group_record_index: 20,
            plane_group_record_index: 30,
            seed_feature_scope_record_index: None,
            plane_scope_record_index: None,
            plane_selection_record_index: Some(31),
            plane: crate::records::feature::patterns::DesignPlane::from_parts(
                FinitePoint3::ZERO,
                cadmpeg_ir::units::FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            ),
            plane_frame: None,
            construction_plane_scope: None,
            assumed_plane_scope: None,
            combine: None,
        });
        let mut document = Document::new([scope])
            .groups([group(0, 20, &[21], DesignOperandRole::BODIES_B)])
            .entities([entity(31, identity, None)]);
        document.records.design_types = origin_design_types(meta_stream, 40);
        document
            .records
            .design_types
            .push(component_row(meta_stream, components));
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
