// SPDX-License-Identifier: Apache-2.0
//! The regions of a counted profile-region selection.

use super::*;
use crate::records::feature::emboss::{DesignEmbossConstruction, DesignEmbossControlWords};
use crate::records::feature::scope::{
    DesignBaseFlangeScope, DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
    DesignScopePayloadMut, DesignSweepScope,
};
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;

/// A scope of each kind that holds a sketch profile operand.
fn scopes(operand: &DesignSketchProfileOperand) -> [DesignParameterScope; 4] {
    let scope =
        |payload: DesignScopePayload| DesignParameterScope::empty("stream:scope", payload, 7);
    let owner = |value| crate::records::identity::Located { value, offset: 0 };
    let mut emboss = scope(DesignScopePayload::Emboss(None));
    if let DesignScopePayloadMut::Emboss(slot) = emboss.payload_mut() {
        *slot = Some(DesignEmbossConstruction {
            control_words: DesignEmbossControlWords::One([0]),
            native_pair: None,
            additional_native_pairs: None,
            depth_owner: owner(90),
            auxiliary_group: owner(91),
            horizontal_owner: owner(92),
            rotation_owner: owner(93),
            face_group: owner(94),
            vertical_owner: owner(95),
            profile_group: owner(96),
            sketch_profile: Some(operand.clone()),
        });
    }
    [
        scope(DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand.clone()),
            ..DesignExtrudeScope::default()
        }))),
        scope(DesignScopePayload::BaseFlange(Some(
            DesignBaseFlangeScope {
                base_flange_profile: Some(operand.clone()),
                ..DesignBaseFlangeScope::default()
            },
        ))),
        scope(DesignScopePayload::Sweep(Some(DesignSweepScope {
            sweep_profile: Some(operand.clone()),
            ..DesignSweepScope::default()
        }))),
        emboss,
    ]
}

