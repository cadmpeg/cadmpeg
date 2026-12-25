// SPDX-License-Identifier: Apache-2.0
//! Transition profile selection over spatial sketches.

use super::resolution_rules::{extrude_group, make_member};
use super::{spatial_line, spatial_profile};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    resolved_spatial_extrude_profile_selection, spatial_polyline_profile_containing_points,
    transition_spatial_profile_selection, ExtrudeProfileResolution,
};
use crate::design::sketches::{
    SpatialSketch, SpatialSketchEntity, SpatialSketchEntityUse, SpatialSketchGeometry,
    SpatialSketchProfile,
};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::ids::neutral_spatial_sketch_curve_id;
use crate::records::sketch_relations::SketchRelationOperand;
use cadmpeg_ir::design::ids::SpatialSketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use std::collections::HashMap;

/// A Sketch with a triangle at the origin, of the curves 100 to 102, and one
/// beside it, of the curves 200 to 202.
fn two_triangles(sketch_id: &SpatialSketchId) -> (SpatialSketch, [SpatialSketchEntity; 6]) {
    let entities = [
        spatial_line(
            sketch_id,
            100,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        ),
        spatial_line(
            sketch_id,
            101,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ),
        spatial_line(
            sketch_id,
            102,
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ),
        spatial_line(
            sketch_id,
            200,
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(12.0, 0.0, 0.0),
        ),
        spatial_line(
            sketch_id,
            201,
            Point3::new(12.0, 0.0, 0.0),
            Point3::new(10.0, 2.0, 0.0),
        ),
        spatial_line(
            sketch_id,
            202,
            Point3::new(10.0, 2.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
        ),
    ];
    let sketch = SpatialSketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        profiles: vec![
            spatial_profile(sketch_id, &[100, 101, 102]),
            spatial_profile(sketch_id, &[200, 201, 202]),
        ],
        native_ref: None,
    };
    (sketch, entities)
}

