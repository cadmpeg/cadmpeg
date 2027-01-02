// SPDX-License-Identifier: Apache-2.0
//! Regression tests for historical face matching, text guards, and chain walks.

use crate::design::scope_histories::ScopeHistories;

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
        SketchGeometry::Text(Box::new(
            cadmpeg_f3d_native::records::sketch_geometry::SketchText {
                text: "A".to_owned(),
                ..crate::test_support::sketch_text::neutral_text_record()
            },
        )),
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
        let scope_histories = ScopeHistories::default();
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
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
        .unwrap();
        assert_ne!(
            resolved,
            ProfileRef::Planar(PlanarProfileRef::sketch_profiles(sk_id, vec![0]).unwrap())
        );
    });
}

#[test]
fn untyped_local_id_with_cross_family_collision_does_not_bind_historical_face() {
    let mut topo = face_member_topology(false);
    // Face 10 owns loop 11 and surface 50; add a second face whose loop also uses slot 50.
    topo.faces.push(20);
    topo.loops.push(50);
    topo.face_loops.push(AsmHistoricalRelation {
        owner_ref: 20,
        member_refs: vec![50],
    });
    let history = history_with_topologies(&[topo]);
    let group = extrude_group(vec![50]);
    let mut member = make_member(group.record_index, 0, 50, None);
    member.local_id = 50;
    let mut note = None;
    let mut untyped_note = None;
    let profile = super::super::historical_face_profile_selection(
        &[&group],
        &[member],
        Some(0),
        std::slice::from_ref(&history),
        &mut note,
        &mut untyped_note,
    );
    assert_eq!(profile, None);
    assert!(untyped_note.is_none());
}

#[test]
fn untyped_local_id_unique_match_emits_assumed_loss() {
    let topo = face_member_topology(false);
    let history = history_with_topologies(&[topo]);
    let group = extrude_group(vec![11]);
    let mut member = make_member(group.record_index, 0, 11, None);
    member.local_id = 11;
    let mut note = None;
    let mut untyped_note = None;
    let profile = super::super::historical_face_profile_selection(
        &[&group],
        &[member],
        Some(0),
        std::slice::from_ref(&history),
        &mut note,
        &mut untyped_note,
    );
    assert!(profile.is_some());
    assert_eq!(
        untyped_note.map(|loss| loss.code),
        Some(crate::loss::F3dLossCode::FeatureProfileUntypedLocalIdAssumed.kind()),
    );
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
    sketch.frame = crate::design::sketches::SketchFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, -angle.sin(), angle.cos()),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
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
        let scope_histories = ScopeHistories::default();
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
        let scope_histories = ScopeHistories::default();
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
        transition_profile_selection(
            &sketch,
            scoped,
            10,
            0,
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
        .unwrap()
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

#[test]
fn edge_entity_faces_follows_loop_coedges_over_disagreeing_owner_loop() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalCoedge;
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

    let mut topo = face_member_topology(false);
    topo.faces.push(20);
    topo.loops.push(21);
    topo.face_loops.push(AsmHistoricalRelation {
        owner_ref: 20,
        member_refs: vec![21],
    });
    topo.coedges.push(30);
    topo.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: 11,
        member_refs: vec![30],
    });
    topo.coedge_topology.push(AsmHistoricalCoedge {
        coedge: 30,
        owner_loop: 21,
        edge: 40,
        next: 30,
        previous: 30,
        radial_next: 30,
    });
    let faces = topo.entity_faces(AsmHistoricalEntityKind::Edge, 40, true, true);
    assert!(
        faces.contains(&10),
        "expected loop_coedges face 10: {faces:?}"
    );
    assert!(
        !faces.contains(&20),
        "must not insert disagreeing owner_loop face 20: {faces:?}"
    );
}

#[test]
fn axes_parallel_handles_tiny_angular_tolerance() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    let slightly_off = Vector3::new(5.0e-10, 0.0, 1.0);
    let beyond = Vector3::new(2.0e-9, 0.0, 1.0);
    assert!(super::super::axes_parallel(slightly_off, normal, 1.0e-9));
    assert!(!super::super::axes_parallel(beyond, normal, 1.0e-9));
}

#[test]
fn region_division_skipped_emits_loss_code() {
    use crate::design::profiles::SketchProfileRegion;

    let sk_id = SketchId::mint("f3d:model:sketch#div_skip").unwrap();
    let outer = circle_entity(&sk_id, "outer", Point2::new(0.0, 0.0), 4.0);
    let inner = circle_entity(&sk_id, "inner", Point2::new(0.0, 0.0), 1.0);
    let chord = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#div-chord").unwrap(),
        sk_id.clone(),
        SketchGeometry::line(Point2::new(-5.0, 2.0), Point2::new(5.0, 2.0)).unwrap(),
    );
    let sketch = make_sketch(
        "f3d:model:sketch#div_skip",
        vec![vec![outer.id().clone()], vec![inner.id().clone()]],
    );
    let entities = [outer, inner, chord];
    let mut profile = ProfileRef::Planar(
        PlanarProfileRef::sketch_regions(
            sk_id,
            vec![SketchProfileRegion::loops(0, vec![]).unwrap()],
        )
        .unwrap(),
    );
    let mut losses = Vec::new();
    let result = crate::test_support::with_decode_context(|ctx| {
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = ScopeHistories::default();
        let resolution = ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: EPS,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx,
        };
        super::super::divide_loop_regions(
            &mut profile,
            std::slice::from_ref(&sketch),
            &resolution,
            None,
            "extrude#1",
            &mut losses,
        )
    });
    assert!(result.is_none());
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureProfileRegionDivisionSkipped.kind()
    }));
}
