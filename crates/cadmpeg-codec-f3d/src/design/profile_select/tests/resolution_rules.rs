// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_members::Operands;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    historical_extrude_to_distance, selection_containing_points,
    transition_inserted_profile_selection, transition_profile_selection, ExtrudeProfileResolution,
    ResolvedProfileSelection,
};
use crate::design::profiles::{
    PlanarProfileRef, ProfileRef, SketchProfileBoundaryUse, SketchProfileRegion,
};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalEntityDelta, AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
    AsmHistoricalTopologyDelta, AsmHistory,
};
use cadmpeg_f3d_native::records::sketch_relations::SketchRelationOperand;
use cadmpeg_f3d_native::records::topology::extrude_selection::{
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

pub(crate) fn circle_entity(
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
        cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionMemberDraft {
            id: format!("f3d:Design/BulkStream.dat:selection-member#{record_index}"),
            group_record_index,
            group_member_ordinal: ordinal,
            record_index,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("278".to_owned())
                .unwrap(),
            local_id: 200,
            local_id_offset: 21,
            asset_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 33,
            context_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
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
        let shared_curve_id = cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sk_id, 42, 1);
        let other_e2 = SketchEntityId::mint("synthetic:test:id#curve_other2").unwrap();
        let other_e3 = SketchEntityId::mint("synthetic:test:id#curve_other3").unwrap();
        let other_e4 = SketchEntityId::mint("synthetic:test:id#curve_other4").unwrap();
        let other_e5 = SketchEntityId::mint("synthetic:test:id#curve_other5").unwrap();

        let prof0 = vec![shared_curve_id.clone(), other_e2, other_e3, other_e4];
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
                position: Point3::new(0.0, 0.0, 0.05),
            },
            AsmHistoricalPoint {
                point: 11,
                position: Point3::new(0.0, 0.0, 5.0),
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

fn walk_selection(
    sketch: &Sketch,
    entities: &[SketchEntity],
    history: &AsmHistory,
    from: i64,
    to: i64,
) -> Option<ResolvedProfileSelection> {
    walk_selection_with_losses(sketch, entities, history, from, to).0
}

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

    let pts = [Point3::new(5.0, 0.0, 0.0), Point3::new(5.0, 0.0, 0.0)];
    let sel = selection_at(&sketch, &entities, &pts);
    assert_eq!(sel, Some(ResolvedProfileSelection::Loops(vec![0])));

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

    let pts_pass = [Point3::new(1.0, 0.0, 0.0), Point3::new(7.0, 0.0, 0.0)];
    let sel_pass = selection_at(&sketch, &entities, &pts_pass);
    assert_eq!(sel_pass, Some(ResolvedProfileSelection::Loops(vec![0])));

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

    let pts_cover_all = [
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(4.0, 1.5, 0.0),
        Point3::new(2.0, 1.5, 0.0),
    ];
    let sel_pass = selection_at(&sketch, &entities, &pts_cover_all);
    assert_eq!(sel_pass, Some(ResolvedProfileSelection::Loops(vec![0])));

    let pts_partial = [
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
        Point3::new(4.0, 1.5, 0.0),
    ];
    let sel_fail = selection_at(&sketch, &entities, &pts_partial);
    assert_eq!(sel_fail, None);
}

#[test]
fn multi_face_loops_preempt_single_face_loops() {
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

    let selections = vec![
        Some(ResolvedProfileSelection::Loops(vec![0, 1])),
        Some(ResolvedProfileSelection::Loops(vec![0, 1])),
        Some(ResolvedProfileSelection::Loops(vec![2])),
    ];

    let result =
        transition_inserted_profile_selection(&sketch, &all_entities, EPS, selections, &work);

    assert_eq!(result, Some(ResolvedProfileSelection::Loops(vec![0, 1])));
}

fn unresolved_explicit_region_fixture(
    history_states: Option<(i64, i64)>,
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity>,
    cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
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
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch_id, u64::from(primary), 0),
            sketch_id.clone(),
            geom,
        ));
        curves.push(
            cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity {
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
            },
        );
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
    let operand: cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand =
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
    let mut scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#7",
        cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Extrude(Some(
            cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope {
                extrude_profile: Some(operand),
                ..cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope::default()
            },
        )),
        7,
    )
    .unwrap();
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
                            paths: crate::design::profile_select::EntitySelectionPathResolution {
                                operands: Operands::held(&[]),
                                profile_curves: &[],
                                placements: &[],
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
            let operand: cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand =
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
            let scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:scope#7",
                cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Extrude(Some(
                    cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope {
                        extrude_profile: Some(operand),
                        ..cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope::default()
                    },
                )),
                7,
            )
            .unwrap();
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
                            paths: crate::design::profile_select::EntitySelectionPathResolution {
                                operands: Operands::held(&[]),
                                profile_curves: &[],
                                placements: &[],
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
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch_id, u64::from(primary), 0),
                sketch_id.clone(),
                geom,
            ));
            curves.push(
                cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity {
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
                },
            );
        }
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

        let two_regions_operand: cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand =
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
        let mut scope =
            cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
                "f3d:Design/BulkStream.dat:scope#7",
                cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Extrude(Some(
                    cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope {
                        extrude_profile: Some(two_regions_operand),
                        ..cadmpeg_f3d_native::records::feature::scope::DesignExtrudeScope::default()
                    },
                )),
                7,
            )
            .unwrap();
        scope
            .try_edit(|draft| {
                draft.frame_length = 124;
                draft.paired_byte_offset = 124;
                draft.history_state_id = Some(1);
                draft.previous_history_state_id = Some(0);
                draft.previous_history_state_id_offset = Some(78);
            })
            .unwrap();

        let group = extrude_group(vec![10]);
        let member = make_member(group.record_index, 0, 10, None);
        let topo0 = AsmHistoricalTopology::default();
        let mut topo1 = cylinder_face_topology(0, 0.5, 1.0);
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
                    paths: crate::design::profile_select::EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &[],
                        placements: &[],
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
            .push(cadmpeg_f3d_native::history_records::AsmHistoricalPlane {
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
    member.historical = Some(
        cadmpeg_f3d_native::records::topology::fillet::HistoricalBinding {
            kind: cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Loop,
            entity_ref: 11,
            state_ids: Vec::new(),
        },
    );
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

#[test]
fn a_profile_of_sketch_curves_is_no_face_of_the_state_before() {
    use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
    use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
    use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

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
    member.historical = Some(
        cadmpeg_f3d_native::records::topology::fillet::HistoricalBinding {
            kind: cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind::Loop,
            entity_ref: 11,
            state_ids: Vec::new(),
        },
    );
    let mut scope =
        DesignParameterScope::try_empty("stream:scope#7", DesignScopePayload::Extrude(None), 7)
            .unwrap();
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
                    paths: crate::design::profile_select::EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: &selections,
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

/// The profile that a transition to or from `faces` selects in a Sketch of one
/// circle of radius 2 about each of `centers`.
fn circles_of_faces(
    centers: &[(f64, f64)],
    faces: AsmHistoricalTopology,
    deleted: bool,
) -> Option<ResolvedProfileSelection> {
    let name = "f3d:model:sketch#touched_circles";
    let sk_id = SketchId::mint(name).unwrap();
    let circles: Vec<SketchEntity> = centers
        .iter()
        .enumerate()
        .map(|(i, &(u, v))| circle_entity(&sk_id, &format!("c{i}"), Point2::new(u, v), 2.0))
        .collect();
    let sketch = make_sketch(
        name,
        circles
            .iter()
            .map(|circle| vec![circle.id().clone()])
            .collect(),
    );
    let mut states = [AsmHistoricalTopology::default(), faces];
    if deleted {
        states.reverse();
    }
    walk_selection(&sketch, &circles, &history_with_topologies(&states), 1, 0)
}

/// Two faces on one plane at the Sketch, with the corners `rings`.
fn faces_on_one_plane(rings: [&[(f64, f64)]; 2]) -> AsmHistoricalTopology {
    let faces = [1, 2].map(|face: i64| {
        let ring = rings[usize::try_from(face - 1).unwrap()];
        (face, 0.0, vec![ring.to_vec()])
    });
    let mut topology = crate::test_support::history::plane_faces(&faces);
    topology.face_surfaces[1].carrier = topology.face_surfaces[0].carrier;
    topology
}

#[test]
fn one_corner_on_a_circle_does_not_select_it() {
    let face = |corners: &[(f64, f64)]| {
        crate::test_support::history::plane_faces(&[(1, 0.0, vec![corners.to_vec()])])
    };
    let corner = face(&[(2.0, 0.0), (5.0, 0.0), (5.0, 3.0), (2.5, 3.0)]);
    assert_eq!(circles_of_faces(&[(0.0, 0.0)], corner, false), None);
}

#[test]
fn circles_beside_points_on_no_circle_stay_unselected() {
    let centers = [(0.0, 0.0), (10.0, 0.0)];
    let touching = || {
        faces_on_one_plane([
            &[(2.0, 0.0), (0.0, 2.0), (-5.0, 7.0), (4.0, 7.0)],
            &[(8.0, 0.0), (10.0, 2.0), (10.0, 7.0), (6.0, 7.0)],
        ])
    };
    let bounding = || {
        faces_on_one_plane([
            &[(2.0, 0.0), (0.0, 2.0), (-2.0, 0.0)],
            &[(8.0, 0.0), (10.0, 2.0), (12.0, 0.0)],
        ])
    };
    for deleted in [false, true] {
        assert_eq!(circles_of_faces(&centers, touching(), deleted), None);
        assert_eq!(
            circles_of_faces(&centers, bounding(), deleted),
            Some(ResolvedProfileSelection::Loops(vec![0, 1]))
        );
    }
}

#[test]
fn deleted_faces_on_an_oblique_plane_select_no_circle() {
    let mut oblique = faces_on_one_plane([
        &[(2.0, 0.0), (0.0, 2.0), (6.0, 7.0)],
        &[(-2.0, 0.0), (0.0, -2.0), (-6.0, -7.0)],
    ]);
    for row in &mut oblique.point_positions {
        row.position.z = 50.0 + row.position.x;
    }
    for row in &mut oblique.surface_planes {
        row.origin.z = 50.0;
        row.normal = Vector3::new(-1.0, 0.0, 1.0);
    }
    assert_eq!(circles_of_faces(&[(0.0, 0.0)], oblique, true), None);
}

#[test]
fn deleted_faces_of_one_cylinder_select_its_circle_at_any_height() {
    let mut cylinder = cylinder_face_topology(0, 2.0, 5.0);
    append_cylinder_face(&mut cylinder, 100, 2.0, 9.0);
    cylinder.face_surfaces[1].carrier = cylinder.face_surfaces[0].carrier;
    assert_eq!(
        circles_of_faces(&[(0.0, 0.0)], cylinder, true),
        Some(ResolvedProfileSelection::Loops(vec![0]))
    );
}

#[test]
fn historical_extrude_to_distance_refuses_chain_longer_than_eight_states() {
    let sketch = make_sketch("f3d:model:sketch#dist_long_chain", vec![]);
    let mut topologies = vec![AsmHistoricalTopology::default(); 10];
    topologies[9].points = vec![10].into();
    topologies[9].point_positions = vec![AsmHistoricalPoint {
        point: 10,
        position: Point3::new(0.0, 0.0, 5.0),
    }]
    .into();
    let history = history_with_topologies(&topologies);
    assert_eq!(
        historical_extrude_to_distance(&sketch, 0.0, &[history], 9, 0),
        None
    );
}

#[test]
fn historical_extrude_to_distance_ignores_oblique_plane_origin() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPlane;

    let sketch = make_sketch("f3d:model:sketch#dist_oblique", vec![]);
    let oblique = |origin: Point3| {
        let topo0 = AsmHistoricalTopology::default();
        let topo1 = AsmHistoricalTopology {
            surfaces: vec![50].into(),
            surface_planes: vec![AsmHistoricalPlane {
                surface: 50,
                origin,
                normal: Vector3::new(0.0, 1.0, 1.0),
            }]
            .into(),
            ..Default::default()
        };
        let history = history_with_topologies(&[topo0, topo1]);
        historical_extrude_to_distance(&sketch, 0.0, &[history], 1, 0)
    };
    let at_zero = oblique(Point3::new(0.0, 0.0, 10.0));
    let shifted = oblique(Point3::new(0.0, 100.0, -90.0));
    assert_eq!(at_zero, shifted);
}

#[test]
fn vertical_edge_touching_a_separate_circle_does_not_select_it() {
    let name = "f3d:model:sketch#vertical_touch";
    let sk_id = SketchId::mint(name).unwrap();
    let circle = circle_entity(&sk_id, "c0", Point2::new(0.0, 0.0), 2.0);
    let sketch = make_sketch(name, vec![vec![circle.id().clone()]]);
    let mut topology = AsmHistoricalTopology::default();
    let push_edge =
        |topology: &mut AsmHistoricalTopology, face: i64, base: i64, pts: [(f64, f64, f64); 2]| {
            topology.faces.push(face);
            topology.face_loops.push(AsmHistoricalRelation {
                owner_ref: face,
                member_refs: vec![base],
            });
            topology.loops.push(base);
            topology.loop_coedges.push(AsmHistoricalRelation {
                owner_ref: base,
                member_refs: vec![base + 1],
            });
            topology.coedges.push(base + 1);
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge: base + 1,
                owner_loop: base,
                edge: base + 2,
                next: base + 1,
                previous: base + 1,
                radial_next: base + 1,
            });
            topology.edges.push(base + 2);
            topology.edge_vertices.push(AsmHistoricalEdge {
                edge: base + 2,
                start_vertex: base + 3,
                end_vertex: base + 4,
            });
            topology.vertices.extend([base + 3, base + 4]);
            topology.points.extend([base + 5, base + 6]);
            topology.vertex_points.extend([
                AsmHistoricalCarrierBinding {
                    entity: base + 3,
                    carrier: base + 5,
                },
                AsmHistoricalCarrierBinding {
                    entity: base + 4,
                    carrier: base + 6,
                },
            ]);
            topology.point_positions.extend([
                AsmHistoricalPoint {
                    point: base + 5,
                    position: Point3::new(pts[0].0, pts[0].1, pts[0].2),
                },
                AsmHistoricalPoint {
                    point: base + 6,
                    position: Point3::new(pts[1].0, pts[1].1, pts[1].2),
                },
            ]);
        };
    push_edge(
        &mut topology,
        1,
        10,
        [(2.0, 0.0, 0.0), (2.0, 0.0, 0.5 * EPS)],
    );
    push_edge(
        &mut topology,
        2,
        20,
        [(2.0, 0.0, 0.0), (2.0, 0.0, 0.5 * EPS)],
    );
    topology.surfaces.push(50);
    topology.face_surfaces.extend([
        AsmHistoricalCarrierBinding {
            entity: 1,
            carrier: 50,
        },
        AsmHistoricalCarrierBinding {
            entity: 2,
            carrier: 50,
        },
    ]);
    let deleted = history_with_topologies(&[topology.clone(), AsmHistoricalTopology::default()]);
    assert_eq!(
        walk_selection(&sketch, std::slice::from_ref(&circle), &deleted, 1, 0),
        None
    );
    let inserted = history_with_topologies(&[AsmHistoricalTopology::default(), topology]);
    assert_eq!(walk_selection(&sketch, &[circle], &inserted, 1, 0), None);
}

