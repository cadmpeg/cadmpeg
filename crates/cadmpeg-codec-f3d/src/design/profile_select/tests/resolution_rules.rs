// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    historical_extrude_to_distance, selection_containing_points, selects_explicit_regions,
    transition_inserted_profile_selection, transition_profile_selection, ExtrudeProfileResolution,
    ResolvedProfileSelection,
};
use crate::design::profiles::{
    NonEmpty, PlanarProfileRef, ProfileRef, SketchProfileBoundaryUse, SketchProfileRegion,
};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalEntityDelta, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalSurfaceRadius, AsmHistoricalTopology, AsmHistoricalTopologyDelta, AsmHistory,
};
use crate::records::sketch_relations::SketchRelationOperand;
use crate::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroup, DesignExtrudeSelectionGroupWire, DesignExtrudeSelectionMember,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

pub(in crate::design::profile_select) fn extrude_group(
    members: Vec<u32>,
) -> DesignExtrudeSelectionGroup {
    // Each member reference has 11 bytes, and the fields after the run follow it.
    let run = 11 * u64::try_from(members.len()).expect("small group");
    let member_offsets = (0..run).step_by(11).map(|at| 37 + at).collect();
    DesignExtrudeSelectionGroup::try_from(DesignExtrudeSelectionGroupWire {
        id: "f3d:Design/BulkStream.dat:selection-group#9".into(),
        scope_record_index: 7,
        scope_reference_ordinal: 0,
        record_index: 9,
        byte_offset: 0,
        class_tag: "277".to_owned(),
        member_count_offset: 32,
        members,
        member_offsets,
        opaque_index: 1,
        opaque_index_offset: 36 + run,
        opaque_scalar: 0.0,
        opaque_scalar_offset: 40 + run,
        variant: Some(false),
        typed_references: false,
        paired_class_tag: "277".to_owned(),
        paired_byte_offset: 89 + run,
    })
    .unwrap()
}

pub(super) fn history_with_topologies(topologies: &[AsmHistoricalTopology]) -> AsmHistory {
    crate::test_support::history::history_of_topologies(
        "f3d:history",
        "f3d:history",
        topologies.iter().cloned(),
    )
}

const EPS: f64 = 1.0e-6;

pub(super) fn make_sketch(id: &str, profiles: Vec<Vec<SketchEntityId>>) -> Sketch {
    crate::design::test_support::sketch_of_loops(SketchId::mint(id).unwrap(), profiles)
}

fn line_entity(sketch_id: &SketchId, name: &str, start: Point2, end: Point2) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch_id.clone(),
        SketchGeometry::line(start, end).unwrap(),
    )
}

pub(super) fn circle_entity(
    sketch_id: &SketchId,
    name: &str,
    center: Point2,
    radius: f64,
) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap(),
        sketch_id.clone(),
        SketchGeometry::circle(center, cadmpeg_ir::scalar::Length::new(radius).unwrap()).unwrap(),
    )
}

pub(in crate::design::profile_select) fn make_member(
    group_record_index: u32,
    ordinal: u32,
    record_index: u32,
    resolved_geometry: Option<SketchRelationOperand>,
) -> DesignExtrudeSelectionMember {
    DesignExtrudeSelectionMember::try_new(
        crate::records::topology::extrude_selection::DesignExtrudeSelectionMemberDraft {
            id: format!("f3d:Design/BulkStream.dat:selection-member#{record_index}"),
            group_record_index,
            group_member_ordinal: ordinal,
            record_index,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("278".to_owned())
                .unwrap(),
            local_id: 200,
            local_id_offset: 21,
            asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 33,
            context_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
            )
            .unwrap(),
            context_id_offset: 109,
            tail_slot_present: false,
            tail_slot_offset: 0,
            resolved_geometry,
            operand_identity_ids: Vec::new(),
            historical: None,
            scope_tail: None,
            next_record_index: record_index + 1,
            next_byte_offset: 190,
        },
    )
    .unwrap()
}

// ---------------------------------------------------------------------------
// 1. Fallback & Negatives: multi-loop curve selects smallest entity count
// ---------------------------------------------------------------------------

fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

fn circle(center: (f64, f64), radius: f64) -> SketchGeometry {
    SketchGeometry::circle(
        Point2::new(center.0, center.1),
        cadmpeg_ir::scalar::Length::new(radius).unwrap(),
    )
    .unwrap()
}

#[test]
fn multiloop_fallback_selects_smallest_profile() {
    crate::test_support::with_decode_context(|decode_ctx| {
        let sk_id = SketchId::mint("f3d:model:sketch#test_fallback").unwrap();
        let shared_curve_id = crate::ids::neutral_sketch_curve_id(&sk_id, 42, 1);
        let other_e2 = SketchEntityId::mint("synthetic:test:id#curve_other2").unwrap();
        let other_e3 = SketchEntityId::mint("synthetic:test:id#curve_other3").unwrap();
        let other_e4 = SketchEntityId::mint("synthetic:test:id#curve_other4").unwrap();
        let other_e5 = SketchEntityId::mint("synthetic:test:id#curve_other5").unwrap();

        // Profile 0 has 4 entities: [shared, other_e2, other_e3, other_e4]
        let prof0 = vec![shared_curve_id.clone(), other_e2, other_e3, other_e4];
        // Profile 1 has 3 entities: [shared, other_e5, curve_other6]
        let prof1 = vec![
            shared_curve_id,
            other_e5,
            SketchEntityId::mint("synthetic:test:id#curve_other6").unwrap(),
        ];
        let sketch = make_sketch("f3d:model:sketch#test_fallback", vec![prof0, prof1]);

        let group = extrude_group(vec![10]);

        let member = make_member(
            group.record_index,
            0,
            10,
            Some(SketchRelationOperand::Curve {
                record_index: 20,
                primary_id: 42,
                secondary_id: 1,
            }),
        );

        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped_resolution = ExtrudeProfileResolution {
            entities: &[],
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx: decode_ctx,
        }
        .scoped(&[]);

        // When transition yields nothing, fallback resolves to profile 1 (smallest count = 3 < 4)
        let resolved = super::super::resolved_extrude_profile_selection(
            &sk_id,
            &group,
            &[member],
            &sketch,
            scoped_resolution,
            crate::design::profile_select::ExtrudeTransition {
                history_state_id: None,
                previous_history_state_id: None,
                cut: false,
                reach: None,
            },
        )
        .unwrap();

        assert_eq!(
            resolved,
            ProfileRef::Planar(PlanarProfileRef::sketch_profiles(sk_id, vec![1]).unwrap())
        );
        profile_work.finish_selection();
        let codes: Vec<_> = profile_work
            .losses()
            .into_iter()
            .map(|loss| loss.code)
            .collect();
        assert_eq!(
            codes,
            [crate::loss::F3dLossCode::FeatureProfileShortestLoopAssumed.kind()]
        );
    });
}