/// The topology of one triangular face.
fn triangular_face(corners: [Point3; 3]) -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![1].into(),
        loops: vec![10].into(),
        coedges: vec![20, 21, 22].into(),
        edges: vec![30, 31, 32].into(),
        vertices: vec![40, 41, 42].into(),
        points: vec![50, 51, 52].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 1,
            member_refs: vec![10],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![20, 21, 22],
        }]
        .into(),
        coedge_topology: [(20, 30, 21, 22), (21, 31, 22, 20), (22, 32, 20, 21)]
            .into_iter()
            .map(|(coedge, edge, next, previous)| AsmHistoricalCoedge {
                coedge,
                owner_loop: 10,
                edge,
                next,
                previous,
                radial_next: coedge,
            })
            .collect(),
        edge_vertices: [(30, 40, 41), (31, 41, 42), (32, 42, 40)]
            .into_iter()
            .map(|(edge, start_vertex, end_vertex)| AsmHistoricalEdge {
                edge,
                start_vertex,
                end_vertex,
            })
            .collect(),
        vertex_points: [(40, 50), (41, 51), (42, 52)]
            .into_iter()
            .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
            .collect(),
        point_positions: (50..)
            .zip(corners)
            .map(|(point, position)| AsmHistoricalPoint { point, position })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn spatial_transition_does_not_select_a_translated_equal_length_profile() {
    let sketch_id = SpatialSketchId::mint("f3d:model:spatial-sketch#transition").unwrap();
    let (sketch, entities) = two_triangles(&sketch_id);
    let topology = triangular_face([
        Point3::new(100.0, 0.0, 0.0),
        Point3::new(101.0, 0.0, 0.0),
        Point3::new(100.0, 1.0, 0.0),
    ]);
    let state = |state_id, topology, next_ref| {
        (
            AsmDeltaState {
                id: format!("history:state-{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 0,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            Vec::new(),
        )
    };
    let history = crate::test_support::history::history(
        "history".into(),
        0,
        None,
        false,
        vec![
            state(1, AsmHistoricalTopology::default(), None),
            state(2, topology, Some(1)),
        ],
    );
    assert_eq!(history.check_transitions(), Ok(()));
    assert!(history
        .states()
        .iter()
        .all(|state| history.topology(state).is_some()));

    assert_eq!(
        transition_spatial_profile_selection(&sketch, &entities, &[history], 2, 1, 1.0e-6).unwrap(),
        None
    );
}

#[test]
fn spatial_transition_withholds_when_any_profile_boundary_is_nonlinear() {
    let sketch_id = SpatialSketchId::mint("f3d:model:spatial-sketch#nonlinear").unwrap();
    let mut entities = vec![
        spatial_line(
            &sketch_id,
            100,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ),
        spatial_line(
            &sketch_id,
            101,
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ),
        spatial_line(
            &sketch_id,
            102,
            Point3::new(0.0, 2.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ),
    ];
    let arc_id = neutral_spatial_sketch_curve_id(&sketch_id, 200, 0);
    entities.push(SpatialSketchEntity::new(
        arc_id.clone(),
        sketch_id.clone(),
        SpatialSketchGeometry::arc(
            Point3::new(10.0, 10.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(1.0).unwrap(),
            [
                Angle::new(0.0).unwrap(),
                Angle::new(std::f64::consts::PI).unwrap(),
            ],
        )
        .unwrap(),
    ));
    let sketch = SpatialSketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        profiles: vec![
            spatial_profile(&sketch_id, &[100, 101, 102]),
            SpatialSketchProfile::new(
                Point3::new(10.0, 10.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                vec![SpatialSketchEntityUse {
                    entity: arc_id,
                    reversed: false,
                }],
            )
            .expect("fixture collection admission"),
        ],
        native_ref: None,
    };
    let points = [
        Point3::new(0.25, 0.25, 0.0),
        Point3::new(0.5, 0.25, 0.0),
        Point3::new(0.25, 0.5, 0.0),
    ];

    assert_eq!(
        spatial_polyline_profile_containing_points(&sketch, &entities, &points, 1.0e-6),
        None
    );
    let polyline_only = SpatialSketch {
        profiles: vec![sketch.profiles[0].clone()],
        ..sketch
    };
    assert_eq!(
        spatial_polyline_profile_containing_points(&polyline_only, &entities, &points, 1.0e-6),
        Some(0)
    );
}

#[test]
fn spatial_transition_skips_an_elliptical_profile_that_cannot_hold_the_face() {
    let sketch_id =
        cadmpeg_ir::design::ids::SpatialSketchId::mint("f3d:model:spatial-sketch#elliptical")
            .unwrap();
    let ellipse_id = neutral_spatial_sketch_curve_id(&sketch_id, 200, 0);
    let entities = [
        spatial_line(
            &sketch_id,
            100,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ),
        spatial_line(
            &sketch_id,
            101,
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
        ),
        spatial_line(
            &sketch_id,
            102,
            Point3::new(0.0, 2.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ),
        SpatialSketchEntity::new(
            ellipse_id.clone(),
            sketch_id.clone(),
            SpatialSketchGeometry::ellipse(
                Point3::new(10.0, 10.0, 0.0),
                [Vector3::new(0.0, 1.0, 0.0), Vector3::new(-1.0, 0.0, 0.0)],
                [
                    PositiveLength::new(3.0).unwrap(),
                    PositiveLength::new(1.0).unwrap(),
                ],
                None,
            )
            .unwrap(),
        ),
    ];
    let sketch = SpatialSketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        profiles: vec![
            spatial_profile(&sketch_id, &[100, 101, 102]),
            SpatialSketchProfile::new(
                Point3::new(10.0, 10.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, 1.0, 0.0),
                vec![SpatialSketchEntityUse {
                    entity: ellipse_id,
                    reversed: false,
                }],
            )
            .expect("fixture collection admission"),
        ],
        native_ref: None,
    };
    let selected = |points: &[Point3]| {
        spatial_polyline_profile_containing_points(&sketch, &entities, points, 1.0e-6)
    };
    assert_eq!(
        selected(&[
            Point3::new(0.25, 0.25, 0.0),
            Point3::new(0.5, 0.25, 0.0),
            Point3::new(0.25, 0.5, 0.0),
        ]),
        Some(0)
    );
    // Points in the box of the ellipse, whose major axis is along y.
    assert_eq!(
        selected(&[
            Point3::new(10.0, 12.5, 0.0),
            Point3::new(10.5, 10.0, 0.0),
            Point3::new(9.5, 10.0, 0.0),
        ]),
        None
    );
}

/// Members that name two profiles contradict their group. The transition alone
/// selects the first profile here, and it does not settle the contradiction.
#[test]
fn members_that_name_two_profiles_select_none_beside_an_unresolved_member() {
    crate::test_support::with_decode_context(|ctx| {
        let sketch_id = SpatialSketchId::mint("f3d:model:spatial-sketch#contradiction").unwrap();
        let (sketch, entities) = two_triangles(&sketch_id);
        let inserted = triangular_face([
            Point3::new(0.25, 0.25, 0.0),
            Point3::new(0.5, 0.25, 0.0),
            Point3::new(0.25, 0.5, 0.0),
        ]);
        let histories = [crate::test_support::history::history_of_topologies(
            "f3d:history",
            "f3d:history",
            [AsmHistoricalTopology::default(), inserted],
        )];
        let profile_work = ProfileGeometryWork::new();
        let resolution = ExtrudeProfileResolution {
            entities: &[],
            spatial_sketches: &[],
            spatial_entities: &entities,
            histories: &histories,
            scope_histories: &HashMap::new(),
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        };
        let selected = |curves: [Option<u64>; 3]| {
            let mut group = extrude_group(vec![10]);
            group.try_set_members(vec![10, 11, 12]).unwrap();
            let members: Vec<_> = (0..)
                .zip(curves)
                .map(|(ordinal, curve)| {
                    let geometry = curve.map(|primary_id| SketchRelationOperand::Curve {
                        record_index: 20 + ordinal,
                        primary_id,
                        secondary_id: 0,
                    });
                    make_member(group.record_index, ordinal, 10 + ordinal, geometry)
                })
                .collect();
            resolved_spatial_extrude_profile_selection(
                &group,
                &members,
                &sketch,
                &[],
                resolution.scoped(&histories),
                Some(1),
                Some(0),
            )
            .unwrap()
        };
        let (first, second) = (Some(100), Some(200));
        // One curve of no profile, and one member without geometry.
        for unresolved in [Some(300), None] {
            assert_eq!(selected([first, unresolved, first]), Some(0));
            assert_eq!(selected([first, second, unresolved]), None);
            assert_eq!(selected([unresolved, first, second]), None);
        }
    });
}