type RectSide<'a> = (i64, &'a [(f64, f64, f64)]);

#[test]
fn transition_inserted_circle_exterior_holds_rectangular_hole() {
    let name = "f3d:model:sketch#circle_around_rect";
    let sk_id = SketchId::mint(name).unwrap();
    let outer = circle_entity(&sk_id, "outer", Point2::new(0.0, 0.0), 10.0);
    let r0 = line_entity(
        &sk_id,
        "r0",
        Point2::new(-2.0, -2.0),
        Point2::new(2.0, -2.0),
    );
    let r1 = line_entity(&sk_id, "r1", Point2::new(2.0, -2.0), Point2::new(2.0, 2.0));
    let r2 = line_entity(&sk_id, "r2", Point2::new(2.0, 2.0), Point2::new(-2.0, 2.0));
    let r3 = line_entity(
        &sk_id,
        "r3",
        Point2::new(-2.0, 2.0),
        Point2::new(-2.0, -2.0),
    );
    let entities = vec![
        outer.clone(),
        r0.clone(),
        r1.clone(),
        r2.clone(),
        r3.clone(),
    ];
    let sketch = make_sketch(
        name,
        vec![
            vec![outer.id().clone()],
            vec![
                r0.id().clone(),
                r1.id().clone(),
                r2.id().clone(),
                r3.id().clone(),
            ],
        ],
    );
    let rect_sides: [RectSide<'_>; 4] = [
        (
            1000,
            &[
                (-2.0, -2.0, 0.0),
                (2.0, -2.0, 0.0),
                (2.0, -2.0, 5.0),
                (-2.0, -2.0, 5.0),
            ],
        ),
        (
            1100,
            &[
                (2.0, -2.0, 0.0),
                (2.0, 2.0, 0.0),
                (2.0, 2.0, 5.0),
                (2.0, -2.0, 5.0),
            ],
        ),
        (
            1200,
            &[
                (2.0, 2.0, 0.0),
                (-2.0, 2.0, 0.0),
                (-2.0, 2.0, 5.0),
                (2.0, 2.0, 5.0),
            ],
        ),
        (
            1300,
            &[
                (-2.0, 2.0, 0.0),
                (-2.0, -2.0, 0.0),
                (-2.0, -2.0, 5.0),
                (-2.0, 2.0, 5.0),
            ],
        ),
    ];
    let mut inserted = AsmHistoricalTopology::default();
    append_cylinder_face(&mut inserted, 500, 10.0, 0.0);
    for (face_id, pts) in rect_sides {
        inserted.faces.push(face_id);
        let loop_id = face_id + 1;
        inserted.loops.push(loop_id);
        inserted.face_loops.push(AsmHistoricalRelation {
            owner_ref: face_id,
            member_refs: vec![loop_id],
        });
        let mut coedges = Vec::new();
        let verts: Vec<i64> = pts
            .iter()
            .enumerate()
            .map(|(idx, &(x, y, z))| {
                let offset = i64::try_from(idx).unwrap();
                let v = face_id + 2 + offset;
                let p = face_id + 10 + offset;
                inserted.vertices.push(v);
                inserted.points.push(p);
                inserted.vertex_points.push(AsmHistoricalCarrierBinding {
                    entity: v,
                    carrier: p,
                });
                inserted.point_positions.push(AsmHistoricalPoint {
                    point: p,
                    position: Point3::new(x, y, z),
                });
                v
            })
            .collect();
        for i in 0..verts.len() {
            let offset = i64::try_from(i).unwrap();
            let c = face_id + 20 + offset;
            let e = face_id + 30 + offset;
            let next = face_id + 20 + i64::try_from((i + 1) % verts.len()).unwrap();
            let previous =
                face_id + 20 + i64::try_from((i + verts.len() - 1) % verts.len()).unwrap();
            inserted.coedges.push(c);
            inserted.edges.push(e);
            coedges.push(c);
            inserted.coedge_topology.push(AsmHistoricalCoedge {
                coedge: c,
                owner_loop: loop_id,
                edge: e,
                next,
                previous,
                radial_next: c,
            });
            inserted.edge_vertices.push(AsmHistoricalEdge {
                edge: e,
                start_vertex: verts[i],
                end_vertex: verts[(i + 1) % verts.len()],
            });
        }
        inserted.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_id,
            member_refs: coedges,
        });
    }
    let history = history_with_topologies(&[AsmHistoricalTopology::default(), inserted]);
    let got = walk_selection(&sketch, &entities, &history, 1, 0);
    assert_eq!(
        got,
        Some(ResolvedProfileSelection::Regions(vec![
            SketchProfileRegion::loops(0, vec![1]).unwrap(),
        ]))
    );
}