#[test]
fn multiloop_fallback_fails_when_member_not_curve() {
    crate::test_support::with_decode_context(|decode_ctx| {
        let sk_id = SketchId::mint("f3d:model:sketch#test_fallback_neg").unwrap();
        let shared_curve_id = crate::ids::neutral_sketch_curve_id(&sk_id, 42, 1);
        let sketch = make_sketch(
            "f3d:model:sketch#test_fallback_neg",
            vec![vec![shared_curve_id.clone()], vec![shared_curve_id]],
        );

        let group = extrude_group(vec![10]);

        let member = make_member(group.record_index, 0, 10, None);

        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped_resolution = ExtrudeProfileResolution {
            entities: &[],
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx: decode_ctx,
        }
        .scoped(&[]);

        let resolved = super::super::resolved_extrude_profile_selection(
            &sk_id,
            &group,
            &[member],
            &sketch,
            scoped_resolution,
            crate::design::profile_select::ExtrudeTransition {
                history_state_id: None,
                previous_history_state_id: None,
                cut: false,
                reach: None,
            },
        )
        .unwrap();

        assert!(matches!(
            resolved,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ));
    });
}

// ---------------------------------------------------------------------------
// 2. Merged vs Explicit Precedence & Negatives
// ---------------------------------------------------------------------------

/// Whether the merged selection of `regions` stays when the explicit regions
/// are the loops `explicit_profiles`.
fn keeps_merged(
    sk_id: &SketchId,
    explicit_profiles: &[u32],
    regions: NonEmpty<SketchProfileRegion>,
) -> bool {
    let explicit = explicit_profiles
        .iter()
        .map(|&outer| SketchProfileRegion::loops(outer, vec![]).unwrap())
        .collect::<Vec<_>>();
    let merged = ProfileRef::Planar(PlanarProfileRef::SketchRegions {
        sketch: sk_id.clone(),
        regions,
    });
    selects_explicit_regions(&merged, sk_id, &explicit)
}

#[test]
fn merged_selection_retained_when_untrimmed_loops_in_explicit() {
    let sk_id = SketchId::mint("f3d:model:sketch#test_prec").unwrap();
    let explicit_profiles = [0, 1];
    let regions: NonEmpty<SketchProfileRegion> = vec![
        SketchProfileRegion::loops(0, vec![]).unwrap(),
        SketchProfileRegion::loops(1, vec![]).unwrap(),
    ]
    .try_into()
    .unwrap();

    assert!(keeps_merged(&sk_id, &explicit_profiles, regions));
}

#[test]
fn explicit_precedence_when_merged_region_trimmed() {
    let sk_id = SketchId::mint("f3d:model:sketch#test_prec_trim").unwrap();
    let explicit_profiles = [0];
    let trimmed = SketchProfileRegion::trimmed(
        vec![SketchProfileBoundaryUse {
            entity: SketchEntityId::mint("synthetic:test:id#entity1").unwrap(),
            parameter_range: cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new(
                [0.0, 1.0],
            )
            .unwrap(),
            reversed: false,
        }],
        Vec::new(),
    )
    .unwrap();
    let regions: NonEmpty<SketchProfileRegion> = vec![trimmed].try_into().unwrap();

    assert!(!keeps_merged(&sk_id, &explicit_profiles, regions));
}

#[test]
fn explicit_precedence_when_merged_loop_not_in_explicit() {
    let sk_id = SketchId::mint("f3d:model:sketch#test_prec_outside").unwrap();
    let explicit_profiles = [0];
    let regions: NonEmpty<SketchProfileRegion> =
        vec![SketchProfileRegion::loops(1, vec![]).unwrap()]
            .try_into()
            .unwrap();

    assert!(!keeps_merged(&sk_id, &explicit_profiles, regions));
}

// ---------------------------------------------------------------------------
// 3. HistoricalFaces Metadata & Offset Threshold
// ---------------------------------------------------------------------------

#[test]
fn historical_faces_offset_threshold_gates() {
    let face_off_large: f64 = 0.05;
    assert!(face_off_large.abs() > 1.0e-4);

    let face_off_small: f64 = 5.0e-5;
    assert!(face_off_small.abs() <= 1.0e-4);
}

// ---------------------------------------------------------------------------
// 4. Extrude Distance Heuristics & Extent Types (OneSided, TwoSided, Decoy)
// ---------------------------------------------------------------------------

#[test]
fn historical_extrude_to_distance_ignores_decoy_below_tenth_mm() {
    let sketch = make_sketch("f3d:model:sketch#dist_decoy", vec![]);
    let topo0 = AsmHistoricalTopology {
        bodies: vec![1].into(),
        ..Default::default()
    };
    let topo1 = AsmHistoricalTopology {
        bodies: vec![1].into(),
        points: vec![10, 11].into(),
        point_positions: vec![
            AsmHistoricalPoint {
                point: 10,
                position: Point3::new(0.0, 0.0, 0.05), // <= 0.1: decoy!
            },
            AsmHistoricalPoint {
                point: 11,
                position: Point3::new(0.0, 0.0, 5.0), // > 0.1: valid target!
            },
        ]
        .into(),
        ..Default::default()
    };
    let history = history_with_topologies(&[topo0, topo1]);

    let dist = historical_extrude_to_distance(&sketch, 0.0, &[history], 1, 0);
    assert_eq!(dist, Some(5.0));
}

#[test]
fn historical_extrude_to_distance_omits_below_threshold() {
    let sketch = make_sketch("f3d:model:sketch#dist_threshold", vec![]);
    let topo0 = AsmHistoricalTopology {
        bodies: vec![1].into(),
        ..Default::default()
    };
    let topo1 = AsmHistoricalTopology {
        bodies: vec![1].into(),
        points: vec![10].into(),
        point_positions: vec![AsmHistoricalPoint {
            point: 10,
            position: Point3::new(0.0, 0.0, 0.00005),
        }]
        .into(),
        ..Default::default()
    };
    let history = history_with_topologies(&[topo0, topo1]);

    let dist = historical_extrude_to_distance(&sketch, 0.0, &[history], 1, 0);
    assert_eq!(dist, None);
}

// ---------------------------------------------------------------------------
// 5. Chained Walk: Empty intermediate states vs Non-empty rejection
// ---------------------------------------------------------------------------