#[test]
fn planar_profile_regions_resolve_by_persistent_curve_members() {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = [curve(30, 100, 101), curve(31, 200, 201)];
    let first_entity = neutral_sketch_curve_id(&sketch, 100, 101);
    let second_entity = neutral_sketch_curve_id(&sketch, 200, 201);
    let sketch_entities = [
        SketchEntity::new(
            first_entity.clone(),
            sketch.clone(),
            SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        SketchEntity::new(
            second_entity.clone(),
            sketch.clone(),
            SketchGeometry::line(Point2::new(0.0, 1.0), Point2::new(1.0, 1.0)).unwrap(),
        ),
    ];
    let mut source = Sketch {
        id: sketch.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![
            vec![SketchEntityUse {
                entity: first_entity.clone(),
                reversed: false,
            }],
            vec![SketchEntityUse {
                entity: second_entity.clone(),
                reversed: false,
            }],
        ],
        native_ref: None,
    };
    let operand = DesignSketchProfileOperand::try_new(
        crate::records::topology::sketch_profile::DesignSketchProfileOperandDraft {
            sketch_absent: false,
            scope_reference_ordinal: 0,
            record_index: 10,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("300".to_owned())
                .unwrap(),
            asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 32,
            entity_id: placement.entity_id,
            entity_reference_offset: 80,
            compact_tail_flags: None,
            region_selection: Some(DesignSketchProfileRegionSelection {
                atomic_regions: Vec::new(),
                record_index: 11,
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("301".to_owned())
                    .unwrap(),
                region_count_offset: 0,
                regions: vec![
                    DesignSketchProfileRegion {
                        member_count_offset: 0,
                        region_ordinal: 0,
                        hole: false,
                        members: vec![profile_region_member(200)],
                    },
                    DesignSketchProfileRegion {
                        member_count_offset: 0,
                        region_ordinal: 1,
                        hole: false,
                        members: vec![profile_region_member(100)],
                    },
                ],
                companion_class_tag: crate::records::references::DesignClassTag::try_from(
                    "302".to_owned(),
                )
                .unwrap(),
                companion_byte_offset: 0,
            }),
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "303".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 160,
        },
    )
    .unwrap();

    assert_eq!(
        resolved_sketch_profile_regions(
            "stream",
            &operand,
            &source,
            &curves,
            &sketch_entities,
            false
        ),
        Some(vec![
            SketchProfileRegion::loops(1, vec![]).unwrap(),
            SketchProfileRegion::loops(0, vec![]).unwrap(),
        ])
    );

    let outer = |region: &cadmpeg_ir::design::selection::SketchRegion| {
        assert!(region.holes.is_empty());
        region
            .outer
            .iter()
            .map(|usage| usage.entity.clone())
            .collect::<Vec<_>>()
    };
    for scope in scopes(&operand) {
        let mut scopes = [scope];
        let placements = [super::placement()];
        crate::history::swept_selections::bind_operand_regions(
            &mut scopes,
            &crate::history::swept_selections::OperandSources {
                groups: &[],
                faces: &[],
                profiles: &std::collections::HashMap::new(),
                loft_sections: &std::collections::HashMap::new(),
                placements: &placements,
                curves: &curves,
                sketches: std::slice::from_ref(&source),
                spatial_sketches: &[],
                entities: &sketch_entities,
                arrangements: &cadmpeg_ir::design::regions::Arrangements::default(),
                linear_tolerance: 1.0e-7,
            },
        );
        let [bound] = scopes[0].profile_regions.as_slice() else {
            panic!(
                "expected the regions of one operand of {:?}",
                scopes[0].kind()
            )
        };
        assert_eq!(bound.record_index, 10);
        assert_eq!(bound.selected.sketch, sketch);
        assert_eq!(
            bound.selected.regions.iter().map(outer).collect::<Vec<_>>(),
            [[second_entity.clone()], [first_entity.clone()]]
        );
    }

    let one_region = |holes: [bool; 2]| {
        let mut operand = operand.clone();
        let selection = operand.region_selection.as_mut().expect("region selection");
        for (region, hole) in selection.regions.iter_mut().zip(holes) {
            region.region_ordinal = 0;
            region.hole = hole;
        }
        resolved_sketch_profile_regions(
            "stream",
            &operand,
            &source,
            &curves,
            &sketch_entities,
            false,
        )
    };
    assert_eq!(
        one_region([false, true]),
        Some(vec![SketchProfileRegion::loops(1, vec![0]).unwrap()])
    );
    assert_eq!(
        one_region([true, false]),
        Some(vec![SketchProfileRegion::loops(0, vec![1]).unwrap()])
    );
    assert_eq!(one_region([true, true]), None);
    assert_eq!(one_region([false, false]), None);

    let mut holed = operand.clone();
    let selection = holed.region_selection.as_mut().expect("region selection");
    for (region, hole) in selection.regions.iter_mut().zip([false, true]) {
        region.region_ordinal = 0;
        region.hole = hole;
    }
    let mut extrude = [scopes(&holed)[0].clone()];
    let placements = [super::placement()];
    crate::history::swept_selections::bind_operand_regions(
        &mut extrude,
        &crate::history::swept_selections::OperandSources {
            groups: &[],
            faces: &[],
            profiles: &std::collections::HashMap::new(),
            loft_sections: &std::collections::HashMap::new(),
            placements: &placements,
            curves: &curves,
            sketches: std::slice::from_ref(&source),
            spatial_sketches: &[],
            entities: &sketch_entities,
            arrangements: &cadmpeg_ir::design::regions::Arrangements::default(),
            linear_tolerance: 1.0e-7,
        },
    );
    let [bound] = extrude[0].profile_regions.as_slice() else {
        panic!("expected the regions of the Extrude operand")
    };
    let [region] = bound.selected.regions.as_slice() else {
        panic!("expected one region")
    };
    let entities = |ring: &[cadmpeg_ir::design::selection::BoundaryUse]| {
        ring.iter()
            .map(|usage| usage.entity.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        entities(&region.outer),
        std::slice::from_ref(&second_entity)
    );
    assert_eq!(
        region
            .holes
            .iter()
            .map(|hole| entities(hole))
            .collect::<Vec<_>>(),
        [[first_entity.clone()]]
    );

    let mut mixed_region = operand.clone();
    mixed_region
        .region_selection
        .as_mut()
        .expect("region selection")
        .regions[0]
        .members
        .push(profile_region_member(100));
    assert!(resolved_sketch_profile_regions(
        "stream",
        &mixed_region,
        &source,
        &curves,
        &sketch_entities,
        false
    )
    .is_none());

    source.profiles[1].push(SketchEntityUse {
        entity: first_entity,
        reversed: false,
    });
    source.profiles[0].push(SketchEntityUse {
        entity: second_entity,
        reversed: false,
    });
    assert!(resolved_sketch_profile_regions(
        "stream",
        &operand,
        &source,
        &curves,
        &sketch_entities,
        false
    )
    .is_none());
}

fn region_member(
    curve_primary_id: u32,
    reversed: bool,
    piece: [u32; 2],
) -> DesignSketchProfileRegionMember {
    DesignSketchProfileRegionMember {
        kind: 2,
        kind_offset: 0,
        curve_primary_id: std::num::NonZeroU32::new(curve_primary_id).expect("curve identity"),
        curve_primary_id_offset: 0,
        curve_secondary_id: None,
        incidence_flag: reversed,
        incidence_values: piece.map(|value| {
            crate::records::topology::sketch_profile::DesignRegionIncidence::try_from(value)
                .unwrap()
        }),
        incidence_words_offset: 0,
    }
}

fn sheet_metal_profile_operand(
    placement: &DesignSketchPlacement,
    regions: Vec<DesignSketchProfileRegion>,
    atomic_regions: Vec<crate::records::topology::sketch_profile::DesignSketchProfileAtomicRegion>,
) -> DesignSketchProfileOperand {
    DesignSketchProfileOperand::try_new(
        crate::records::topology::sketch_profile::DesignSketchProfileOperandDraft {
            sketch_absent: false,
            scope_reference_ordinal: 0,
            record_index: 10,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("300".to_owned())
                .unwrap(),
            asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 32,
            entity_id: placement.entity_id.clone(),
            entity_reference_offset: 80,
            compact_tail_flags: None,
            region_selection: Some(DesignSketchProfileRegionSelection {
                atomic_regions,
                record_index: 11,
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("301".to_owned())
                    .unwrap(),
                region_count_offset: 0,
                regions,
                companion_class_tag: crate::records::references::DesignClassTag::try_from(
                    "302".to_owned(),
                )
                .unwrap(),
                companion_byte_offset: 0,
            }),
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "303".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 160,
        },
    )
    .unwrap()
}

#[test]
fn base_flange_profile_bounded_by_intersecting_lines_resolves_to_sketch_region() {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [
        curve(30, 100, 0),
        curve(31, 101, 0),
        curve(32, 102, 0),
        curve(33, 103, 0),
    ];
    let entities = [
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 100, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(-1.0, 0.0), Point2::new(11.0, 0.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 101, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(10.0, -1.0), Point2::new(10.0, 11.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 102, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(11.0, 10.0), Point2::new(-1.0, 10.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 103, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(0.0, 11.0), Point2::new(0.0, -1.0)).unwrap(),
        ),
    ];
    let source = Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let operand = sheet_metal_profile_operand(
        &placement,
        vec![DesignSketchProfileRegion {
            member_count_offset: 0,
            region_ordinal: 0,
            hole: false,
            members: vec![
                region_member(100, false, [2, 3]),
                region_member(101, false, [2, 3]),
                region_member(102, false, [2, 3]),
                region_member(103, false, [2, 3]),
            ],
        }],
        Vec::new(),
    );
    let mut base_flange = scopes(&operand)[1].clone();
    crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let placements = [placement];
        let resolution = super::planar_resolution(
            &[],
            &placements,
            &curves,
            std::slice::from_ref(&source),
            &entities,
        );
        let bound = super::super::bind_sheet_metal_sketch_profiles(
            ctx,
            &profile_work,
            std::slice::from_ref(&base_flange),
            &[],
            &resolution,
        )
        .unwrap();
        assert!(bound.losses.is_empty(), "{:?}", bound.losses);
        let scope_slice = std::slice::from_mut(&mut base_flange);
        crate::history::swept_selections::bind_operand_regions(
            scope_slice,
            &crate::history::swept_selections::OperandSources {
                groups: &[],
                faces: &[],
                profiles: &bound.profiles,
                loft_sections: &bound.loft_sections,
                placements: &placements,
                curves: &curves,
                sketches: std::slice::from_ref(&source),
                spatial_sketches: &[],
                entities: &entities,
                arrangements: &cadmpeg_ir::design::regions::Arrangements::default(),
                linear_tolerance: 1.0e-7,
            },
        );
        let [selected] = scope_slice[0].profile_regions.as_slice() else {
            panic!("expected resolved BaseFlange region");
        };
        assert_eq!(selected.selected.sketch, sketch_id);
        let [region] = selected.selected.regions.as_slice() else {
            panic!("expected one BaseFlange region");
        };
        assert_eq!(region.outer.len(), 4);
        assert!(region.holes.is_empty());
        assert!(region.outer.iter().all(|usage| usage.fragment.is_some()));
    });
}

#[test]
fn sheet_metal_full_circle_hole_cut_across_zero_resolves() {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [
        curve(30, 100, 0),
        curve(31, 101, 0),
        curve(32, 102, 0),
        curve(33, 103, 0),
        curve(34, 104, 0),
        curve(35, 105, 0),
        curve(36, 106, 0),
    ];
    let circle_id = neutral_sketch_curve_id(&sketch_id, 104, 0);
    let entities = [
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 100, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(-10.0, -10.0), Point2::new(10.0, -10.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 101, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(10.0, -10.0), Point2::new(10.0, 10.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 102, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(10.0, 10.0), Point2::new(-10.0, 10.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 103, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(-10.0, 10.0), Point2::new(-10.0, -10.0)).unwrap(),
        ),
        SketchEntity::new(
            circle_id.clone(),
            sketch_id.clone(),
            SketchGeometry::circle(
                Point2::new(0.0, 0.0),
                cadmpeg_ir::scalar::Length::new(5.0).unwrap(),
            )
            .unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 105, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(-4.0, 3.0), Point2::new(4.0, 3.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 106, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(-4.0, -3.0), Point2::new(4.0, -3.0)).unwrap(),
        ),
    ];
    let source = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let operand = sheet_metal_profile_operand(
        &placement,
        vec![
            DesignSketchProfileRegion {
                member_count_offset: 0,
                region_ordinal: 0,
                hole: false,
                members: vec![
                    region_member(100, false, [1, 1]),
                    region_member(101, false, [1, 1]),
                    region_member(102, false, [1, 1]),
                    region_member(103, false, [1, 1]),
                ],
            },
            DesignSketchProfileRegion {
                member_count_offset: 0,
                region_ordinal: 0,
                hole: true,
                members: vec![region_member(104, true, [1, 1])],
            },
        ],
        Vec::new(),
    );
    let base_flange = scopes(&operand)[1].clone();
    crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let placements = [placement];
        let resolution = super::planar_resolution(
            &[],
            &placements,
            &curves,
            std::slice::from_ref(&source),
            &entities,
        );
        let bound = super::super::bind_sheet_metal_sketch_profiles(
            ctx,
            &profile_work,
            &[base_flange],
            &[],
            &resolution,
        )
        .unwrap();
        assert!(bound.losses.is_empty(), "{:?}", bound.losses);
        let Some(crate::design::profiles::PlanarProfileRef::SketchRegions { regions, .. }) =
            bound.profiles.get(&("stream".to_owned(), 10))
        else {
            panic!("expected resolved circle-hole BaseFlange region");
        };
        assert_eq!(regions.len(), 1);
    });
}