#[test]
fn resolve_historical_faces_matches_circle_radius() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalCurveAxis;

    let name = "f3d:model:sketch#concentric_face";
    let sk_id = SketchId::mint(name).unwrap();
    let c5 = circle_entity(&sk_id, "r5", Point2::new(0.0, 0.0), 5.0);
    let c8 = circle_entity(&sk_id, "r8", Point2::new(0.0, 0.0), 8.0);
    let entities = vec![c5.clone(), c8.clone()];
    let sketch = make_sketch(name, vec![vec![c5.id().clone()], vec![c8.id().clone()]]);
    let mut topo0 = cylinder_face_topology(0, 5.0, 0.0);
    topo0.loop_coedges[0].member_refs = vec![12];
    topo0.edge_curves.push(
        cadmpeg_f3d_native::history_records::AsmHistoricalOptionalCarrierBinding {
            entity: 20,
            carrier: Some(60),
        },
    );
    topo0.curves.push(60);
    topo0.curve_axes.push(AsmHistoricalCurveAxis {
        curve: 60,
        origin: Point3::new(0.0, 0.0, 0.0),
        direction: Vector3::new(0.0, 0.0, 1.0),
    });
    let mut topo1 = topo0.clone();
    topo1.points.push(999);
    topo1.point_positions.push(AsmHistoricalPoint {
        point: 999,
        position: Point3::new(0.0, 0.0, 10.0),
    });
    let history = history_with_topologies(&[topo0, topo1]);
    let got = crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: EPS,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        }
        .scoped(std::slice::from_ref(&history));
        super::super::resolve_historical_faces_to_sketch(
            &[10],
            &[sketch],
            scoped,
            std::slice::from_ref(&history),
            1,
            0,
            None,
        )
    });
    let (_, loops, ..) = got.expect("matched sketch");
    assert_eq!(loops, "0");
}