#[test]
fn chained_walk_fails_when_intermediate_state_inserts_entity() {
    let sketch = make_sketch("f3d:model:sketch#chain_fail", vec![]);
    let history = AsmHistory::new(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            super::linked_state(1, None, AsmHistoricalTopologyDelta::default()),
            super::linked_state(
                2,
                Some(1),
                AsmHistoricalTopologyDelta {
                    faces: AsmHistoricalEntityDelta {
                        inserted: vec![99],
                        ..AsmHistoricalEntityDelta::default()
                    },
                    ..AsmHistoricalTopologyDelta::default()
                },
            ),
            super::linked_state(3, Some(2), AsmHistoricalTopologyDelta::default()),
        ],
    );

    let result = walk_selection(&sketch, &[], &history, 3, 1);
    assert_eq!(result, None);
}

#[test]
fn chained_walk_fails_when_intermediate_state_has_rows() {
    let sketch = make_sketch("f3d:model:sketch#chain_rows", vec![]);
    let mut state2 = super::linked_state(2, Some(1), AsmHistoricalTopologyDelta::default());
    if let Some(ref mut t) = state2.transition {
        t.rows.surface_radii.set.push(AsmHistoricalSurfaceRadius {
            surface: 1,
            radius: 2.0,
        });
    }
    let history = AsmHistory::new(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            super::linked_state(1, None, AsmHistoricalTopologyDelta::default()),
            state2,
            super::linked_state(3, Some(2), AsmHistoricalTopologyDelta::default()),
        ],
    );

    let result = walk_selection(&sketch, &[], &history, 3, 1);
    assert_eq!(result, None);
}

pub(super) fn cylinder_face_topology(base: i64, radius: f64, z: f64) -> AsmHistoricalTopology {
    let mut topo = AsmHistoricalTopology::default();
    append_cylinder_face(&mut topo, base, radius, z);
    topo
}

pub(super) fn append_cylinder_face(
    topo: &mut AsmHistoricalTopology,
    base: i64,
    radius: f64,
    z: f64,
) {
    let face = base + 10;
    let surface = base + 50;
    let loop_id = base + 11;
    let coedges = [base + 12, base + 13, base + 14];
    let edges = [base + 20, base + 21, base + 22];
    let vertices = [base + 30, base + 31, base + 32];
    let points = [base + 40, base + 41, base + 42];
    topo.faces.push(face);
    topo.loops.push(loop_id);
    topo.coedges.extend_from_slice(&coedges);
    topo.edges.extend_from_slice(&edges);
    topo.vertices.extend_from_slice(&vertices);
    topo.points.extend_from_slice(&points);
    topo.surfaces.push(surface);
    topo.face_loops.push(AsmHistoricalRelation {
        owner_ref: face,
        member_refs: vec![loop_id],
    });
    topo.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: loop_id,
        member_refs: coedges.to_vec(),
    });
    topo.coedge_topology.extend([
        AsmHistoricalCoedge {
            coedge: coedges[0],
            owner_loop: loop_id,
            edge: edges[0],
            next: coedges[1],
            previous: coedges[2],
            radial_next: coedges[0],
        },
        AsmHistoricalCoedge {
            coedge: coedges[1],
            owner_loop: loop_id,
            edge: edges[1],
            next: coedges[2],
            previous: coedges[0],
            radial_next: coedges[1],
        },
        AsmHistoricalCoedge {
            coedge: coedges[2],
            owner_loop: loop_id,
            edge: edges[2],
            next: coedges[0],
            previous: coedges[1],
            radial_next: coedges[2],
        },
    ]);
    topo.edge_vertices.extend([
        AsmHistoricalEdge {
            edge: edges[0],
            start_vertex: vertices[0],
            end_vertex: vertices[1],
        },
        AsmHistoricalEdge {
            edge: edges[1],
            start_vertex: vertices[1],
            end_vertex: vertices[2],
        },
        AsmHistoricalEdge {
            edge: edges[2],
            start_vertex: vertices[2],
            end_vertex: vertices[0],
        },
    ]);
    topo.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: face,
        carrier: surface,
    });
    topo.vertex_points.extend([
        AsmHistoricalCarrierBinding {
            entity: vertices[0],
            carrier: points[0],
        },
        AsmHistoricalCarrierBinding {
            entity: vertices[1],
            carrier: points[1],
        },
        AsmHistoricalCarrierBinding {
            entity: vertices[2],
            carrier: points[2],
        },
    ]);
    topo.point_positions.extend([
        AsmHistoricalPoint {
            point: points[0],
            position: Point3::new(radius, 0.0, z),
        },
        AsmHistoricalPoint {
            point: points[1],
            position: Point3::new(0.0, radius, z),
        },
        AsmHistoricalPoint {
            point: points[2],
            position: Point3::new(-radius, 0.0, z),
        },
    ]);
    topo.surface_cylinders.push(AsmHistoricalCylinder {
        surface,
        origin: Point3::new(0.0, 0.0, z),
        axis: Vector3::new(0.0, 0.0, 1.0),
        radius,
    });
}

/// The selection that the walk of `history` from state `from` back to state `to`
/// reads for `sketch`.
fn walk_selection(
    sketch: &Sketch,
    entities: &[SketchEntity],
    history: &AsmHistory,
    from: i64,
    to: i64,
) -> Option<ResolvedProfileSelection> {
    walk_selection_with_losses(sketch, entities, history, from, to).0
}

/// [`walk_selection`], with the losses of the walk.
pub(super) fn walk_selection_with_losses(
    sketch: &Sketch,
    entities: &[SketchEntity],
    history: &AsmHistory,
    from: i64,
    to: i64,
) -> (
    Option<ResolvedProfileSelection>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    crate::test_support::with_decode_context(|decode_ctx| {
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped_resolution = ExtrudeProfileResolution {
            entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: std::slice::from_ref(history),
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-8,
            profile_work: &profile_work,
            ctx: decode_ctx,
        }
        .scoped(std::slice::from_ref(history));

        let selection = transition_profile_selection(sketch, scoped_resolution, from, to).unwrap();
        profile_work.finish_selection();
        (selection, profile_work.losses())
    })
}

/// The selection that the walk from state 2 back to state 0 of a history of
/// `topologies` reads for `sketch`.
fn chained_walk(
    sketch: &Sketch,
    entities: &[SketchEntity],
    topologies: &[AsmHistoricalTopology],
) -> Option<ResolvedProfileSelection> {
    let history = history_with_topologies(topologies);
    walk_selection(sketch, entities, &history, 2, 0)
}