#[test]
fn unresolved_base_flange_profile_emits_region_unresolved_loss() {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [curve(30, 100, 0)];
    let entities = [SketchEntity::new(
        neutral_sketch_curve_id(&sketch_id, 100, 0),
        sketch_id.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    )];
    let source = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let operand = sheet_metal_profile_operand(
        &placement,
        vec![DesignSketchProfileRegion {
            member_count_offset: 0,
            region_ordinal: 0,
            hole: false,
            members: vec![region_member(999, false, [1, 1])],
        }],
        Vec::new(),
    );
    let base_flange = scopes(&operand)[1].clone();
    crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let placements = [placement];
        let resolution = super::planar_resolution(
            &[],
            &placements,
            &curves,
            std::slice::from_ref(&source),
            &entities,
        );
        let bound = super::super::bind_sheet_metal_sketch_profiles(
            ctx,
            &profile_work,
            &[base_flange],
            &[],
            &resolution,
        )
        .unwrap();
        assert!(bound.profiles.is_empty());
        assert_eq!(bound.losses.len(), 1);
        assert_eq!(
            bound.losses[0].code,
            crate::loss::F3dLossCode::FeatureProfileRegionUnresolved.kind()
        );
    });
}

#[test]
fn sweep_sketch_profile_selection_binds_trimmed_region() {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [
        curve(30, 100, 0),
        curve(31, 101, 0),
        curve(32, 102, 0),
        curve(33, 103, 0),
    ];
    let entities = [
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 100, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(-1.0, 0.0), Point2::new(11.0, 0.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 101, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(10.0, -1.0), Point2::new(10.0, 11.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 102, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(11.0, 10.0), Point2::new(-1.0, 10.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, 103, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(0.0, 11.0), Point2::new(0.0, -1.0)).unwrap(),
        ),
    ];
    let source = Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let operand = sheet_metal_profile_operand(
        &placement,
        vec![DesignSketchProfileRegion {
            member_count_offset: 0,
            region_ordinal: 0,
            hole: false,
            members: vec![
                region_member(100, false, [2, 3]),
                region_member(101, false, [2, 3]),
                region_member(102, false, [2, 3]),
                region_member(103, false, [2, 3]),
            ],
        }],
        Vec::new(),
    );
    let mut sweep = scopes(&operand)[2].clone();
    crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let placements = [placement];
        let resolution = super::planar_resolution(
            &[],
            &placements,
            &curves,
            std::slice::from_ref(&source),
            &entities,
        );
        let bound = super::super::bind_sweep_sketch_profiles(
            ctx,
            &profile_work,
            std::slice::from_ref(&sweep),
            &[],
            &resolution,
        )
        .unwrap();
        assert!(bound.losses.is_empty(), "{:?}", bound.losses);
        let scope_slice = std::slice::from_mut(&mut sweep);
        crate::history::swept_selections::bind_operand_regions(
            scope_slice,
            &crate::history::swept_selections::OperandSources {
                groups: &[],
                faces: &[],
                profiles: &bound.profiles,
                loft_sections: &bound.loft_sections,
                placements: &placements,
                curves: &curves,
                sketches: std::slice::from_ref(&source),
                spatial_sketches: &[],
                entities: &entities,
                arrangements: &cadmpeg_ir::design::regions::Arrangements::default(),
                linear_tolerance: 1.0e-7,
            },
        );
        let [selected] = scope_slice[0].profile_regions.as_slice() else {
            panic!("expected resolved Sweep region");
        };
        assert_eq!(selected.selected.sketch, sketch_id);
        let [region] = selected.selected.regions.as_slice() else {
            panic!("expected one Sweep region");
        };
        assert_eq!(region.outer.len(), 4);
        assert!(region.holes.is_empty());
        assert!(region.outer.iter().all(|usage| usage.fragment.is_some()));
    });
}
