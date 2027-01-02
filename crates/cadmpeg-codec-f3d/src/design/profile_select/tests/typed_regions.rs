// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;

mod absent_curves;
mod compact_binding;
mod compact_exterior;
mod construction_rings;
mod kind_zero_rings;
mod lengthened_lines;
mod lone_regions;
mod lost_member_binding;
mod moved_divider;
mod new_body_sections;
mod own_rings;
mod placed_profile;
mod ring_before_cap;
mod separate_operands;
mod transition_rings;
pub(super) mod union_groups;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
};

#[test]
fn typed_profile_regions_preserve_holes_and_refuse_ambiguous_loops() {
    let mut group = group();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = [
        stream_sketch_curve(31, 11, 0),
        stream_sketch_curve(32, 12, 0),
        stream_sketch_curve(33, 13, 0),
    ];
    let entities: Vec<_> = [(11, 9.0), (12, 2.0), (13, 1.0)]
        .into_iter()
        .map(|(id, radius)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, id, 0),
                sketch_id.clone(),
                SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    let mut sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: entities
            .iter()
            .map(|entity| {
                vec![SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                }]
            })
            .collect::<Vec<_>>(),
        native_ref: None,
    }];
    let mut first = loop_selection(10, 0, &[11], true);
    let mut hole = loop_selection(10, 0, &[12], true).groups[0].region[0].clone();
    hole.outer = false;
    first.groups[0].region.push(hole);
    first.groups[0].region[1].entries[0].primary_id_offset = 633;
    first.identity_end_offset = first.lists_end().unwrap();
    let second = loop_selection(11, 1, &[13], true);
    let mut selections = [first, second];
    let resolve = |sketches: &[Sketch], selections: &[DesignProfileCurveSelection]| {
        let mut resolution =
            planar_resolution(&[], &placements, &curves, sketches, &entities).paths;
        resolution.profile_curves = selections;
        resolve_entity_selection_profile(&group, &resolution)
    };
    assert_eq!(
        resolve(&sketches, &selections),
        Some(crate::design::profiles::ProfileRef::Planar(
            crate::design::profiles::PlanarProfileRef::sketch_regions(
                sketch_id.clone(),
                vec![
                    SketchProfileRegion::loops(0, vec![1]).unwrap(),
                    SketchProfileRegion::loops(2, vec![]).unwrap()
                ]
            )
            .unwrap()
        ))
    );
    let mut path_resolution =
        planar_resolution(&[], &placements, &curves, &sketches, &entities).paths;
    path_resolution.profile_curves = &selections;
    assert!(super::super::resolve_profile_curve_path(&group, "stream", &path_resolution).is_none());
    let mut repeated = selections.clone();
    repeated[1].groups = repeated[0].groups.clone();
    repeated[1].identity_end_offset = repeated[0].identity_end_offset;
    assert_eq!(
        resolve(&sketches, &repeated),
        Some(crate::design::profiles::ProfileRef::Planar(
            crate::design::profiles::PlanarProfileRef::sketch_regions(
                sketch_id.clone(),
                vec![SketchProfileRegion::loops(0, vec![1]).unwrap()],
            )
            .unwrap()
        ))
    );
    selections[0].groups[0].region[1].entries[0].primary_id = 11;
    assert!(resolve(&sketches, &selections).is_none());
    selections[0].groups[0].region[1].entries[0].primary_id = 12;
    let mut profiles = sketches[0].profiles.clone();
    profiles.push(profiles[0].clone());
    sketches[0].profiles = profiles;
    assert!(resolve(&sketches, &selections).is_none());
}