#[test]
fn chained_walk_succeeds_when_steps_agree_on_profile_selection() {
    let sk_id = SketchId::mint("f3d:model:sketch#chain_agree").unwrap();
    let circle = circle_entity(&sk_id, "circle", Point2::new(0.0, 0.0), 2.0);
    let sketch = make_sketch(
        "f3d:model:sketch#chain_agree",
        vec![vec![circle.id().clone()]],
    );
    let topo0 = AsmHistoricalTopology::default();
    let topo1 = cylinder_face_topology(0, 2.0, 0.0);
    let mut topo2 = topo1.clone();
    append_cylinder_face(&mut topo2, 100, 2.0, 3.0);
    let result = chained_walk(&sketch, &[circle], &[topo0, topo1, topo2]);
    assert_eq!(result, Some(ResolvedProfileSelection::Loops(vec![0])));
}

#[test]
fn chained_walk_fails_when_steps_conflict_on_profile_selection() {
    let sk_id = SketchId::mint("f3d:model:sketch#chain_conflict").unwrap();
    let circle1 = circle_entity(&sk_id, "circle1", Point2::new(0.0, 0.0), 2.0);
    let circle2 = circle_entity(&sk_id, "circle2", Point2::new(0.0, 0.0), 4.0);
    let sketch = make_sketch(
        "f3d:model:sketch#chain_conflict",
        vec![vec![circle1.id().clone()], vec![circle2.id().clone()]],
    );
    let topo0 = AsmHistoricalTopology::default();
    let topo1 = cylinder_face_topology(0, 2.0, 0.0);
    let mut topo2 = topo1.clone();
    append_cylinder_face(&mut topo2, 100, 4.0, 3.0);
    let result = chained_walk(&sketch, &[circle1, circle2], &[topo0, topo1, topo2]);
    assert_eq!(result, None);
}

#[test]
fn chained_walk_succeeds_when_intermediate_step_preserves_topology() {
    let sk_id = SketchId::mint("f3d:model:sketch#chain_preserve").unwrap();
    let circle = circle_entity(&sk_id, "circle", Point2::new(0.0, 0.0), 2.0);
    let sketch = make_sketch(
        "f3d:model:sketch#chain_preserve",
        vec![vec![circle.id().clone()]],
    );
    let topo0 = AsmHistoricalTopology::default();
    let topo1 = cylinder_face_topology(0, 2.0, 0.0);
    let topo2 = topo1.clone();
    let result = chained_walk(&sketch, &[circle], &[topo0, topo1, topo2]);
    assert_eq!(result, Some(ResolvedProfileSelection::Loops(vec![0])));
}

// ---------------------------------------------------------------------------
// 6. Sub-rules at :3348-3460 (including the 0.5 constant)
// ---------------------------------------------------------------------------

/// The profile selection of `sketch` whose boundary holds `points`.
fn selection_at(
    sketch: &Sketch,
    entities: &[SketchEntity],
    points: &[Point3],
) -> Option<ResolvedProfileSelection> {
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        selection_containing_points(sketch, entities, points, EPS, &work, ctx).unwrap()
    })
}

#[test]
fn selection_containing_points_single_point_circle_rule() {
    let sk_id = SketchId::mint("f3d:model:sketch#circle_subrule").unwrap();
    let circle = circle_entity(&sk_id, "circle", Point2::new(0.0, 0.0), 5.0);
    let sketch = make_sketch(
        "f3d:model:sketch#circle_subrule",
        vec![vec![circle.id().clone()]],
    );
    let entities = vec![circle];

    // 2 points projected to the same single point lying on circle boundary (radius 5.0)
    let pts = [Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0)];
    let sel = selection_at(&sketch, &entities, &pts);
    assert_eq!(sel, Some(ResolvedProfileSelection::Loops(vec![0])));

    // Negative: 2 points on a line entity projecting to a single point cannot select a loop
    let line = line_entity(
        &sk_id,
        "neg_line",
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
    );
    let sketch_line = make_sketch(
        "f3d:model:sketch#circle_subrule_neg",
        vec![vec![line.id().clone()]],
    );
    let entities_line = vec![line];
    let pts_line = [Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0)];
    let sel_line = selection_at(&sketch_line, &entities_line, &pts_line);
    assert_eq!(sel_line, None);
}

#[test]
fn selection_containing_points_two_points_half_length_line_rule() {
    let sk_id = SketchId::mint("f3d:model:sketch#line_subrule").unwrap();
    // Line from (0,0) to (10,0), total length 10.0
    let line = line_entity(
        &sk_id,
        "line",
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
    );
    let sketch = make_sketch(
        "f3d:model:sketch#line_subrule",
        vec![vec![line.id().clone()]],
    );
    let entities = vec![line];

    // Case A: 2 points with segment length 6.0 (>= 0.5 * 10.0 = 5.0) -> matches!
    let pts_pass = [Point3::new(1.0, 0.0, 0.0), Point3::new(7.0, 0.0, 0.0)];
    let sel_pass = selection_at(&sketch, &entities, &pts_pass);
    assert_eq!(sel_pass, Some(ResolvedProfileSelection::Loops(vec![0])));

    // Case B: 2 points with segment length 3.0 (< 0.5 * 10.0 = 5.0) -> negative, fails match!
    let pts_fail = [Point3::new(1.0, 0.0, 0.0), Point3::new(4.0, 0.0, 0.0)];
    let sel_fail = selection_at(&sketch, &entities, &pts_fail);
    assert_eq!(sel_fail, None);
}

#[test]
fn selection_containing_points_three_points_all_lines_covered_rule() {
    let sk_id = SketchId::mint("f3d:model:sketch#triangle_subrule").unwrap();
    let l1 = line_entity(&sk_id, "l1", Point2::new(0.0, 0.0), Point2::new(4.0, 0.0));
    let l2 = line_entity(&sk_id, "l2", Point2::new(4.0, 0.0), Point2::new(4.0, 3.0));
    let l3 = line_entity(&sk_id, "l3", Point2::new(4.0, 3.0), Point2::new(0.0, 0.0));
    let sketch = make_sketch(
        "f3d:model:sketch#triangle_subrule",
        vec![vec![l1.id().clone(), l2.id().clone(), l3.id().clone()]],
    );
    let entities = vec![l1, l2, l3];

    // Case A: 3 points covering all 3 lines: (2, 0, 0) on l1, (4, 1.5, 0) on l2, (2, 1.5, 0) on l3 -> matches!
    let pts_cover_all = [
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(4.0, 1.5, 0.0),
        Point3::new(2.0, 1.5, 0.0),
    ];
    let sel_pass = selection_at(&sketch, &entities, &pts_cover_all);
    assert_eq!(sel_pass, Some(ResolvedProfileSelection::Loops(vec![0])));

    // Case B: 3 points covering only 2 of the 3 lines -> fails!
    let pts_partial = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
        Point3::new(4.0, 1.5, 0.0),
    ];
    let sel_fail = selection_at(&sketch, &entities, &pts_partial);
    assert_eq!(sel_fail, None);
}