#[test]
fn split_carrier_resolves_duplicate_pair_records_by_record_id() {
    use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
    use cadmpeg_f3d_native::records::topology::sketch_profile::{
        DesignRegionIncidence, DesignSketchProfileRegionMember,
    };
    use std::num::NonZeroU32;

    let stream = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";
    let sk_id = SketchId::mint("f3d:model:sketch#dup_pair").unwrap();
    let rec1 = SketchEntity::new(
        cadmpeg_f3d_native::ids::neutral_sketch_record_id(&sk_id, 101),
        sk_id.clone(),
        line((0.0, 0.0), (5.0, 0.0)),
    );
    let rec2 = SketchEntity::new(
        cadmpeg_f3d_native::ids::neutral_sketch_record_id(&sk_id, 102),
        sk_id.clone(),
        line((5.0, 0.0), (10.0, 0.0)),
    );
    let entities = [rec1.clone(), rec2.clone()];
    let sketch = make_sketch("f3d:model:sketch#dup_pair", vec![]);
    let make_curve = |record_index: u32| {
        let mut c = crate::test_support::stream_sketch_curve(record_index, 42, 7);
        c.id = format!("{stream}:curve#{record_index}");
        c.owner_reference = Some(172);
        c
    };
    let curves: Vec<SketchCurveIdentity> = vec![make_curve(101), make_curve(102)];
    let one = DesignRegionIncidence::try_from(1).unwrap();
    let member = DesignSketchProfileRegionMember {
        kind: 2,
        kind_offset: 0,
        curve_primary_id: NonZeroU32::new(42).unwrap(),
        curve_primary_id_offset: 0,
        curve_secondary_id: Some(NonZeroU32::new(7).unwrap()),
        incidence_flag: false,
        incidence_values: [one, one],
        incidence_words_offset: 0,
    };
    let got = super::super::sketch_profile_member_split_carrier(
        stream, 172, &member, &sketch, &curves, &entities, EPS,
    );
    assert_eq!(got, Some(vec![rec1.id().clone(), rec2.id().clone()]));
}

