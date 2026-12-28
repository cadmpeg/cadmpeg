// SPDX-License-Identifier: Apache-2.0
//! Regression tests for historical face matching, text guards, and chain walks.

use std::collections::HashMap;

use super::resolution_rules::{
    circle_entity, extrude_group, face_member_topology, history_with_topologies, make_member,
    make_sketch, EPS,
};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{transition_profile_selection, ExtrudeProfileResolution};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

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
    let faces = topo.entity_faces(AsmHistoricalEntityKind::Coedge, 20, true, true);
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

#[test]
fn half_line_span_match_records_loss_note() {
    use crate::design::geometry::profile_notes::ProfileNotes;
    use crate::design::profile_select::selection_containing_points;

    let sk_id = SketchId::mint("f3d:model:sketch#half_line_note").unwrap();
    let line = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#half-line").unwrap(),
        sk_id.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let sketch = make_sketch(
        "f3d:model:sketch#half_line_note",
        vec![vec![line.id().clone()]],
    );
    let pts = [Point3::new(1.0, 0.0, 0.0), Point3::new(7.0, 0.0, 0.0)];
    let got = crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let selected =
            selection_containing_points(&sketch, &[line], &pts, EPS, &work, ctx).unwrap();
        assert!(selected.is_some());
        assert!(work.assumed().holds(ProfileNotes::HALF_LINE_SPAN));
        work.finish_selection();
        work.losses()
    });
    assert!(got.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureProfileHalfLineSpanAssumed.kind()
    }));
}