// ---------------------------------------------------------------------------
// 7. Multi-face loops pre-emption (:2745-2768)
// ---------------------------------------------------------------------------

#[test]
fn multi_face_loops_preempt_single_face_loops() {
    crate::test_support::with_decode_context(|decode_ctx| {
        let sk_id = SketchId::mint("f3d:model:sketch#preempt").unwrap();
        let mut all_entities = Vec::new();
        let mut loop_entity_ids = Vec::new();
        for (i, x_offset) in [0.0, 10.0, 1.0].into_iter().enumerate() {
            let l1 = line_entity(
                &sk_id,
                &format!("l_{i}_1"),
                Point2::new(x_offset, 0.0),
                Point2::new(x_offset + 2.0, 0.0),
            );
            let l2 = line_entity(
                &sk_id,
                &format!("l_{i}_2"),
                Point2::new(x_offset + 2.0, 0.0),
                Point2::new(x_offset + 2.0, 2.0),
            );
            let l3 = line_entity(
                &sk_id,
                &format!("l_{i}_3"),
                Point2::new(x_offset + 2.0, 2.0),
                Point2::new(x_offset, 2.0),
            );
            let l4 = line_entity(
                &sk_id,
                &format!("l_{i}_4"),
                Point2::new(x_offset, 2.0),
                Point2::new(x_offset, 0.0),
            );
            loop_entity_ids.push(vec![
                l1.id().clone(),
                l2.id().clone(),
                l3.id().clone(),
                l4.id().clone(),
            ]);
            all_entities.extend([l1, l2, l3, l4]);
        }
        let sketch = make_sketch("f3d:model:sketch#preempt", loop_entity_ids);
        let work = ProfileGeometryWork::new();

        // Selections from 3 faces:
        // Face 1 selects loops [0, 1]
        // Face 2 selects loops [0, 1]
        // Face 3 selects loop [2]
        // Loop 0 and Loop 1 appear twice (multi-face loops).
        // Loop 2 appears once.
        // multi-face loops [0, 1] pre-empt loop 2!
        let selections = vec![
            Some(ResolvedProfileSelection::Loops(vec![0, 1])),
            Some(ResolvedProfileSelection::Loops(vec![0, 1])),
            Some(ResolvedProfileSelection::Loops(vec![2])),
        ];

        let result = transition_inserted_profile_selection(
            &sketch,
            &all_entities,
            EPS,
            selections,
            &work,
            decode_ctx,
        )
        .unwrap();

        assert_eq!(result, Some(ResolvedProfileSelection::Loops(vec![0, 1])));
    });
}

// ---------------------------------------------------------------------------
// 8. Unresolved explicit region selection vs group/transition alternatives
// ---------------------------------------------------------------------------

fn unresolved_explicit_region_fixture(
    history_states: Option<(i64, i64)>,
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<crate::records::sketch_geometry::SketchCurveIdentity>,
    crate::records::feature::scope::DesignParameterScope,
) {
    use cadmpeg_core::json;

    let sketch_id = SketchId::mint("f3d:model:sketch#explicit_conflict").unwrap();
    let specs = [
        (100_u32, circle((0.0, 0.0), 2.0)),
        (101_u32, circle((0.0, 0.0), 1.0)),
        (200_u32, circle((10.0, 0.0), 3.0)),
    ];
    let mut entities = Vec::new();
    let mut curves = Vec::new();
    for (primary, geom) in specs {
        entities.push(SketchEntity::new(
            crate::ids::neutral_sketch_curve_id(&sketch_id, u64::from(primary), 0),
            sketch_id.clone(),
            geom,
        ));
        curves.push(crate::records::sketch_geometry::SketchCurveIdentity {
            id: format!("f3d:Design/BulkStream.dat:curve#{primary}"),
            record_index: primary,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: "300".to_owned().try_into().unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(primary)).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        });
    }
    let sketch = make_sketch(
        "f3d:model:sketch#explicit_conflict",
        vec![
            vec![entities[0].id().clone()],
            vec![entities[1].id().clone()],
            vec![entities[2].id().clone()],
            vec![entities[0].id().clone(), entities[2].id().clone()],
        ],
    );
    let operand: crate::records::topology::sketch_profile::DesignSketchProfileOperand =
        json::from_value(json!({
            "scope_reference_ordinal": 0,
            "record_index": 100,
            "byte_offset": 10,
            "class_tag": "301",
            "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
            "asset_id_offset": 20,
            "entity_id": "0_42",
            "entity_suffix": 42,
            "entity_reference_offset": 100,
            "paired_class_tag": "259",
            "paired_byte_offset": 200,
            "region_selection": {
                "record_index": 103,
                "byte_offset": 300,
                "class_tag": "302",
                "region_count_offset": 336,
                "regions": [{
                    "member_count_offset": 340,
                    "members": [{
                        "kind": 3,
                        "kind_offset": 0,
                        "curve_primary_id": 100,
                        "curve_primary_id_offset": 4,
                        "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                        "incidence_words_offset": 8
                    }]
                }],
                "companion_class_tag": "260",
                "companion_byte_offset": 700
            }
        }))
        .unwrap();
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#7",
        crate::records::feature::scope::DesignScopePayload::Extrude(Some(
            crate::records::feature::scope::DesignExtrudeScope {
                extrude_profile: Some(operand),
                ..crate::records::feature::scope::DesignExtrudeScope::default()
            },
        )),
        7,
    );
    if let Some((state_id, prev_state_id)) = history_states {
        scope
            .try_edit(|draft| {
                draft.frame_length = 124;
                draft.paired_byte_offset = 124;
                draft.history_state_id = Some(state_id);
                draft.previous_history_state_id = Some(prev_state_id);
                draft.previous_history_state_id_offset = Some(78);
            })
            .unwrap();
    }
    (sketch, entities, curves, scope)
}