#[test]
fn cap_replacement_clears_transition_assumptions_and_keeps_prior_flags() {
    use crate::design::geometry::profile_notes::ProfileNotes;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

    let name = "f3d:model:sketch#cap_clears_transition";
    let sk_id = SketchId::mint(name).unwrap();
    let s0 = line_entity(&sk_id, "s0", Point2::new(0.0, 0.0), Point2::new(10.0, 0.0));
    let s1 = line_entity(
        &sk_id,
        "s1",
        Point2::new(10.0, 0.0),
        Point2::new(10.0, 10.0),
    );
    let s2 = line_entity(
        &sk_id,
        "s2",
        Point2::new(10.0, 10.0),
        Point2::new(0.0, 10.0),
    );
    let s3 = line_entity(&sk_id, "s3", Point2::new(0.0, 10.0), Point2::new(0.0, 0.0));
    let div = line_entity(&sk_id, "div", Point2::new(5.0, 0.0), Point2::new(5.0, 10.0));
    let corner = |u: f64, v: f64| Point2::new(u * 2.0, 5.0 + v * 1.0);
    let straddling = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#straddling").unwrap(),
        sk_id.clone(),
        SketchGeometry::Curve(cadmpeg_ir::design::ops::sketch::PlanarCurve::Nurbs(
            PcurveNurbs::from_lanes(
                2,
                vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                vec![
                    corner(-1.0, -1.0),
                    corner(1.0, -1.0),
                    corner(1.0, 1.0),
                    corner(-1.0, 1.0),
                    corner(-1.0, -1.0),
                    corner(1.0, -1.0),
                ],
                None,
                true,
            )
            .unwrap(),
        )),
    );
    let entities = vec![
        s0.clone(),
        s1.clone(),
        s2.clone(),
        s3.clone(),
        div,
        straddling,
    ];
    // No stored loop for the full square, so `transition_profile_selection`
    // picks only the left half (via the interior triangle at z = 0) while
    // noting `ISLAND_ABSENCE` from `straddling`, and `cap_profile_selection`
    // replaces that pick with both halves matching the full cap at z = 5.
    let sketch = make_sketch(name, Vec::new());
    let inside_left = vec![(1.0, 4.0), (4.0, 4.0), (2.5, 6.0)];
    let full = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
    let topo1 = crate::test_support::history::plane_faces(&[
        (1, 0.0, vec![inside_left]),
        (2, 5.0, vec![full]),
    ]);
    let history = history_with_topologies(&[AsmHistoricalTopology::default(), topo1]);
    let group = extrude_group(vec![10]);
    crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        profile_work.note(ProfileNotes::POLYLINE_SIDE);
        let scope_histories = HashMap::new();
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: EPS,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        }
        .scoped(std::slice::from_ref(&history));
        let resolved = super::super::resolved_extrude_profile_selection(
            &sk_id,
            &group,
            &[],
            &sketch,
            scoped,
            super::super::ExtrudeTransition {
                history_state_id: Some(1),
                previous_history_state_id: Some(0),
                cut: false,
                reach: Some(5.0),
            },
        )
        .unwrap();
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = resolved else {
            panic!("expected cap replacement to resolve sketch regions, got {resolved:?}");
        };
        assert_eq!(regions.len(), 2);
        assert!(profile_work.assumed().holds(ProfileNotes::POLYLINE_SIDE));
        assert!(!profile_work.assumed().holds(ProfileNotes::ISLAND_ABSENCE));
    });
}