#[test]
fn typed_profile_without_a_scope_placement_joins_the_container_its_scope_record_names() {
    let mut group = group();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let mut unscoped = placement();
    unscoped.scope_record_index = None;
    let sketch_id = neutral_sketch_id(&unscoped);
    let curves = [
        stream_sketch_curve(31, 11, 0),
        stream_sketch_curve(32, 12, 0),
    ];
    let entities: Vec<_> = [(11, 2.0), (12, 1.0)]
        .into_iter()
        .map(|(id, radius)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, id, 0),
                sketch_id.clone(),
                SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: entities
            .iter()
            .map(|entity| {
                vec![SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                }]
            })
            .collect::<Vec<_>>(),
        native_ref: None,
    }];
    let resolve = |placements: &[DesignSketchPlacement], containers: Vec<u32>| {
        let mut selections = [
            loop_selection(10, 0, &[11], true),
            loop_selection(11, 1, &[12], true),
        ];
        for selection in &mut selections {
            selection.scope_sketch_containers = containers.clone();
        }
        let mut resolution =
            planar_resolution(&[], placements, &curves, &sketches, &entities).paths;
        resolution.profile_curves = &selections;
        resolve_entity_selection_profile(&group, &resolution)
    };
    let expected = Some(crate::design::profiles::ProfileRef::Planar(
        crate::design::profiles::PlanarProfileRef::sketch_regions(
            sketch_id,
            vec![
                SketchProfileRegion::loops(0, vec![]).unwrap(),
                SketchProfileRegion::loops(1, vec![]).unwrap(),
            ],
        )
        .unwrap(),
    ));
    assert_eq!(resolve(&[unscoped.clone()], vec![41, 42]), expected);
    assert!(resolve(&[unscoped.clone()], vec![41]).is_none());
    assert!(resolve(&[unscoped.clone()], vec![]).is_none());
    let mut scoped = unscoped.clone();
    scoped.scope_record_index = Some(9);
    assert!(resolve(&[scoped], vec![42]).is_none());
    assert_eq!(resolve(&[placement()], vec![]), expected);
}

#[test]
fn compact_profile_loops_select_exact_subsets_and_the_full_profile_table() {
    const LINEAR_TOLERANCE: f64 = 1.0e-7;
    const ANGULAR_TOLERANCE: f64 = 1.0e-9;
    let mut group = group();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = [
        stream_sketch_curve(31, 11, 0),
        stream_sketch_curve(32, 12, 0),
        stream_sketch_curve(33, 13, 0),
    ];
    let entities: Vec<_> = [(11, 9.0), (12, 2.0), (13, 1.0)]
        .into_iter()
        .map(|(id, radius)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, id, 0),
                sketch_id.clone(),
                SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: entities
            .iter()
            .map(|entity| {
                vec![SketchEntityUse {
                    entity: entity.id().clone(),
                    reversed: false,
                }]
            })
            .collect::<Vec<_>>(),
        native_ref: None,
    }];

    let mut first = loop_selection(10, 0, &[13], true);
    let mut second = loop_selection(11, 1, &[11], true);
    for value in [&mut first, &mut second] {
        value.groups[0].region[0].entries[0].primary_id_offset -= 40;
        value.identity_end_offset -= 40;
    }
    let resolve = |selections: &[DesignProfileCurveSelection]| {
        let mut resolution =
            planar_resolution(&[], &placements, &curves, &sketches, &entities).paths;
        resolution.profile_curves = selections;
        super::super::compact_profile_loop_selection(&group, &resolution)
    };
    let expected = |indices: Vec<u32>| {
        Some(crate::design::profiles::ProfileRef::Planar(
            crate::design::profiles::PlanarProfileRef::sketch_regions(
                sketch_id.clone(),
                indices
                    .into_iter()
                    .map(|index| {
                        crate::design::profiles::SketchProfileRegion::loops(index, vec![]).unwrap()
                    })
                    .collect(),
            )
            .unwrap(),
        ))
    };
    let mut selections = [first, second];
    assert_eq!(resolve(&selections), expected(vec![2, 0]));
    let mut path_resolution =
        planar_resolution(&[], &placements, &curves, &sketches, &entities).paths;
    path_resolution.profile_curves = &selections;
    assert!(resolve_entity_selection_profile(&group, &path_resolution).is_none());
    assert!(super::super::resolve_profile_curve_path(&group, "stream", &path_resolution).is_none());
    let mut arrangement_selections = selections.clone();
    arrangement_selections[1].groups[0].region[0].entries[0].primary_id = 13;
    assert_eq!(resolve(&arrangement_selections), expected(vec![2]));
    let mut arrangement_resolution = path_resolution;
    arrangement_resolution.profile_curves = &arrangement_selections;
    let work = ProfileGeometryWork::new();
    let scope_histories = ScopeHistories::default();
    crate::test_support::with_decode_context(|ctx| {
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: LINEAR_TOLERANCE,
            angular_tolerance: ANGULAR_TOLERANCE,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        assert!(super::super::resolve_profile_curve_arrangement_regions(
            &group,
            &arrangement_resolution,
            scoped,
            super::super::ArrangementReading {
                allow_assumptions: true,
                unions: true,
            },
        )
        .unwrap()
        .is_none());
    });
    assert!(work.losses().is_empty());
    let mut holed = selections.clone();
    let mut hole = loop_selection(11, 1, &[12], false)
        .groups
        .remove(0)
        .region
        .remove(0);
    hole.entries[0].primary_id_offset =
        holed[1].groups[0].region[0].entries[0].primary_id_offset + 45;
    holed[1].groups[0].region.push(hole);
    holed[1].identity_end_offset = holed[1].lists_end().unwrap();
    assert_eq!(
        resolve(&holed),
        Some(crate::design::profiles::ProfileRef::Planar(
            crate::design::profiles::PlanarProfileRef::sketch_regions(
                sketch_id.clone(),
                vec![
                    SketchProfileRegion::loops(2, vec![]).unwrap(),
                    SketchProfileRegion::loops(0, vec![1]).unwrap(),
                ],
            )
            .unwrap(),
        )),
    );
    let mut third = loop_selection(11, 1, &[12], true).groups.remove(0);
    third.region[0].entries[0].primary_id_offset = selections[1].identity_end_offset + 12;
    selections[1].groups.push(third);
    selections[1].identity_end_offset = selections[1].lists_end().unwrap();
    assert_eq!(resolve(&selections), expected(vec![2, 0, 1]));
    selections[1].groups[1].region[0].entries[0].entry_fields[1] = 2;
    assert!(resolve(&selections).is_none());
    selections[1].groups[1].region[0].entries[0].entry_fields[1] = 1;
    selections[1].groups[1].region[0].entries[0].primary_id = 99;
    assert!(resolve(&selections).is_none());
    selections[1].groups[1].region[0].entries[0].primary_id = 12;
    let mut descendant = selections[1].groups[0].region.clone();
    descendant[0].entries[0].primary_id_offset = selections[0].identity_end_offset + 12;
    selections[0].groups[0].further.push(descendant);
    selections[0].identity_end_offset = selections[0].lists_end().unwrap();
    assert!(selections[0].valid_layout());
    assert!(resolve(&selections).is_none());
}