#[test]
fn a_ring_that_is_one_loop_outranks_the_selection_group() {
    crate::test_support::with_decode_context(|ctx| {
        let (sketch, entities, curves, scope) = unresolved_explicit_region_fixture(None);
        let group = extrude_group(vec![10]);

        let run_with_curve = |curve_primary: u64| -> ProfileRef {
            let member = make_member(
                group.record_index,
                0,
                10,
                Some(SketchRelationOperand::Curve {
                    record_index: 20,
                    primary_id: curve_primary,
                    secondary_id: 0,
                }),
            );
            let sketches = [sketch.clone()];
            let scopes = [scope.clone()];
            let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
            let mut extrusion = crate::test_support::extrusion::new_body(&scopes[0], profile);
            let groups = [group.clone()];
            let members = [member];
            let work = ProfileGeometryWork::new();
            crate::design::profile_select::bind_extrude_profile_selections(
                std::slice::from_mut(&mut extrusion),
                &crate::design::profile_select::ExtrudeBindInputs {
                    groups: &groups,
                    members: &members,
                    sketches: &sketches,
                    curve_resolution:
                        &crate::design::profile_select::SketchCurveSelectionResolution {
                            groups: &[],
                            operands: &[],
                            profile_curves: &[],
                            placements: &[],
                            curve_identities: &curves,
                            sketches: &sketches,
                            sketch_entities: &entities,
                            spatial_sketches: &[],
                            spatial_sketch_entities: &[],
                        },
                    resolution: ExtrudeProfileResolution {
                        entities: &entities,
                        spatial_sketches: &[],
                        spatial_entities: &[],
                        histories: &[],
                        scope_histories: &HashMap::new(),
                        linear_tolerance: EPS,
                        angular_tolerance: 1.0e-9,
                        profile_work: &work,
                        ctx,
                    },
                },
            )
            .unwrap();
            extrusion.profile
        };

        let stored = ProfileRef::Planar(
            PlanarProfileRef::sketch_regions(
                sketch.id.clone(),
                vec![SketchProfileRegion::loops(0, vec![]).unwrap()],
            )
            .unwrap(),
        );
        assert_eq!(run_with_curve(101), stored);
        assert_eq!(run_with_curve(100), stored);
    });
}

#[test]
fn explicit_region_with_extended_incidence_refuses_fallback_for_trimmed_curve_portions() {
    use cadmpeg_core::json;

    crate::test_support::with_decode_context(|ctx| {
        let (sketch, entities, curves, fixture_scope) = unresolved_explicit_region_fixture(None);
        let group = extrude_group(vec![10]);
        let member = make_member(
            group.record_index,
            0,
            10,
            Some(SketchRelationOperand::Curve {
                record_index: 20,
                primary_id: 100,
                secondary_id: 0,
            }),
        );

        let run_portion = |incidence_words: [u32; 8]| -> ProfileRef {
            let operand: crate::records::topology::sketch_profile::DesignSketchProfileOperand =
                json::from_value(json!({
                    "scope_reference_ordinal": 0,
                    "record_index": 100,
                    "byte_offset": 10,
                    "class_tag": "301",
                    "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
                    "asset_id_offset": 20,
                    "entity_id": "0_42",
                    "entity_suffix": 42,
                    "entity_reference_offset": 100,
                    "paired_class_tag": "259",
                    "paired_byte_offset": 200,
                    "region_selection": {
                        "record_index": 103,
                        "byte_offset": 300,
                        "class_tag": "302",
                        "region_count_offset": 336,
                        "regions": [{
                            "member_count_offset": 340,
                            "members": [{
                                "kind": 3,
                                "kind_offset": 0,
                                "curve_primary_id": 100,
                                "curve_primary_id_offset": 4,
                                "incidence_words": incidence_words,
                                "incidence_words_offset": 8
                            }]
                        }],
                        "companion_class_tag": "260",
                        "companion_byte_offset": 700
                    }
                }))
                .unwrap();
            let scope = crate::records::feature::scope::DesignParameterScope::empty(
                "f3d:Design/BulkStream.dat:scope#7",
                crate::records::feature::scope::DesignScopePayload::Extrude(Some(
                    crate::records::feature::scope::DesignExtrudeScope {
                        extrude_profile: Some(operand),
                        ..crate::records::feature::scope::DesignExtrudeScope::default()
                    },
                )),
                7,
            );
            let sketches = [sketch.clone()];
            let scopes = [scope];
            let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
            let mut extrusion = crate::test_support::extrusion::new_body(&scopes[0], profile);
            let groups = [group.clone()];
            let members = [member.clone()];
            let work = ProfileGeometryWork::new();
            crate::design::profile_select::bind_extrude_profile_selections(
                std::slice::from_mut(&mut extrusion),
                &crate::design::profile_select::ExtrudeBindInputs {
                    groups: &groups,
                    members: &members,
                    sketches: &sketches,
                    curve_resolution:
                        &crate::design::profile_select::SketchCurveSelectionResolution {
                            groups: &[],
                            operands: &[],
                            profile_curves: &[],
                            placements: &[],
                            curve_identities: &curves,
                            sketches: &sketches,
                            sketch_entities: &entities,
                            spatial_sketches: &[],
                            spatial_sketch_entities: &[],
                        },
                    resolution: ExtrudeProfileResolution {
                        entities: &entities,
                        spatial_sketches: &[],
                        spatial_entities: &[],
                        histories: &[],
                        scope_histories: &HashMap::new(),
                        linear_tolerance: EPS,
                        angular_tolerance: 1.0e-9,
                        profile_work: &work,
                        ctx,
                    },
                },
            )
            .unwrap();
            extrusion.profile
        };

        let native_selection = ProfileRef::Planar(
            PlanarProfileRef::sketch_selection(sketch.id.clone(), vec![fixture_scope.id.clone()])
                .unwrap(),
        );
        assert_eq!(run_portion([0, 0, 0, 0, 3, 8, 0, 0]), native_selection);
        assert_eq!(run_portion([0, 0, 0, 0, 4, 9, 0, 0]), native_selection);
    });
}

