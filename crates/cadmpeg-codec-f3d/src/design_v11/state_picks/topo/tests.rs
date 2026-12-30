// SPDX-License-Identifier: Apache-2.0

use super::super::{PosKey, ScopeMeta, ScopeStates};
use super::{BaseGeometry, TopoIndex};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::{ContainerId, EvaluationId, FeatureId};
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{PointId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::transform::Transform;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn scope_states_build_matches_serial_with_parallel_overlay_merge() {
    let scope_def = ProductDefinitionId::mint("f3d:doc:product-def#root").unwrap();
    let container_id = ContainerId::mint("f3d:model:timeline#t-root").unwrap();
    let feature_id = FeatureId::mint("f3d:model:feature#f0").unwrap();
    let member = Member::Feature(feature_id);
    let pos = Position::After(member.clone());

    let mut ir = CadIr::empty();
    let container: Container = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "kind": "ordered",
        "value": {
            "id": container_id.as_str(),
            "kind": "timeline",
            "members": [member],
            "folders": [],
            "rollback": {"kind": "end"}
        }
    }))
    .unwrap();
    ir.design.containers.push(container);
    ir.design.scopes.push(DesignScope {
        definition: scope_def.clone(),
        roots: vec![container_id.clone()],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });

    let shared_pid = PointId::mint("f3d:brep:point#shared").unwrap();
    let eval_count = 64_u32;
    let mut prev_id: Option<EvaluationId> = None;
    for i in 0..eval_count {
        let eid = EvaluationId::mint(format!("f3d:eval:evaluation#{i}")).unwrap();
        let mut records = Topology::default();
        let unique_pid = PointId::mint(format!("f3d:brep:point#{i}")).unwrap();
        records.points.push(Point::new(
            unique_pid,
            FinitePoint3::new(Point3::new(f64::from(i), 0.0, 0.0)).unwrap(),
            None,
        ));
        if i == 0 || i == 15 || i == 40 || i == eval_count - 1 {
            records.points.push(Point::new(
                shared_pid.clone(),
                FinitePoint3::new(Point3::new(f64::from(i), 1.0, 2.0)).unwrap(),
                None,
            ));
        }
        let base = match &prev_id {
            None => StateBase::Empty,
            Some(prev) => StateBase::Evaluation(prev.clone()),
        };
        let of = if i == eval_count - 1 {
            Evaluated::State(pos.clone())
        } else {
            Evaluated::State(Position::Start(container_id.clone()))
        };
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base,
                delta: StateDelta {
                    records,
                    ..StateDelta::default()
                },
            }),
            ..Evaluation::new(
                eid.clone(),
                scope_def.clone(),
                of,
                EvaluationStatus::Current,
            )
        });
        prev_id = Some(eid);
    }

    let base = BaseGeometry::new(&ir.geometry);
    let meta_serial = ScopeMeta::collect(&ir, &scope_def).unwrap();
    let serial = ScopeStates::build_with_workers(
        &base,
        &ir.design.scopes,
        &ir.design.evaluations,
        &scope_def,
        meta_serial,
        &cadmpeg_core::decode::ResourceLimits::default(),
        1,
    )
    .unwrap();

    let meta_par = ScopeMeta::collect(&ir, &scope_def).unwrap();
    let parallel = ScopeStates::build_with_workers(
        &base,
        &ir.design.scopes,
        &ir.design.evaluations,
        &scope_def,
        meta_par,
        &cadmpeg_core::decode::ResourceLimits::default(),
        8,
    )
    .unwrap();

    let serial_pts: BTreeMap<_, _> = serial
        .topo
        .changed
        .points
        .iter()
        .map(|(k, v)| (*k, v.position().get()))
        .collect();
    let parallel_pts: BTreeMap<_, _> = parallel
        .topo
        .changed
        .points
        .iter()
        .map(|(k, v)| (*k, v.position().get()))
        .collect();
    assert_eq!(parallel_pts, serial_pts);
    assert_eq!(
        parallel.topo.changed.points["f3d:brep:point#shared"]
            .position()
            .get(),
        Point3::new(f64::from(eval_count - 1), 1.0, 2.0)
    );
    assert_eq!(
        parallel.evaluations.contains_key(&(PosKey::of(&pos), None)),
        serial.evaluations.contains_key(&(PosKey::of(&pos), None))
    );
    assert_eq!(parallel.pool.faces.len(), serial.pool.faces.len());
}

#[test]
fn a_changed_curve_without_an_inline_form_hides_the_curve_of_the_model() {
    let model = cadmpeg_ir::examples::unit_cube()
        .expect("unit cube fixture is admitted")
        .geometry;
    let edge = &model.edges[0];
    let mut unread = model
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.carrier.curve())
        .unwrap()
        .clone();
    unread.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let state = Topology {
        curves: vec![unread],
        ..Topology::default()
    };
    let base = BaseGeometry::new(&model);
    let mut topo = TopoIndex::new(&base.layer);
    assert!(topo.edge_inline_curve(&edge.id, true).is_some());

    topo.changed.record(&state);

    assert_eq!(topo.edge_inline_curve(&edge.id, true), None);
}

#[test]
fn a_face_has_the_normal_of_each_stored_state_unless_a_transform_places_its_body() {
    let mut model = cadmpeg_ir::examples::unit_cube()
        .expect("unit cube fixture is admitted")
        .geometry;
    let face = model.faces[0].clone();
    let mut turned = model
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .unwrap()
        .clone();
    let slanted = Vector3::new(0.6, 0.0, 0.8);
    turned.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            slanted,
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    ));
    let state = Topology {
        surfaces: vec![turned],
        ..Topology::default()
    };
    let normals = |model: &Topology| {
        let base = BaseGeometry::new(model);
        let mut topo = TopoIndex::new(&base.layer);
        topo.stored = vec![model, &state];
        topo.stored_plane_normals(&face.id)
    };

    let found = normals(&model).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found[1].as_raw().dot(slanted) > 0.999_999);
    assert!(found[0].as_raw().dot(slanted) < 0.9);

    model.bodies[0].transform = Transform::from_columns([
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(-1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ]);
    assert!(normals(&model).is_none());
}
