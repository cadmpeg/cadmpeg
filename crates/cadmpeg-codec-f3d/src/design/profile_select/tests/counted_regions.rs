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
    let curves = [
        stream_sketch_curve(30, 100, 101),
        stream_sketch_curve(31, 200, 201),
    ];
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
            text_record_index: None,
            selection_unread: false,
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
            1.0e-7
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
                trimmed: &crate::design::trimmed_regions::TrimmedRegions::within(1.0e-7),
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
            1.0e-7,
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
            trimmed: &crate::design::trimmed_regions::TrimmedRegions::within(1.0e-7),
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
        1.0e-7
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
        1.0e-7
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
            text_record_index: None,
            selection_unread: false,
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

/// Sides 0 and 2 of the loop cross at (2, 2), so that the loop has two parts.
#[test]
fn a_ring_around_a_part_of_a_crossing_loop_is_not_the_loop() {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 0),
        stream_sketch_curve(31, 101, 0),
        stream_sketch_curve(32, 102, 0),
        stream_sketch_curve(33, 103, 0),
    ];
    let side = |primary: u64, geometry: SketchGeometry| {
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch_id, primary, 0),
            sketch_id.clone(),
            geometry,
        )
    };
    let line = |start: (f64, f64), end: (f64, f64)| {
        SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
    };
    // Half of a circle whose diameter is the first side, read as an ellipse.
    let half_ellipse =
        SketchGeometry::Curve(cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
            center: cadmpeg_ir::units::FinitePoint2::new(Point2::new(2.0, 2.0)).unwrap(),
            major: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [8.0_f64.sqrt(); 2]
                .map(|radius| cadmpeg_ir::scalar::PositiveLength::new(radius).unwrap()),
            range: Some([-0.75, 0.25].map(|half_turns| {
                cadmpeg_ir::scalar::Angle::new(half_turns * std::f64::consts::PI).unwrap()
            })),
        });
    let source = Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![(100..104)
            .map(|primary| SketchEntityUse {
                entity: neutral_sketch_curve_id(&sketch_id, primary, 0),
                reversed: false,
            })
            .collect()],
        native_ref: None,
    };
    let selects_loop = |first: &SketchGeometry, ring: &[(u32, [u32; 2])]| {
        let entities = [
            side(100, first.clone()),
            side(101, line((4.0, 4.0), (4.0, 0.0))),
            side(102, line((4.0, 0.0), (0.0, 4.0))),
            side(103, line((0.0, 4.0), (0.0, 0.0))),
        ];
        let members = ring
            .iter()
            .map(|(primary, piece)| region_member(*primary, false, *piece))
            .collect();
        let operand = sheet_metal_profile_operand(
            &placement,
            vec![DesignSketchProfileRegion {
                member_count_offset: 0,
                region_ordinal: 0,
                hole: false,
                members,
            }],
            Vec::new(),
        );
        let regions = resolved_sketch_profile_regions(
            "stream", &operand, &source, &curves, &entities, 1.0e-7,
        );
        let whole = vec![SketchProfileRegion::loops(0, vec![]).unwrap()];
        assert!(regions.is_none() || regions == Some(whole), "{regions:?}");
        regions.is_some()
    };
    let straight = line((0.0, 0.0), (4.0, 4.0));

    let part = [(100, [2, 2]), (101, [1, 1]), (102, [1, 2])];
    assert!(!selects_loop(&straight, &part));
    // The crossings of an ellipse are not read.
    assert!(!selects_loop(&half_ellipse, &part));

    let every_piece = [
        (100, [1, 2]),
        (100, [2, 2]),
        (101, [1, 1]),
        (102, [1, 2]),
        (102, [2, 2]),
    ];
    assert!(selects_loop(&straight, &every_piece));
    let every_curve = [(100, [2, 2]), (101, [1, 1]), (102, [1, 2]), (103, [1, 1])];
    assert!(selects_loop(&straight, &every_curve));
    // Only the crossing side divides side 0.
    let older_count = [(100, [2, 2]), (101, [1, 1])];
    assert!(selects_loop(&straight, &older_count));
}

type ScopeProfileBinder =
    fn(
        &cadmpeg_core::decode::DecodeContext<'_>,
        &ProfileGeometryWork,
        &[DesignParameterScope],
        &[DesignConstructionOperandGroup],
        &SketchProfileResolution<'_>,
    ) -> Result<super::super::BoundSketchSelections, cadmpeg_core::CodecError>;

/// Bind a square whose sides cross past its corners as the profile of the scope
/// at `scope_index`, and check that it resolves to one trimmed region.
#[track_caller]
fn assert_trimmed_square_region(scope_index: usize, bind: ScopeProfileBinder, feature: &str) {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 0),
        stream_sketch_curve(31, 101, 0),
        stream_sketch_curve(32, 102, 0),
        stream_sketch_curve(33, 103, 0),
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
    let mut scope = scopes(&operand)[scope_index].clone();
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
        let bound = bind(
            ctx,
            &profile_work,
            std::slice::from_ref(&scope),
            &[],
            &resolution,
        )
        .unwrap();
        assert!(bound.losses.is_empty(), "{:?}", bound.losses);
        let scope_slice = std::slice::from_mut(&mut scope);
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
                trimmed: &crate::design::trimmed_regions::TrimmedRegions::within(1.0e-7),
                linear_tolerance: 1.0e-7,
            },
        );
        let [selected] = scope_slice[0].profile_regions.as_slice() else {
            panic!("expected resolved {feature} region");
        };
        assert_eq!(selected.selected.sketch, sketch_id);
        let [region] = selected.selected.regions.as_slice() else {
            panic!("expected one {feature} region");
        };
        assert_eq!(region.outer.len(), 4);
        assert!(region.holes.is_empty());
        assert!(region.outer.iter().all(|usage| usage.fragment.is_some()));
    });
}

#[test]
fn base_flange_profile_bounded_by_intersecting_lines_resolves_to_sketch_region() {
    assert_trimmed_square_region(
        1,
        super::super::bind_sheet_metal_sketch_profiles,
        "BaseFlange",
    );
}

#[test]
fn sheet_metal_full_circle_hole_cut_across_zero_resolves() {
    let placement = placement();
    let sketch_id = neutral_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 0),
        stream_sketch_curve(31, 101, 0),
        stream_sketch_curve(32, 102, 0),
        stream_sketch_curve(33, 103, 0),
        stream_sketch_curve(34, 104, 0),
        stream_sketch_curve(35, 105, 0),
        stream_sketch_curve(36, 106, 0),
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
    let curves = [stream_sketch_curve(30, 100, 0)];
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
    assert_trimmed_square_region(2, super::super::bind_sweep_sketch_profiles, "Sweep");
}