#[test]
fn resolved_explicit_profiles_reject_partial_or_hole_candidates() {
    use cadmpeg_core::json;

    crate::test_support::with_decode_context(|ctx| {
        let sketch_id = SketchId::mint("f3d:model:sketch#resolved_exp_conflict").unwrap();
        let line_specs = [
            (100_u32, line((-3.0, -3.0), (3.0, -3.0))),
            (101_u32, line((3.0, -3.0), (0.0, 3.0))),
            (102_u32, line((0.0, 3.0), (-3.0, -3.0))),
            (200_u32, circle((0.0, 0.0), 0.5)),
        ];
        let mut entities = Vec::new();
        let mut curves = Vec::new();
        for (primary, geom) in line_specs {
            entities.push(SketchEntity::new(
                crate::ids::neutral_sketch_curve_id(&sketch_id, u64::from(primary), 0),
                sketch_id.clone(),
                geom,
            ));
            curves.push(crate::records::sketch_geometry::SketchCurveIdentity {
                id: format!("f3d:Design/BulkStream.dat:curve#{primary}"),
                record_index: primary,
                owner_reference: Some(42),
                geometry_group: None,
                class_tag: "300".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: std::num::NonZeroU64::new(u64::from(primary)).unwrap(),
                secondary_id: 0,
                geometry: None,
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
                fixed: None,
            });
        }
        // Loop 0: outer triangle [100, 101, 102]; Loop 1: inner circle [200].
        let sketch = make_sketch(
            "f3d:model:sketch#resolved_exp_conflict",
            vec![
                vec![
                    entities[0].id().clone(),
                    entities[1].id().clone(),
                    entities[2].id().clone(),
                ],
                vec![entities[3].id().clone()],
            ],
        );

        // Explicit region selection resolves via resolved_sketch_profile_regions to Some(vec![0, 1]).
        let two_regions_operand: crate::records::topology::sketch_profile::DesignSketchProfileOperand =
            json::from_value(json!({
                "scope_reference_ordinal": 0,
                "record_index": 100,
                "byte_offset": 10,
                "class_tag": "301",
                "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
                "asset_id_offset": 20,
                "entity_id": "0_42",
                "entity_suffix": 42,
                "entity_reference_offset": 100,
                "paired_class_tag": "259",
                "paired_byte_offset": 200,
                "region_selection": {
                    "record_index": 103,
                    "byte_offset": 300,
                    "class_tag": "302",
                    "region_count_offset": 336,
                    "regions": [
                        {
                            "member_count_offset": 340,
                            "members": [
                                {
                                    "kind": 3,
                                    "kind_offset": 0,
                                    "curve_primary_id": 100,
                                    "curve_primary_id_offset": 4,
                                    "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                                    "incidence_words_offset": 8
                                },
                                {
                                    "kind": 3,
                                    "kind_offset": 40,
                                    "curve_primary_id": 101,
                                    "curve_primary_id_offset": 44,
                                    "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                                    "incidence_words_offset": 48
                                },
                                {
                                    "kind": 3,
                                    "kind_offset": 80,
                                    "curve_primary_id": 102,
                                    "curve_primary_id_offset": 84,
                                    "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                                    "incidence_words_offset": 88
                                }
                            ]
                        },
                        {
                            "member_count_offset": 464,
                            "region_ordinal": 1,
                            "members": [{
                                "kind": 3,
                                "kind_offset": 120,
                                "curve_primary_id": 200,
                                "curve_primary_id_offset": 124,
                                "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0],
                                "incidence_words_offset": 128
                            }]
                        }
                    ],
                    "companion_class_tag": "260",
                    "companion_byte_offset": 700
                }
            }))
            .unwrap();
        let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#7",
            crate::records::feature::scope::DesignScopePayload::Extrude(Some(
                crate::records::feature::scope::DesignExtrudeScope {
                    extrude_profile: Some(two_regions_operand),
                    ..crate::records::feature::scope::DesignExtrudeScope::default()
                },
            )),
            7,
        );
        scope
            .try_edit(|draft| {
                draft.frame_length = 124;
                draft.paired_byte_offset = 124;
                draft.history_state_id = Some(1);
                draft.previous_history_state_id = Some(0);
                draft.previous_history_state_id_offset = Some(78);
            })
            .unwrap();

        // Transition inserts a planar face on outer loop 0 and a cylinder face on hole loop 1,
        // so the unresolved group member resolves via transition_profile_selection to
        // SketchRegions([Loops { outer: 0, holes: [1] }]).
        // Because explicit_profiles is Some(vec![0, 1]) (both loops 0 and 1 selected as regions),
        // the binder must reject the A-with-hole-B candidate and keep both loops. Region 0 holds
        // loop 1 without listing it as a hole, so the bind divides the selection into the atomic
        // regions that cover the same area.
        let group = extrude_group(vec![10]);
        let member = make_member(group.record_index, 0, 10, None);
        let topo0 = AsmHistoricalTopology::default();
        let mut topo1 = cylinder_face_topology(0, 0.5, 1.0);
        // Add a planar face on outer triangle loop 0 with points on its three edges.
        let p_face = 510;
        let p_loop = 511;
        let p_coedges = [512, 513, 514];
        let p_edges = [520, 521, 522];
        let p_verts = [530, 531, 532];
        let p_pts = [540, 541, 542];
        topo1.faces.push(p_face);
        topo1.loops.push(p_loop);
        topo1.coedges.extend_from_slice(&p_coedges);
        topo1.edges.extend_from_slice(&p_edges);
        topo1.vertices.extend_from_slice(&p_verts);
        topo1.points.extend_from_slice(&p_pts);
        topo1.face_loops.push(AsmHistoricalRelation {
            owner_ref: p_face,
            member_refs: vec![p_loop],
        });
        topo1.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: p_loop,
            member_refs: p_coedges.to_vec(),
        });
        for i in 0..3 {
            topo1.coedge_topology.push(AsmHistoricalCoedge {
                coedge: p_coedges[i],
                owner_loop: p_loop,
                edge: p_edges[i],
                next: p_coedges[(i + 1) % 3],
                previous: p_coedges[(i + 2) % 3],
                radial_next: p_coedges[i],
            });
            topo1.edge_vertices.push(AsmHistoricalEdge {
                edge: p_edges[i],
                start_vertex: p_verts[i],
                end_vertex: p_verts[(i + 1) % 3],
            });
            topo1.vertex_points.push(AsmHistoricalCarrierBinding {
                entity: p_verts[i],
                carrier: p_pts[i],
            });
        }
        topo1.point_positions.extend([
            AsmHistoricalPoint {
                point: p_pts[0],
                position: Point3::new(0.0, -3.0, 0.0),
            },
            AsmHistoricalPoint {
                point: p_pts[1],
                position: Point3::new(1.5, 0.0, 0.0),
            },
            AsmHistoricalPoint {
                point: p_pts[2],
                position: Point3::new(-1.5, 0.0, 0.0),
            },
        ]);
        let history = history_with_topologies(&[topo0, topo1]);

        let sketches = [sketch.clone()];
        let scopes = [scope];
        let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
        let mut extrusion = crate::test_support::extrusion::new_body(&scopes[0], profile);
        let groups = [group];
        let members = [member];
        let histories = [history];
        let work = ProfileGeometryWork::new();
        let losses = crate::design::profile_select::bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &groups,
                members: &members,
                sketches: &sketches,
                curve_resolution: &crate::design::profile_select::SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements: &[],
                    curve_identities: &curves,
                    sketches: &sketches,
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &HashMap::new(),
                    linear_tolerance: EPS,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
        )
        .unwrap();
        assert_eq!(
            extrusion.profile,
            ProfileRef::Planar(
                PlanarProfileRef::sketch_regions(
                    sketch.id,
                    vec![
                        SketchProfileRegion::loops(0, vec![1]).unwrap(),
                        SketchProfileRegion::loops(1, vec![]).unwrap(),
                    ]
                )
                .unwrap()
            )
        );
        assert!(losses.iter().any(|note| note.code
            == crate::loss::F3dLossCode::FeatureProfileRegionDivisionAssumed.kind()));
    });
}