fn two_circle_profile_fixture() -> (
    DesignConstructionOperandGroup,
    [DesignSketchPlacement; 1],
    SketchId,
    [SketchCurveIdentity; 2],
    Vec<SketchEntity>,
    [Sketch; 1],
) {
    let mut group = group();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = [
        stream_sketch_curve(31, 11, 0),
        stream_sketch_curve(32, 12, 0),
    ];
    let entities: Vec<_> = [(11, 2.0), (12, 1.0)]
        .into_iter()
        .map(|(id, x)| {
            SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, id, 0),
                sketch_id.clone(),
                SketchGeometry::circle(Point2::new(x * 10.0, 0.0), Length::new(1.0).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    let sketches = [crate::design::test_support::sketch_of_loops(
        sketch_id.clone(),
        entities
            .iter()
            .map(|entity| vec![entity.id().clone()])
            .collect(),
    )];
    (group, placements, sketch_id, curves, entities, sketches)
}

#[test]
fn a_selection_with_a_curve_without_an_entity_names_its_other_curves() {
    let (group, placements, sketch_id, curves, entities, sketches) = two_circle_profile_fixture();
    let selections = [
        loop_selection(10, 0, &[11], true),
        loop_selection(11, 1, &[12], true),
    ];
    let mut resolution = planar_resolution(&[], &placements, &curves, &sketches, &entities[..1]);
    resolution.paths.profile_curves = &selections;
    assert!(resolve_entity_selection_profile(&group, &resolution.paths).is_none());
    let (sketch, named) = super::super::named_curves::named_curves(&group, &resolution).unwrap();
    assert_eq!(sketch, sketch_id);
    assert!(named.contains(entities[0].id()));
}

fn typed_region_scope(
    regions: &[serde_json::Value],
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    typed_part_scope(regions, &[])
}

/// As [`typed_region_scope`], where the regions are divided into `parts`.
fn typed_part_scope(
    regions: &[serde_json::Value],
    parts: &[serde_json::Value],
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
    };
    let operand: DesignSketchProfileOperand = cadmpeg_core::serde_erase::json::from_value(
        cadmpeg_core::json!({
            "scope_reference_ordinal": 0, "record_index": 10, "byte_offset": 10,
            "class_tag": "343", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
            "asset_id_offset": 20, "entity_id": "Sketch_42", "entity_suffix": 42,
            "entity_reference_offset": 100, "paired_class_tag": "265", "paired_byte_offset": 200,
            "region_selection": {
                "record_index": 13, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
                "regions": regions, "atomic_regions": parts,
                "companion_class_tag": "260", "companion_byte_offset": 700,
            }
        }),
    )
    .unwrap();
    let mut scope = DesignParameterScope::try_empty(
        "stream:scope#7",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..Default::default()
        })),
        7,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.previous_history_state_id_offset = Some(78);
        })
        .unwrap();
    scope
}