#[test]
fn sole_loop_with_non_construction_text_does_not_bind_loop_zero() {
    let sk_id = SketchId::mint("f3d:model:sketch#sole_loop_text").unwrap();
    let circle = circle_entity(&sk_id, "c0", Point2::new(0.0, 0.0), 2.0);
    let text = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#text").unwrap(),
        sk_id.clone(),
        SketchGeometry::Text(crate::design::sketches::SketchText {
            text: "A".into(),
            anchor: Point2::new(0.0, 0.0),
            height: cadmpeg_ir::scalar::PositiveLength::new(1.0).unwrap(),
            direction: [1.0, 0.0],
        }),
    );
    let sketch = make_sketch(
        "f3d:model:sketch#sole_loop_text",
        vec![vec![circle.id().clone()]],
    );
    let entities = [circle, text];
    let group = extrude_group(vec![10]);
    let member = make_member(group.record_index, 0, 10, None);
    crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: EPS,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        }
        .scoped(&[]);
        let resolved = super::super::resolved_extrude_profile_selection(
            &sk_id,
            &group,
            &[member],
            &sketch,
            scoped,
            super::super::ExtrudeTransition {
                history_state_id: None,
                previous_history_state_id: None,
                cut: false,
                reach: None,
            },
        )
        .unwrap();
        assert_ne!(
            resolved,
            ProfileRef::Planar(PlanarProfileRef::sketch_profiles(sk_id, vec![0]).unwrap())
        );
    });
}