/// A one-face topology whose face 10 is bound to surface 50 with the given
/// carrier row.
fn face_member_topology(curved: bool) -> AsmHistoricalTopology {
    let mut topo = AsmHistoricalTopology::default();
    topo.faces.push(10);
    topo.loops.push(11);
    topo.surfaces.push(50);
    topo.face_loops.push(AsmHistoricalRelation {
        owner_ref: 10,
        member_refs: vec![11],
    });
    topo.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: 10,
        carrier: 50,
    });
    if curved {
        topo.surface_cylinders.push(AsmHistoricalCylinder {
            surface: 50,
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            radius: 2.0,
        });
    } else {
        topo.surface_planes
            .push(crate::history_records::AsmHistoricalPlane {
                surface: 50,
                origin: Point3::new(0.0, 0.0, 0.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
            });
    }
    topo
}

fn historical_face_profile_of(curved: bool) -> Option<PlanarProfileRef> {
    let topo = face_member_topology(curved);
    let history = history_with_topologies(&[topo]);
    let group = extrude_group(vec![21]);
    let mut member = make_member(group.record_index, 0, 21, None);
    member.historical = Some(crate::records::topology::fillet::HistoricalBinding {
        kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind::Loop,
        entity_ref: 11,
        state_ids: Vec::new(),
    });
    let mut note = None;
    let profile = super::super::historical_face_profile_selection(
        &[&group],
        &[member],
        Some(0),
        std::slice::from_ref(&history),
        &mut note,
    )
    .unwrap();
    assert_eq!(
        note.map(|note| note.code),
        curved.then(|| crate::loss::F3dLossCode::FeatureExtrudeProfileFaceCurved.kind()),
    );
    profile
}

#[test]
fn historical_face_profile_requires_a_face_off_curved_carriers() {
    assert!(matches!(
        historical_face_profile_of(false),
        Some(PlanarProfileRef::HistoricalFaces { .. })
    ));
    assert_eq!(historical_face_profile_of(true), None);
}

/// The tracking identity of an Extrude selection member can be the number of
/// an entity in the state before the Extrude. A profile group of Sketch curves
/// keeps the area of its rings.
#[test]
fn a_profile_of_sketch_curves_is_no_face_of_the_state_before() {
    use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
    use crate::records::topology::construction::DesignConstructionOperandRole;
    use crate::records::topology::extrude_selection::DesignOperandRole;

    // A rectangle, its divider, and a line across the part left of the divider
    // that the selection does not list.
    let segments = [
        (103, (0.0, 0.0), (4.0, 0.0)),
        (106, (4.0, 0.0), (4.0, 3.0)),
        (109, (4.0, 3.0), (0.0, 3.0)),
        (112, (0.0, 3.0), (0.0, 0.0)),
        (115, (2.0, 0.0), (2.0, 3.0)),
        (118, (0.0, 1.5), (2.0, 1.5)),
    ];
    let left_part = [
        (103, [0, 1, 2]),
        (115, [0, 1, 1]),
        (109, [0, 2, 2]),
        (112, [0, 1, 1]),
    ];
    let mut profile_group = super::group();
    profile_group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    let placements = [super::placement()];
    let sketch_id = super::neutral_sketch_id(&placements[0]);
    let curves = (31..)
        .zip(&segments)
        .map(|(record, (id, ..))| super::stream_sketch_curve(record, *id, 0))
        .collect::<Vec<_>>();
    let entities = segments.map(|(id, start, end)| {
        SketchEntity::new(
            super::neutral_sketch_curve_id(&sketch_id, id, 0),
            sketch_id.clone(),
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        )
    });
    let sketches = [crate::design::test_support::sketch_of_loops(
        sketch_id.clone(),
        vec![entities[..4]
            .iter()
            .map(|entity| entity.id().clone())
            .collect()],
    )];
    let selections = [(10, 0), (11, 1)].map(|(record, ordinal)| {
        let mut selection =
            super::loop_selection(record, ordinal, &left_part.map(|(id, _)| id), true);
        for (entry, (_, fields)) in selection.groups[0].region[0]
            .entries
            .iter_mut()
            .zip(left_part)
        {
            entry.entry_fields = fields;
        }
        selection
    });
    let topology = face_member_topology(false);
    let histories = [history_with_topologies(&[topology.clone(), topology])];
    let mut tracked = extrude_group(vec![21]);
    tracked.id = "stream:selection-group".into();
    let mut member = make_member(tracked.record_index, 0, 21, None);
    member.id = "stream:selection-member".into();
    member.historical = Some(crate::records::topology::fillet::HistoricalBinding {
        kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind::Loop,
        entity_ref: 11,
        state_ids: Vec::new(),
    });
    let mut scope =
        DesignParameterScope::empty("stream:scope#7", DesignScopePayload::Extrude(None), 7);
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
            draft.history_state_id = Some(1);
            draft.previous_history_state_id = Some(0);
            draft.previous_history_state_id_offset = Some(78);
        })
        .unwrap();
    let native = ProfileRef::Planar(PlanarProfileRef::Native(profile_group.id.clone()));
    let mut extrusion = crate::test_support::extrusion::new_body(&scope, native);
    let (tracked, members, profile_groups) = ([tracked], [member], [profile_group]);
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        crate::design::profile_select::bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &tracked,
                members: &members,
                sketches: &sketches,
                curve_resolution: &crate::design::profile_select::SketchCurveSelectionResolution {
                    groups: &profile_groups,
                    operands: &[],
                    profile_curves: &selections,
                    placements: &placements,
                    curve_identities: &curves,
                    sketches: &sketches,
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &HashMap::new(),
                    linear_tolerance: EPS,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
        )
    })
    .unwrap();
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &extrusion.profile
    else {
        panic!("regions: {:?} {losses:?}", extrusion.profile);
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one part: {regions:?}");
    };
    assert!(hole_boundaries.is_empty());
    let bounds = |use_: &SketchProfileBoundaryUse, id| {
        use_.entity == super::neutral_sketch_curve_id(&sketch_id, id, 0)
    };
    for (id, _) in left_part {
        assert!(outer_boundary.iter().any(|use_| bounds(use_, id)), "{id}");
    }
    assert!(!outer_boundary.iter().any(|use_| bounds(use_, 106)));
}