fn bind_typed_region(
    shapes: &[(u64, SketchGeometry)],
    profile: &[u64],
    states: Vec<crate::test_support::history::State>,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    travel: Option<crate::design::extrude_travel::TravelSides>,
    linear_tolerance: f64,
) -> (
    crate::design::profiles::ProfileRef,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let work = ProfileGeometryWork::new();
    bind_changed_region(
        &work,
        shapes,
        profile,
        states,
        scope,
        linear_tolerance,
        |extrusion| {
            if let Some(sides) = travel {
                extrusion.travel.sides = sides;
            }
        },
    )
}

fn bind_changed_region(
    work: &ProfileGeometryWork,
    shapes: &[(u64, SketchGeometry)],
    profile: &[u64],
    states: Vec<crate::test_support::history::State>,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    linear_tolerance: f64,
    change: impl FnOnce(&mut crate::design::extrusions::Extrusion<'_>),
) -> (
    crate::design::profiles::ProfileRef,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let shapes = (shapes, &[][..]);
    bind_changed_sketch(
        work,
        shapes,
        profile,
        states,
        scope,
        linear_tolerance,
        change,
    )
}

/// As [`bind_changed_region`], where the curves `construction` are construction
/// geometry.
fn bind_changed_sketch(
    work: &ProfileGeometryWork,
    (shapes, construction): (&[(u64, SketchGeometry)], &[u64]),
    profile: &[u64],
    states: Vec<crate::test_support::history::State>,
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    linear_tolerance: f64,
    change: impl FnOnce(&mut crate::design::extrusions::Extrusion<'_>),
) -> (
    crate::design::profiles::ProfileRef,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::design::profile_select::{
        bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
        SketchCurveSelectionResolution,
    };
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};

    let placements = [placement()];
    let sketch_id = neutral_sketch_id(&placements[0]);
    let curves = (1..)
        .zip(shapes)
        .map(|(record, (id, _))| stream_sketch_curve(record, *id, 0))
        .collect::<Vec<_>>();
    let entities = shapes
        .iter()
        .map(|(id, geometry)| {
            let mut entity = SketchEntity::new(
                neutral_sketch_curve_id(&sketch_id, *id, 0),
                sketch_id.clone(),
                geometry.clone(),
            );
            entity.construction = construction.contains(id);
            entity
        })
        .collect::<Vec<_>>();
    let sketches = [Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![profile
            .iter()
            .map(|id| SketchEntityUse {
                entity: neutral_sketch_curve_id(&sketch_id, *id, 0),
                reversed: false,
            })
            .collect()],
    }];
    let histories = [crate::test_support::history::history(
        "stream:history".into(),
        0,
        None,
        false,
        states,
    )];
    let mut extrusion = crate::test_support::extrusion::new_body(
        scope,
        ProfileRef::Planar(PlanarProfileRef::Sketch(sketch_id)),
    );
    change(&mut extrusion);
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &crate::design::scope_members::ScopeGroups::of(&[]),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &[],
                        placements: &placements,
                        curve_identities: &curves,
                        sketches: &sketches,
                        sketch_entities: &entities,
                        spatial_sketches: &[],
                        spatial_sketch_entities: &[],
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &ScopeHistories::default(),
                    linear_tolerance,
                    angular_tolerance: 1.0e-9,
                    profile_work: work,
                    ctx,
                },
            },
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
    })
    .unwrap();
    (extrusion.profile, extrusion.inferred, losses)
}
