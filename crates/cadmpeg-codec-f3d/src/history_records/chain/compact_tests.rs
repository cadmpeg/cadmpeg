// SPDX-License-Identifier: Apache-2.0
//! Tests for compact historical records, shared copy-on-write edits, and closure replay.

use crate::history_records::{AsmHistoricalEdgeSample, AsmHistoricalPersistentSubentityTag};
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn edge_sample_is_compact_and_round_trips_both_shapes() {
    assert!(
        std::mem::size_of::<AsmHistoricalEdgeSample>() <= 72,
        "AsmHistoricalEdgeSample grew to {} bytes",
        std::mem::size_of::<AsmHistoricalEdgeSample>()
    );
    let origin = Point3::new(1.0, 2.0, 3.0);
    let tangent = Vector3::new(0.0, 1.0, 0.0);
    let compact = AsmHistoricalEdgeSample::compact(7, origin, Some(tangent));
    let compact_json = serde_json::to_string(&compact).unwrap();
    assert!(!compact_json.contains("\"bounds\""));
    assert!(!compact_json.contains("\"carrier\""));
    let compact_back: AsmHistoricalEdgeSample = serde_json::from_str(&compact_json).unwrap();
    assert_eq!(compact_back, compact);

    let carrier = crate::history_records::HistoricalEdgeCarrier {
        curve: crate::history_records::HistoricalEdgeCurve::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::new(
                cadmpeg_ir::units::FinitePoint3::new(origin).unwrap(),
                cadmpeg_ir::units::UnitVector3::new(tangent).unwrap(),
            ),
        ),
        range: cadmpeg_ir::topology::ParameterInterval::new([0.0, 2.0]).unwrap(),
    };
    let full = AsmHistoricalEdgeSample::new(
        9,
        origin,
        None,
        Some([origin, Point3::new(1.0, 4.0, 3.0)]),
        Some(carrier),
    );
    let full_json = serde_json::to_string(&full).unwrap();
    assert!(full_json.contains("\"bounds\""));
    assert!(full_json.contains("\"carrier\""));
    assert!(!full_json.contains("\"tangent\""));
    let full_back: AsmHistoricalEdgeSample = serde_json::from_str(&full_json).unwrap();
    assert_eq!(full_back, full);
}

#[test]
fn persistent_subentity_tag_shares_arc_payload_and_round_trips() {
    let tag = AsmHistoricalPersistentSubentityTag {
        entity_kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind::Face,
        entity_ref: 42,
        selector: 7,
        token: "tok".into(),
        token_integer: 3,
        discriminator: 0,
        design_references: vec![10, 20, 30].into(),
        ordinal: 1,
    };
    let cloned = tag.clone();
    assert!(tag.token.ptr_eq(&cloned.token));
    assert_eq!(tag.token.as_str(), "tok");
    assert!(std::sync::Arc::ptr_eq(
        &tag.design_references,
        &cloned.design_references
    ));
    let json = serde_json::to_string(&tag).unwrap();
    let back: AsmHistoricalPersistentSubentityTag = serde_json::from_str(&json).unwrap();
    assert_eq!(back, tag);
}

#[test]
fn replace_key_runs_shared_matches_unique_in_place() {
    let base: Vec<AsmHistoricalEdgeSample> = (0_i32..20)
        .map(|k| {
            AsmHistoricalEdgeSample::compact(
                i64::from(k) * 2,
                Point3::new(f64::from(k), 0.0, 0.0),
                None,
            )
        })
        .collect();
    let mut unique: crate::history_records::SharedVec<AsmHistoricalEdgeSample> =
        base.clone().into();
    let mut shared: crate::history_records::SharedVec<AsmHistoricalEdgeSample> = base.into();
    let pin = shared.clone();
    assert!(unique.is_unique());
    assert!(!shared.is_unique());

    let ins_a = [
        AsmHistoricalEdgeSample::compact(3, Point3::new(3.0, 1.0, 0.0), None),
        AsmHistoricalEdgeSample::compact(3, Point3::new(3.0, 2.0, 0.0), None),
    ];
    let rep_b = [AsmHistoricalEdgeSample::compact(
        10,
        Point3::new(10.0, 9.0, 0.0),
        None,
    )];
    let ins_c = [AsmHistoricalEdgeSample::compact(
        17,
        Point3::new(17.0, 1.0, 0.0),
        None,
    )];
    let edits = [(3, &ins_a[..]), (10, &rep_b[..]), (17, &ins_c[..])];
    let removed = [4, 20];

    super::replace_key_runs_shared(&mut unique, |r| r.edge, edits, &removed).unwrap();
    super::replace_key_runs_shared(&mut shared, |r| r.edge, edits, &removed).unwrap();
    assert_eq!(unique, shared);
    assert_eq!(pin.len(), 20);
    assert!(!unique.arc_ptr_eq(&shared));

    let err_u = super::replace_key_runs_shared(&mut unique, |r| r.edge, [], &[999]);
    let err_s = super::replace_key_runs_shared(&mut shared, |r| r.edge, [], &[999]);
    assert_eq!(err_u, Err(super::AsmTransitionError::RemovedRowAbsent));
    assert_eq!(err_s, Err(super::AsmTransitionError::RemovedRowAbsent));
}

#[test]
fn apply_topology_for_body_closures_matches_full_on_closure_tables() {
    let history = super::tests::chain();
    let base_state = history
        .states()
        .iter()
        .find(|state| state.state_id == 0)
        .unwrap();
    let next_state = history
        .states()
        .iter()
        .find(|state| state.state_id == 1)
        .unwrap();
    let base = history.topology(base_state).unwrap();
    let transition = next_state.transition.as_ref().unwrap();
    let mut full = (*base).clone();
    let mut closures = (*base).clone();
    transition
        .apply_topology_without_envelopes(&mut full)
        .unwrap();
    transition
        .apply_topology_for_body_closures(&mut closures, true)
        .unwrap();
    assert_eq!(closures.bodies, full.bodies);
    assert_eq!(closures.body_regions, full.body_regions);
    assert_eq!(closures.region_shells, full.region_shells);
    assert_eq!(closures.shell_faces, full.shell_faces);
    assert_eq!(closures.shell_wire_edges, full.shell_wire_edges);
    assert_eq!(closures.shell_free_vertices, full.shell_free_vertices);
    assert_eq!(closures.face_loops, full.face_loops);
    assert_eq!(closures.loop_coedges, full.loop_coedges);
    assert_eq!(closures.coedge_topology, full.coedge_topology);
    assert_eq!(closures.edge_vertices, full.edge_vertices);
    assert_eq!(closures.face_surfaces, full.face_surfaces);
    assert_eq!(closures.vertex_points, full.vertex_points);
    assert_eq!(closures.edge_curves, full.edge_curves);
    assert_eq!(closures.coedge_pcurves, full.coedge_pcurves);
    assert_eq!(closures.surface_planes, full.surface_planes);
    assert_eq!(closures.surface_cylinders, full.surface_cylinders);
    assert_eq!(closures.curve_axes, full.curve_axes);
    assert_eq!(closures.has_retained_rows(), full.has_retained_rows());
}