#[test]
fn untyped_local_id_matching_surface_slot_does_not_bind_historical_face() {
    let topo = face_member_topology(false);
    let history = history_with_topologies(&[topo]);
    let group = extrude_group(vec![50]);
    let member = make_member(group.record_index, 0, 50, None);
    let mut note = None;
    let profile = super::super::historical_face_profile_selection(
        &[&group],
        &[member],
        Some(0),
        std::slice::from_ref(&history),
        &mut note,
    )
    .unwrap();
    assert_eq!(profile, None);
}

#[test]
fn historical_profile_face_candidates_climbs_loop_coedges() {
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

    let mut topo = face_member_topology(false);
    topo.coedges.push(20);
    topo.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: 11,
        member_refs: vec![20],
    });
    let faces = super::super::historical_profile_face_candidates(
        Some(AsmHistoricalEntityKind::Coedge),
        20,
        &topo,
    )
    .unwrap();
    assert!(
        faces.contains(&10),
        "expected loop_coedges to resolve face 10, got {faces:?}"
    );
}

#[test]
fn resolve_historical_faces_to_sketch_rejects_five_degree_tilt() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPlane;

    let angle = 5.0_f64.to_radians();
    let sk_id = SketchId::mint("f3d:model:sketch#tilted_face").unwrap();
    let circle = circle_entity(&sk_id, "c0", Point2::new(0.0, 0.0), 2.0);
    let entities = [circle.clone()];
    let mut sketch = make_sketch(
        "f3d:model:sketch#tilted_face",
        vec![vec![circle.id().clone()]],
    );
    sketch.frame = crate::design::sketches::SketchFrame {
        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        u_axis: cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        v_axis: cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(
            0.0,
            angle.cos(),
            angle.sin(),
        ))
        .unwrap(),
        normal: cadmpeg_ir::scalar::UnitVector3::normalized(Vector3::new(
            0.0,
            -angle.sin(),
            angle.cos(),
        ))
        .unwrap(),
    };
    let mut topo0 = face_member_topology(false);
    topo0.surface_planes = vec![AsmHistoricalPlane {
        surface: 50,
        origin: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
    }]
    .into();
    let mut topo1 = topo0.clone();
    topo1.points.push(999);
    topo1.point_positions.push(AsmHistoricalPoint {
        point: 999,
        position: Point3::new(0.0, 0.0, 10.0),
    });
    let history = history_with_topologies(&[topo0, topo1]);
    let got = crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: EPS,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        }
        .scoped(std::slice::from_ref(&history));
        super::super::resolve_historical_faces_to_sketch(
            &[10],
            &[sketch],
            scoped,
            std::slice::from_ref(&history),
            1,
            0,
            None,
        )
    });
    assert!(
        got.is_none(),
        "expected 5-degree tilt to be rejected: {got:?}"
    );
}

#[test]
fn transition_profile_selection_follows_more_than_eight_empty_steps() {
    let sk_id = SketchId::mint("f3d:model:sketch#empty_chain").unwrap();
    let circle = circle_entity(&sk_id, "c0", Point2::new(0.0, 0.0), 2.0);
    let entities = [circle.clone()];
    let sketch = make_sketch(
        "f3d:model:sketch#empty_chain",
        vec![vec![circle.id().clone()]],
    );
    let cap = vec![(0.0, 0.0), (2.0, 0.0), (0.0, 2.0)];
    let mut topologies = vec![AsmHistoricalTopology::default(); 10];
    topologies.push(crate::test_support::history::plane_faces(&[(
        1,
        5.0,
        vec![cap],
    )]));
    let history = history_with_topologies(&topologies);
    let got = crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
        let scoped = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: std::slice::from_ref(&history),
            scope_histories: &scope_histories,
            linear_tolerance: EPS,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        }
        .scoped(std::slice::from_ref(&history));
        transition_profile_selection(&sketch, scoped, 10, 0).unwrap()
    });
    assert!(
        got.is_some(),
        "expected 9 empty intermediate steps to resolve"
    );
}
