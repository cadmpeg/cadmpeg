// SPDX-License-Identifier: Apache-2.0

use super::super::{
    bind_loft_and_revolve_sketch_selections, EntitySelectionPathResolution, SketchProfileResolution,
};
use super::group;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::revolutions::Revolution;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::design::sketches::Sketch;
use crate::design::sketches::SketchGeometry;
use crate::record_ids::neutral_sketch_id;
use crate::test_support::stream_sketch_curve;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn binding_with_regions(
    flags: [u8; 2],
    tail_length: usize,
    selected: Option<&[(u64, u64, bool)]>,
    role: DesignOperandRole,
    curve_selection_count: usize,
    operands: [u32; 3],
) -> (
    Vec<cadmpeg_ir::report::loss::LossNote>,
    cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup,
    cadmpeg_ir::design::ids::SketchId,
    Option<PlanarProfileRef>,
    Vec<cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection>,
) {
    let (archive, _, headers, entities) =
        crate::test_support::multiple_profiles::fixture_with_curve_region_operands(
            1,
            Some((flags, tail_length)),
            selected,
            operands,
        );
    let mut profile_group = group();
    profile_group.id = format!("{STREAM}:construction-group#9");
    profile_group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            role,
        );
    profile_group
        .try_set_members(vec![cadmpeg_f3d_native::records::identity::Located {
            value: 100,
            offset: 0,
        }])
        .unwrap();
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: format!("{STREAM}:placement#20"),
        scope_record_index: Some(7),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_172".to_owned(),
        )
        .unwrap(),
        visibility: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
        record_index: 20,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
    };
    let sketch_id = neutral_sketch_id(&placement);
    let sketch_entities: Vec<_> = [(11, 115, 9.0), (12, 116, 2.0)]
        .into_iter()
        .map(|(id, secondary, radius)| {
            crate::design::sketches::SketchEntity::new(
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch_id, id, secondary),
                sketch_id.clone(),
                SketchGeometry::circle(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::scalar::Length::new(radius).unwrap(),
                )
                .unwrap(),
            )
        })
        .collect();
    let mut curves = [
        stream_sketch_curve(31, 11, 115),
        stream_sketch_curve(32, 12, 116),
    ];
    for curve in &mut curves {
        curve.id = format!("{STREAM}:curve-{}", curve.primary_id);
        curve.owner_reference = Some(172);
    }
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: sketch_entities
            .iter()
            .map(|entity| {
                vec![crate::design::sketches::SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                }]
            })
            .collect::<Vec<_>>(),
        native_ref: None,
    }];
    let placements = [placement];
    let profile_curves = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::decode::operands::sketch_profiles::decode_profile_curve_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            scan,
            std::slice::from_ref(&profile_group),
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
        )
        .unwrap()
    });
    assert_eq!(profile_curves.len(), curve_selection_count);
    let resolution = SketchProfileResolution {
        entities: &entities,
        histories: &[],
        scope_histories: &ScopeHistories::default(),
        linear_tolerance: 1.0e-7,
        angular_tolerance: 1.0e-9,
        paths: EntitySelectionPathResolution {
            profile_curves: &profile_curves,
            operands: Operands::held(&[]),
            placements: &placements,
            curve_identities: &curves,
            sketches: &sketches,
            sketch_entities: &sketch_entities,
            spatial_sketches: &[],
            spatial_sketch_entities: &[],
        },
    };
    let scopes = [
        DesignParameterScope::try_empty(
            &format!("{STREAM}:scope#7"),
            DesignScopePayload::Loft(None),
            7,
        )
        .unwrap(),
        DesignParameterScope::try_empty(
            &format!("{STREAM}:scope#8"),
            DesignScopePayload::Revolve(None),
            8,
        )
        .unwrap(),
    ];
    let stored = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "operation": "new_body", "operation_offset": 1,
        "angle": 1.2, "angle_record_index": 20, "angle_offset": 2
    }))
    .unwrap();
    let mut revolutions = [Revolution {
        scope: &scopes[1],
        stored: &stored,
        group: profile_group.id.clone(),
        profile: None,
        inferred: false,
        axis_stored: false,
        axis: None,
        axis_sense: None,
        face_against: None,
        side_faces: None,
        elsewhere: false,
    }];
    let losses = crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &super::super::ProfileGeometryWork::new(),
            scan,
            std::slice::from_mut(&mut profile_group),
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
            &resolution,
            (&scopes, &mut revolutions),
        )
        .unwrap()
        .losses
    });
    let profile = revolutions[0]
        .profile
        .as_ref()
        .and_then(|profile| profile.planar().cloned());
    (losses, profile_group, sketch_id, profile, profile_curves)
}

#[test]
fn compact_profile_flags_are_retained_and_report_the_assumption() {
    for tail_length in [89, 93] {
        let (losses, group, _, _, _) = binding_with_regions(
            [0, 1],
            tail_length,
            None,
            DesignOperandRole::PROFILE,
            0,
            [0, 1, 1],
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.sketch-profile-flags-assumed"
        );
        let profile = group.sketch_profile.unwrap();
        assert_eq!(profile.record_index, 100);
        assert_eq!(profile.compact_tail_flags, Some([false, true]));
    }
}

#[test]
fn revolve_typed_profile_preserves_outer_and_hole() {
    let (losses, _, sketch, profile, _) = binding_with_regions(
        [0, 0],
        93,
        Some(&[(11, 115, true), (12, 116, false)]),
        DesignOperandRole::PROFILE,
        1,
        [0, 1, 1],
    );
    assert!(losses.is_empty());
    assert_eq!(
        profile,
        Some(
            PlanarProfileRef::sketch_regions(
                sketch,
                vec![SketchProfileRegion::loops(0, vec![1]).unwrap()],
            )
            .unwrap()
        )
    );
}

#[test]
fn revolve_counted_members_select_the_inner_atomic_region() {
    let (losses, _, sketch, profile, _) = binding_with_regions(
        [0, 0],
        93,
        Some(&[(12, 0, true)]),
        DesignOperandRole::PROFILE,
        0,
        [0, 2, 3],
    );
    assert!(losses.is_empty());
    let Some(PlanarProfileRef::SketchRegions {
        sketch: selected,
        regions,
    }) = profile
    else {
        panic!("selected atomic region");
    };
    assert_eq!(selected, sketch);
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one trimmed disc");
    };
    assert!(hole_boundaries.is_empty());
    assert!(!outer_boundary.is_empty());
    let inner = cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch, 12, 116);
    assert!(outer_boundary.iter().all(|use_| use_.entity == inner));
}
