// SPDX-License-Identifier: Apache-2.0
//! Synthetic tests for symmetric extrude span measure resolution (#3750).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::ResourceLimits as DecodeLimits;

use super::*;
use crate::brep::Topology;
use crate::design::construction::{Construction, FrameValue};
use crate::design::dimension::Dimension;
use crate::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use crate::design::ids::SketchId;
use crate::design::ops::shared::Span;
use crate::design::ops::sketch::{Sketch, SketchPlane, SketchSolve, SolveState};
use crate::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use crate::design::options::{
    BodyForm, Boolean, BooleanOp, ProfileRef, SolidOutput, SymmetricMeasure,
};
use crate::design::selection::{PickTarget, Picked, Picks, Selection};
use crate::geometry::analytic::PlaneSurface;
use crate::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::ids::{FaceId, RegionId, ShellId, SurfaceId};
use crate::math::{Point3, Vector3};
use crate::scalar::Length;
use crate::scalar::UnitVector3;
use crate::topology::{Body, BodyKind, Face, FaceLoops, Region, Sense, Shell};
use crate::transform::Transform;

fn container_id(key: u32) -> crate::design::ids::ContainerId {
    id("container", key)
}

fn sketch_id(key: u32) -> SketchId {
    id("sketch", key)
}

fn eval_id(key: u32) -> crate::design::ids::EvaluationId {
    id("evaluation", key)
}

fn shell_id(key: u32) -> ShellId {
    id("shell", key)
}

fn region_id(key: u32) -> RegionId {
    id("region", key)
}

fn face_id(key: u32) -> FaceId {
    id("face", key)
}

fn surface_id(key: u32) -> SurfaceId {
    id("surface", key)
}

fn body_id(key: u32) -> BodyId {
    id("body", key)
}

fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
    let len = (x * x + y * y + z * z).sqrt();
    UnitVector3::new(Vector3::new(x / len, y / len, z / len)).unwrap()
}

fn ortho_axes(normal: UnitVector3) -> (UnitVector3, UnitVector3) {
    let n: Vector3 = normal.into();
    let u_unit = crate::scalar::reference::ReferenceRule::SLDPRT_MATE.direction(normal);
    let vu: Vector3 = u_unit.into();
    let v = Vector3::new(
        n.y * vu.z - n.z * vu.y,
        n.z * vu.x - n.x * vu.z,
        n.x * vu.y - n.y * vu.x,
    );
    (u_unit, unit(v.x, v.y, v.z))
}

fn placed_sketch(id_num: u32, owner: FeatureId, origin: Point3, normal: UnitVector3) -> Sketch {
    let (x_axis, y_axis) = ortho_axes(normal);
    let frame = FrameValue {
        origin: FinitePoint3::new(origin).unwrap(),
        x_axis,
        y_axis,
        z_axis: normal,
    };
    Sketch::new(
        sketch_id(id_num),
        owner,
        SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(frame),
            resolved_in: BTreeMap::new(),
        })),
        SketchSolve {
            state: Some(SolveState::Full),
            ..SketchSolve::new(EvaluationStatus::Current)
        },
    )
}

fn add_box_caps_to_topology(
    topo: &mut Topology,
    body_num: u32,
    body_name: Option<&str>,
    body_transform: Option<Transform>,
    origin: Point3,
    normal: UnitVector3,
    cap_specs: &[(u32, f64)],
) {
    let b_id = body_id(body_num);
    let r_id = region_id(body_num);
    let s_id = shell_id(body_num);
    let (u_axis, _) = ortho_axes(normal);
    let vn: Vector3 = normal.into();
    let vu: Vector3 = u_axis.into();

    topo.bodies.push(Body {
        transform: body_transform,
        name: body_name.map(str::to_owned),
        ..Body::new(b_id.clone(), BodyKind::Solid)
    });
    topo.regions
        .push(Region::new(r_id.clone(), b_id, vec![s_id.clone()]));
    topo.shells.push(Shell::new(s_id.clone(), r_id));

    for &(k, d) in cap_specs {
        let p = Point3::new(
            origin.x + vn.x * d,
            origin.y + vn.y * d,
            origin.z + vn.z * d,
        );
        let plane = PlaneSurface::try_new(p, vn, vu).unwrap();
        let surf_id = surface_id(k);
        let fc_id = face_id(k);
        topo.surfaces.push(Surface::new(
            surf_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        ));
        topo.faces.push(Face::new(
            fc_id,
            s_id.clone(),
            surf_id,
            Sense::Forward,
            FaceLoops::unspecified(Vec::new()),
        ));
    }
}

fn symmetric_extrude_feature(
    fid: u32,
    feat_name: Option<&str>,
    sk_id: u32,
    amount: f64,
    measure: Option<SymmetricMeasure>,
    origin: Option<ExtrudeOrigin>,
    boolean: Boolean,
) -> Feature {
    let profile: ProfileRef = Selection::new(
        Anchor::Input,
        Picks::Named(
            Members::try_from(vec![Picked::new(PickTarget::Sketch(sketch_id(sk_id)))]).unwrap(),
        ),
    );
    Feature {
        name: feat_name.map(str::to_owned),
        ..Feature::new(
            feature(fid),
            FeatureDefinition::new(FeatureOperation::Extrude(Box::new(Extrude {
                direction: Some(ExtrudeDirection::ProfileNormal { reversed: None }),
                origin,
                span: Some(Span::Symmetric {
                    amount: Some(Dimension::Literal(Length::new(amount).unwrap())),
                    measure,
                    limit: None,
                }),
                ..Extrude::new(
                    profile,
                    SolidOutput {
                        body: Some(BodyForm::Solid),
                        boolean: Some(boolean),
                        ..SolidOutput::new()
                    },
                )
            }))),
        )
    }
}

fn build_doc(
    features: Vec<Feature>,
    sketches: Vec<Sketch>,
    evaluations: Vec<Evaluation>,
    members: Vec<Member>,
) -> CadIr {
    let mut ir = CadIr::empty();
    let cid = container_id(1);
    ir.design.scopes.push(DesignScope {
        definition: definition(),
        roots: vec![cid.clone()],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.containers.push(Container::Ordered {
        id: cid,
        name: None,
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    ir.design.features = features;
    ir.design.sketches = sketches;
    ir.design.evaluations = evaluations;
    ir
}

fn eval_snapshot(id_num: u32, pos: Position, topo: Topology) -> Evaluation {
    Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: topo,
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            eval_id(id_num),
            definition(),
            Evaluated::State(pos),
            EvaluationStatus::Current,
        )
    }
}

fn span_doc(
    features: Vec<Feature>,
    origin: Point3,
    normal: UnitVector3,
    before: Topology,
    after: Topology,
) -> CadIr {
    let members = features
        .iter()
        .map(|extrude| Member::Feature(extrude.id.clone()))
        .collect();
    build_doc(
        features,
        vec![placed_sketch(1, feature(2), origin, normal)],
        vec![
            eval_snapshot(1, Position::Start(container_id(1)), before),
            eval_snapshot(2, Position::After(Member::Feature(feature(2))), after),
        ],
        members,
    )
}

#[test]
fn resolves_total_and_per_side_from_cap_planes_with_same_positive_amount() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);

    let mut before = Topology::default();
    add_box_caps_to_topology(
        &mut before,
        1,
        Some("PreExisting"),
        None,
        origin,
        n,
        &[(1, 100.0)],
    );
    let mut after_total = before.clone();
    add_box_caps_to_topology(
        &mut after_total,
        2,
        Some("ExtBody"),
        None,
        origin,
        n,
        &[(10, -5.0), (11, 5.0)],
    );
    let doc_total = span_doc(
        vec![symmetric_extrude_feature(
            2,
            Some("SymTotal"),
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        before.clone(),
        after_total,
    );
    assert_eq!(
        doc_total.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::Total)
    );

    let mut after_per_side = before;
    add_box_caps_to_topology(
        &mut after_per_side,
        2,
        Some("ExtBody"),
        None,
        origin,
        n,
        &[(10, -10.0), (11, 10.0)],
    );
    let doc_per_side = span_doc(
        vec![symmetric_extrude_feature(
            2,
            Some("SymPerSide"),
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        doc_total
            .resolved_evaluation_state(&eval_id(1), &limits)
            .unwrap()
            .records()
            .clone(),
        after_per_side,
    );
    assert_eq!(
        doc_per_side.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::PerSide)
    );
}

#[test]
fn ignores_preexisting_parallel_planes_and_later_changed_state() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);

    let mut before = Topology::default();
    add_box_caps_to_topology(
        &mut before,
        1,
        Some("UnrelatedPreExisting"),
        None,
        origin,
        n,
        &[(1, -10.0), (2, 10.0), (3, -5.0), (4, 5.0)],
    );

    let mut after = before.clone();
    add_box_caps_to_topology(
        &mut after,
        2,
        Some("Extruded"),
        None,
        origin,
        n,
        &[(10, -5.0), (11, 5.0)],
    );

    let mut later = before.clone();
    add_box_caps_to_topology(
        &mut later,
        2,
        Some("ExtrudedLater"),
        None,
        origin,
        n,
        &[(20, -10.0), (21, 10.0)],
    );

    let later_feat = symmetric_extrude_feature(
        3,
        Some("LaterPressPull"),
        1,
        20.0,
        Some(SymmetricMeasure::Total),
        None,
        Boolean::NewBody,
    );
    let doc = build_doc(
        vec![
            symmetric_extrude_feature(2, Some("Target"), 1, 10.0, None, None, Boolean::NewBody),
            later_feat,
        ],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![
            eval_snapshot(1, Position::Start(container_id(1)), before),
            eval_snapshot(2, Position::After(Member::Feature(feature(2))), after),
            eval_snapshot(3, Position::After(Member::Feature(feature(3))), later),
        ],
        vec![Member::Feature(feature(2)), Member::Feature(feature(3))],
    );
    assert_eq!(
        doc.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::Total)
    );
}

#[test]
fn rejects_missing_duplicate_and_stale_evaluations() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let before = Topology::default();
    let mut after = Topology::default();
    add_box_caps_to_topology(
        &mut after,
        2,
        None,
        None,
        origin,
        n,
        &[(10, -5.0), (11, 5.0)],
    );

    let missing_input = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![eval_snapshot(
            2,
            Position::After(Member::Feature(feature(2))),
            after.clone(),
        )],
        vec![Member::Feature(feature(2))],
    );
    assert_eq!(
        missing_input.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );

    let missing_after = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![eval_snapshot(
            1,
            Position::Start(container_id(1)),
            before.clone(),
        )],
        vec![Member::Feature(feature(2))],
    );
    assert_eq!(
        missing_after.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );

    let dup_after = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![
            eval_snapshot(1, Position::Start(container_id(1)), before.clone()),
            eval_snapshot(
                2,
                Position::After(Member::Feature(feature(2))),
                after.clone(),
            ),
            eval_snapshot(
                3,
                Position::After(Member::Feature(feature(2))),
                after.clone(),
            ),
        ],
        vec![Member::Feature(feature(2))],
    );
    assert_eq!(
        dup_after.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );

    let dup_before = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![
            eval_snapshot(1, Position::Start(container_id(1)), before.clone()),
            eval_snapshot(4, Position::Start(container_id(1)), before.clone()),
            eval_snapshot(
                2,
                Position::After(Member::Feature(feature(2))),
                after.clone(),
            ),
        ],
        vec![Member::Feature(feature(2))],
    );
    assert_eq!(
        dup_before.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );

    let mut stale_eval = eval_snapshot(2, Position::After(Member::Feature(feature(2))), after);
    stale_eval.status = EvaluationStatus::Stale;
    let stale_doc = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![
            eval_snapshot(1, Position::Start(container_id(1)), before),
            stale_eval,
        ],
        vec![Member::Feature(feature(2))],
    );
    assert_eq!(
        stale_doc.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );
}

#[test]
fn resolves_translated_body_with_transformed_surfaces_and_offset_origin() {
    let limits = DecodeLimits::desktop();
    let n = unit(1.0, 1.0, 1.0);
    let sketch_origin = Point3::new(10.0, 20.0, 30.0);
    let offset = 3.0;
    let vn: Vector3 = n.into();
    let shift = Point3::new(50.0, -10.0, 5.0);
    let body_tx = Transform::affine([
        [1.0, 0.0, 0.0, shift.x],
        [0.0, 1.0, 0.0, shift.y],
        [0.0, 0.0, 1.0, shift.z],
    ])
    .unwrap();
    let world_shifted_origin = Point3::new(
        sketch_origin.x + vn.x * offset,
        sketch_origin.y + vn.y * offset,
        sketch_origin.z + vn.z * offset,
    );
    let local_cap_center = Point3::new(
        world_shifted_origin.x - shift.x,
        world_shifted_origin.y - shift.y,
        world_shifted_origin.z - shift.z,
    );

    let mut after = Topology::default();
    add_box_caps_to_topology(
        &mut after,
        2,
        Some("TranslatedBody"),
        Some(body_tx),
        local_cap_center,
        n,
        &[(10, -5.0), (11, 5.0)],
    );

    let doc = span_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            Some(ExtrudeOrigin::Offset(Dimension::Literal(
                Length::new(offset).unwrap(),
            ))),
            Boolean::NewBody,
        )],
        sketch_origin,
        n,
        Topology::default(),
        after,
    );
    assert_eq!(
        doc.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::Total)
    );
}

#[test]
fn rejects_off_center_caps_and_conflicting_evidence() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);

    let mut off_center = Topology::default();
    add_box_caps_to_topology(
        &mut off_center,
        2,
        None,
        None,
        origin,
        n,
        &[(10, -4.0), (11, 6.0)],
    );
    let doc_off = span_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        Topology::default(),
        off_center,
    );
    assert_eq!(
        doc_off.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );

    let mut extra_cap = Topology::default();
    add_box_caps_to_topology(
        &mut extra_cap,
        2,
        None,
        None,
        origin,
        n,
        &[(10, -5.0), (11, 5.0), (12, 7.0)],
    );
    let doc_extra = span_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        Topology::default(),
        extra_cap,
    );
    assert_eq!(
        doc_extra.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );

    let mut conflict = Topology::default();
    add_box_caps_to_topology(
        &mut conflict,
        2,
        None,
        None,
        origin,
        n,
        &[(10, -5.0), (11, 5.0), (12, -10.0), (13, 10.0)],
    );
    let doc_conflict = span_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::Apply {
                op: BooleanOp::Join,
                targets: None,
            },
        )],
        origin,
        n,
        Topology::default(),
        conflict,
    );
    assert_eq!(
        doc_conflict.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        None
    );
}

#[test]
fn a_join_that_renames_a_face_on_a_cap_plane_still_measures_the_total_span() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut before = Topology::default();
    add_box_caps_to_topology(&mut before, 1, None, None, origin, n, &[(10, -5.0)]);
    let mut after = Topology::default();
    add_box_caps_to_topology(
        &mut after,
        1,
        None,
        None,
        origin,
        n,
        &[(11, -5.0), (12, 5.0)],
    );
    let doc = span_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::Apply {
                op: BooleanOp::Join,
                targets: None,
            },
        )],
        origin,
        n,
        before,
        after,
    );
    assert_eq!(
        doc.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::Total)
    );
}

#[test]
fn explicit_measures_survive_unchanged_and_renaming_preserves_result() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);

    let mut caps_per_side = Topology::default();
    add_box_caps_to_topology(
        &mut caps_per_side,
        2,
        Some("BodyAlpha"),
        None,
        origin,
        n,
        &[(10, -10.0), (11, 10.0)],
    );
    let doc_explicit = span_doc(
        vec![
            symmetric_extrude_feature(
                2,
                Some("ExplicitTotal"),
                1,
                10.0,
                Some(SymmetricMeasure::Total),
                None,
                Boolean::NewBody,
            ),
            symmetric_extrude_feature(
                3,
                Some("ExplicitPerSideNoEvals"),
                1,
                10.0,
                Some(SymmetricMeasure::PerSide),
                None,
                Boolean::NewBody,
            ),
        ],
        origin,
        n,
        Topology::default(),
        caps_per_side.clone(),
    );
    assert_eq!(
        doc_explicit.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::Total)
    );
    assert_eq!(
        doc_explicit.resolve_symmetric_extrude_measure(&feature(3), None, &limits),
        Some(SymmetricMeasure::PerSide)
    );

    let mut named_after = Topology::default();
    add_box_caps_to_topology(
        &mut named_after,
        2,
        Some("TotalSpanWidget"),
        None,
        origin,
        n,
        &[(10, -10.0), (11, 10.0)],
    );
    let doc_a = span_doc(
        vec![symmetric_extrude_feature(
            2,
            Some("TotalExtrudeFeatureName"),
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        Topology::default(),
        named_after.clone(),
    );
    let mut renamed_after = named_after;
    for body in &mut renamed_after.bodies {
        body.name = Some("PerSideSpanGadget".to_owned());
    }
    let doc_b = span_doc(
        vec![symmetric_extrude_feature(
            2,
            Some("RenamedHalfDistance"),
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        Topology::default(),
        renamed_after,
    );
    assert_eq!(
        doc_a.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::PerSide)
    );
    assert_eq!(
        doc_a.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        doc_b.resolve_symmetric_extrude_measure(&feature(2), None, &limits)
    );
}

#[test]
fn batch_resolve_matches_single_feature_across_branches_ambiguity_and_tight_budgets() {
    use crate::design::evaluation::CurrentState;
    use crate::design::ids::ConfigurationId;
    use crate::design::refs::RecordRef;
    use crate::queries::symmetric::SymmetricStartPolicy;

    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let cfg_alt = ConfigurationId::mint("test:edit:configuration#2").unwrap();

    let mut f3 =
        symmetric_extrude_feature(3, Some("Suppressed"), 1, 10.0, None, None, Boolean::NewBody);
    f3.suppressed = Some(Dimension::Literal(true));

    let mut f6_dup_a = eval_snapshot(
        60,
        Position::After(Member::Feature(feature(6))),
        Topology::default(),
    );
    f6_dup_a.content.as_mut().unwrap().base = StateBase::Evaluation(eval_id(5));
    let mut f6_dup_b = eval_snapshot(
        61,
        Position::After(Member::Feature(feature(6))),
        Topology::default(),
    );
    f6_dup_b.content.as_mut().unwrap().base = StateBase::Evaluation(eval_id(5));

    let mut start_topo = Topology::default();
    add_box_caps_to_topology(
        &mut start_topo,
        1,
        Some("Base"),
        None,
        origin,
        n,
        &[(1, 5.0)],
    );

    let mut e1_delta = Topology::default();
    add_box_caps_to_topology(
        &mut e1_delta,
        2,
        Some("Ext2"),
        None,
        origin,
        n,
        &[(20, -5.0), (21, 5.0)],
    );
    let mut e2_delta = Topology::default();
    add_box_caps_to_topology(
        &mut e2_delta,
        4,
        Some("Ext4"),
        None,
        origin,
        n,
        &[(40, -6.0), (41, 6.0), (42, 5.0)],
    );
    let mut e3_delta = Topology::default();
    add_box_caps_to_topology(
        &mut e3_delta,
        5,
        Some("Ext5"),
        None,
        origin,
        n,
        &[(50, -4.0), (51, 4.0), (52, 99.0)],
    );
    let mut e7_delta = Topology::default();
    add_box_caps_to_topology(
        &mut e7_delta,
        7,
        Some("Ext7"),
        None,
        origin,
        n,
        &[(70, -7.0), (71, 7.0)],
    );

    let mut alt_after = Topology::default();
    add_box_caps_to_topology(
        &mut alt_after,
        8,
        Some("AltExt8"),
        None,
        origin,
        n,
        &[(80, -4.0), (81, 4.0)],
    );

    let chain_eval =
        |eid: u32, base: StateBase, pos: Position, topo: Topology, cfg: Option<ConfigurationId>| {
            Evaluation {
                configuration: cfg,
                content: Some(StateContent {
                    base,
                    delta: StateDelta {
                        records: topo,
                        removed: Vec::new(),
                        ..StateDelta::default()
                    },
                }),
                ..Evaluation::new(
                    eval_id(eid),
                    definition(),
                    Evaluated::State(pos),
                    EvaluationStatus::Current,
                )
            }
        };

    let mut e2_removal = StateDelta {
        records: e2_delta,
        removed: vec![RecordRef::Face(face_id(21))],
        ..StateDelta::default()
    };
    e2_removal.records.faces.push(Face::new(
        face_id(21),
        shell_id(2),
        surface_id(21),
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    ));

    let def_alt: ProductDefinitionId = id("product-definition", 2);
    let cid_alt = container_id(2);
    let mut alt_start = chain_eval(
        80,
        StateBase::Empty,
        Position::Start(cid_alt.clone()),
        Topology::default(),
        Some(cfg_alt.clone()),
    );
    alt_start.scope = def_alt.clone();
    let mut alt_after_eval = chain_eval(
        81,
        StateBase::Evaluation(eval_id(80)),
        Position::After(Member::Feature(feature(8))),
        alt_after,
        Some(cfg_alt.clone()),
    );
    alt_after_eval.scope = def_alt.clone();

    let evaluations = vec![
        chain_eval(
            2,
            StateBase::Current(Position::Start(container_id(1))),
            Position::After(Member::Feature(feature(2))),
            e1_delta,
            None,
        ),
        Evaluation {
            content: Some(StateContent {
                base: StateBase::Evaluation(eval_id(2)),
                delta: e2_removal,
            }),
            ..Evaluation::new(
                eval_id(4),
                definition(),
                Evaluated::State(Position::After(Member::Feature(feature(4)))),
                EvaluationStatus::Current,
            )
        },
        chain_eval(
            5,
            StateBase::Evaluation(eval_id(4)),
            Position::After(Member::Feature(feature(5))),
            e3_delta,
            None,
        ),
        chain_eval(
            7,
            StateBase::Evaluation(eval_id(5)),
            Position::After(Member::Feature(feature(7))),
            e7_delta,
            None,
        ),
        f6_dup_a,
        f6_dup_b,
        alt_start,
        alt_after_eval,
    ];

    let mut doc = build_doc(
        vec![
            symmetric_extrude_feature(2, None, 1, 10.0, None, None, Boolean::NewBody),
            f3,
            symmetric_extrude_feature(
                4,
                None,
                1,
                6.0,
                None,
                None,
                Boolean::Apply {
                    op: BooleanOp::Join,
                    targets: None,
                },
            ),
            symmetric_extrude_feature(
                5,
                None,
                1,
                8.0,
                None,
                None,
                Boolean::Apply {
                    op: BooleanOp::Join,
                    targets: None,
                },
            ),
            symmetric_extrude_feature(7, None, 1, 14.0, None, None, Boolean::NewBody),
            symmetric_extrude_feature(6, None, 1, 10.0, None, None, Boolean::NewBody),
            symmetric_extrude_feature(8, None, 1, 8.0, None, None, Boolean::NewBody),
        ],
        vec![placed_sketch(1, feature(2), origin, n)],
        evaluations,
        vec![
            Member::Feature(feature(2)),
            Member::Feature(feature(3)),
            Member::Feature(feature(4)),
            Member::Feature(feature(5)),
            Member::Feature(feature(7)),
            Member::Feature(feature(6)),
        ],
    );
    doc.design
        .configurations
        .push(crate::design::configuration::DesignConfiguration::new(
            cfg_alt.clone(),
            def_alt.clone(),
            crate::design::configuration::Overrides::default(),
        ));
    doc.design.scopes.push(DesignScope {
        definition: def_alt,
        roots: vec![cid_alt.clone()],
        active_configuration: Some(cfg_alt.clone()),
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    doc.design.containers.push(Container::Ordered {
        id: cid_alt,
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(feature(8))],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    doc.geometry = start_topo;
    doc.design.scopes[0].current.push(CurrentState {
        bodies: vec![body_id(1)],
        ..CurrentState::new(Position::Start(container_id(1)), EvaluationStatus::Current)
    });

    let requests = [
        (&feature(2), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(3), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(4), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(5), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(6), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(7), None, SymmetricStartPolicy::RequireStoredState),
        (
            &feature(8),
            Some(&cfg_alt),
            SymmetricStartPolicy::RequireStoredState,
        ),
        (
            &feature(8),
            Some(&cfg_alt),
            SymmetricStartPolicy::VerifiedEmptyStart,
        ),
    ];

    let desktop = DecodeLimits::desktop();
    let batch_desktop = doc.resolve_symmetric_extrude_measures_with_policy(&requests, &desktop);
    let single_desktop: Vec<_> = requests
        .iter()
        .map(|&(fid, cfg, policy)| {
            doc.resolve_symmetric_extrude_measure_with_policy(fid, cfg, &desktop, policy)
        })
        .collect();
    assert_eq!(batch_desktop, single_desktop);
    assert_eq!(
        batch_desktop,
        vec![
            Some(SymmetricMeasure::Total),
            None,
            Some(SymmetricMeasure::PerSide),
            None,
            None,
            Some(SymmetricMeasure::Total),
            Some(SymmetricMeasure::Total),
            Some(SymmetricMeasure::Total),
        ]
    );

    let mut tight = DecodeLimits::desktop();
    tight.max_state_chain_depth = 3;
    let batch_tight = doc.resolve_symmetric_extrude_measures_with_policy(&requests, &tight);
    let single_tight: Vec<_> = requests
        .iter()
        .map(|&(fid, cfg, policy)| {
            doc.resolve_symmetric_extrude_measure_with_policy(fid, cfg, &tight, policy)
        })
        .collect();
    assert_eq!(batch_tight, single_tight);
    assert_eq!(batch_tight[5], None);
    assert_eq!(batch_tight[2], Some(SymmetricMeasure::PerSide));
}

#[test]
fn batch_resolve_matches_single_feature_on_backward_chains() {
    use crate::design::evaluation::CurrentState;
    use crate::design::refs::RecordRef;
    use crate::queries::symmetric::SymmetricStartPolicy;

    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);

    let mut f3 =
        symmetric_extrude_feature(3, Some("Suppressed"), 1, 10.0, None, None, Boolean::NewBody);
    f3.suppressed = Some(Dimension::Literal(true));

    let mut topo_2 = Topology::default();
    add_box_caps_to_topology(
        &mut topo_2,
        2,
        Some("Ext2"),
        None,
        origin,
        n,
        &[(20, -5.0), (21, 5.0)],
    );
    let mut topo_4 = topo_2.clone();
    add_box_caps_to_topology(
        &mut topo_4,
        4,
        Some("Ext4"),
        None,
        origin,
        n,
        &[(40, -6.0), (41, 6.0), (42, 5.0)],
    );
    let mut topo_5 = topo_4.clone();
    add_box_caps_to_topology(
        &mut topo_5,
        5,
        Some("Ext5"),
        None,
        origin,
        n,
        &[(50, -4.0), (51, 4.0), (52, 99.0)],
    );
    let topo_60 = topo_5.clone();
    let mut current_topo = topo_5.clone();
    add_box_caps_to_topology(
        &mut current_topo,
        6,
        Some("Ext6"),
        None,
        origin,
        n,
        &[(60, -7.0), (61, 7.0)],
    );

    let undo_4_to_2 = StateDelta {
        records: Topology::default(),
        removed: vec![
            RecordRef::Body(body_id(4)),
            RecordRef::Region(region_id(4)),
            RecordRef::Shell(shell_id(4)),
            RecordRef::Face(face_id(40)),
            RecordRef::Face(face_id(41)),
            RecordRef::Face(face_id(42)),
            RecordRef::Surface(surface_id(40)),
            RecordRef::Surface(surface_id(41)),
            RecordRef::Surface(surface_id(42)),
        ],
        ..StateDelta::default()
    };
    let undo_5_to_4 = StateDelta {
        records: Topology::default(),
        removed: vec![
            RecordRef::Body(body_id(5)),
            RecordRef::Region(region_id(5)),
            RecordRef::Shell(shell_id(5)),
            RecordRef::Face(face_id(50)),
            RecordRef::Face(face_id(51)),
            RecordRef::Face(face_id(52)),
            RecordRef::Surface(surface_id(50)),
            RecordRef::Surface(surface_id(51)),
            RecordRef::Surface(surface_id(52)),
        ],
        ..StateDelta::default()
    };
    let undo_current_to_5 = StateDelta {
        records: Topology::default(),
        removed: vec![
            RecordRef::Body(body_id(6)),
            RecordRef::Region(region_id(6)),
            RecordRef::Shell(shell_id(6)),
            RecordRef::Face(face_id(60)),
            RecordRef::Face(face_id(61)),
            RecordRef::Surface(surface_id(60)),
            RecordRef::Surface(surface_id(61)),
        ],
        ..StateDelta::default()
    };

    let eval_entry = |eid: u32, base: StateBase, pos: Position, delta: StateDelta| Evaluation {
        content: Some(StateContent { base, delta }),
        ..Evaluation::new(
            eval_id(eid),
            definition(),
            Evaluated::State(pos),
            EvaluationStatus::Current,
        )
    };

    let _ = (topo_60, topo_2, topo_4, topo_5);
    let evaluations = vec![
        eval_entry(
            60,
            StateBase::Current(Position::After(Member::Feature(feature(6)))),
            Position::Start(container_id(2)),
            undo_current_to_5,
        ),
        eval_entry(
            5,
            StateBase::Evaluation(eval_id(60)),
            Position::After(Member::Feature(feature(5))),
            StateDelta::default(),
        ),
        eval_entry(
            4,
            StateBase::Evaluation(eval_id(5)),
            Position::After(Member::Feature(feature(4))),
            undo_5_to_4,
        ),
        eval_entry(
            2,
            StateBase::Evaluation(eval_id(4)),
            Position::After(Member::Feature(feature(2))),
            undo_4_to_2,
        ),
        eval_entry(
            1,
            StateBase::Evaluation(eval_id(2)),
            Position::Start(container_id(1)),
            StateDelta {
                records: Topology::default(),
                removed: vec![
                    RecordRef::Body(body_id(2)),
                    RecordRef::Region(region_id(2)),
                    RecordRef::Shell(shell_id(2)),
                    RecordRef::Face(face_id(20)),
                    RecordRef::Face(face_id(21)),
                    RecordRef::Surface(surface_id(20)),
                    RecordRef::Surface(surface_id(21)),
                ],
                ..StateDelta::default()
            },
        ),
    ];

    let mut doc = build_doc(
        vec![
            symmetric_extrude_feature(2, None, 1, 10.0, None, None, Boolean::NewBody),
            f3,
            symmetric_extrude_feature(
                4,
                None,
                1,
                6.0,
                None,
                None,
                Boolean::Apply {
                    op: BooleanOp::Join,
                    targets: None,
                },
            ),
            symmetric_extrude_feature(
                5,
                None,
                1,
                8.0,
                None,
                None,
                Boolean::Apply {
                    op: BooleanOp::Join,
                    targets: None,
                },
            ),
            symmetric_extrude_feature(6, None, 1, 14.0, None, None, Boolean::NewBody),
        ],
        vec![placed_sketch(1, feature(2), origin, n)],
        evaluations,
        vec![
            Member::Feature(feature(2)),
            Member::Feature(feature(3)),
            Member::Feature(feature(4)),
            Member::Feature(feature(5)),
            Member::Feature(feature(6)),
        ],
    );
    doc.geometry = current_topo;
    doc.design.scopes[0].current.push(CurrentState {
        bodies: vec![body_id(2), body_id(4), body_id(5), body_id(6)],
        ..CurrentState::new(
            Position::After(Member::Feature(feature(6))),
            EvaluationStatus::Current,
        )
    });

    let requests = [
        (&feature(2), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(3), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(4), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(5), None, SymmetricStartPolicy::RequireStoredState),
        (&feature(6), None, SymmetricStartPolicy::RequireStoredState),
    ];

    let desktop = DecodeLimits::desktop();
    let batch = doc.resolve_symmetric_extrude_measures_with_policy(&requests, &desktop);
    let single: Vec<_> = requests
        .iter()
        .map(|&(fid, cfg, policy)| {
            doc.resolve_symmetric_extrude_measure_with_policy(fid, cfg, &desktop, policy)
        })
        .collect();
    assert_eq!(batch, single);
    assert_eq!(
        batch,
        vec![
            Some(SymmetricMeasure::Total),
            None,
            Some(SymmetricMeasure::PerSide),
            None,
            Some(SymmetricMeasure::Total),
        ]
    );

    let mut tight = DecodeLimits::desktop();
    tight.max_state_chain_depth = 4;
    let batch_tight = doc.resolve_symmetric_extrude_measures_with_policy(&requests, &tight);
    let single_tight: Vec<_> = requests
        .iter()
        .map(|&(fid, cfg, policy)| {
            doc.resolve_symmetric_extrude_measure_with_policy(fid, cfg, &tight, policy)
        })
        .collect();
    assert_eq!(batch_tight, single_tight);
    assert_eq!(batch_tight[0], None);
    assert_eq!(batch_tight[2], Some(SymmetricMeasure::PerSide));
    assert_eq!(batch_tight[4], Some(SymmetricMeasure::Total));
}

#[test]
fn stale_current_state_is_not_used_for_symmetric_measure() {
    use crate::design::evaluation::CurrentState;
    use crate::queries::symmetric::SymmetricStartPolicy;

    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut after_topo = Topology::default();
    add_box_caps_to_topology(
        &mut after_topo,
        2,
        Some("Ext2"),
        None,
        origin,
        n,
        &[(20, -5.0), (21, 5.0)],
    );
    let mut doc = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![Evaluation {
            content: Some(StateContent {
                base: StateBase::Current(Position::Start(container_id(1))),
                delta: StateDelta {
                    records: after_topo.clone(),
                    ..StateDelta::default()
                },
            }),
            ..Evaluation::new(
                eval_id(2),
                definition(),
                Evaluated::State(Position::After(Member::Feature(feature(2)))),
                EvaluationStatus::Current,
            )
        }],
        vec![Member::Feature(feature(2))],
    );
    doc.geometry = after_topo;
    doc.design.scopes[0].current.push(CurrentState {
        bodies: Vec::new(),
        ..CurrentState::new(Position::Start(container_id(1)), EvaluationStatus::Stale)
    });
    let desktop = DecodeLimits::desktop();
    assert_eq!(
        doc.resolve_symmetric_extrude_measure_with_policy(
            &feature(2),
            None,
            &desktop,
            SymmetricStartPolicy::RequireStoredState,
        ),
        None
    );

    doc.design.evaluations.clear();
    doc.design.scopes[0].current[0] = CurrentState {
        bodies: vec![body_id(2)],
        ..CurrentState::new(
            Position::After(Member::Feature(feature(2))),
            EvaluationStatus::Stale,
        )
    };
    assert_eq!(
        doc.resolve_symmetric_extrude_measure_with_policy(
            &feature(2),
            None,
            &desktop,
            SymmetricStartPolicy::VerifiedEmptyStart,
        ),
        None
    );
}

#[test]
fn eval_with_wrong_configuration_ancestor_is_not_used_for_symmetric_measure() {
    use crate::design::evaluation::CurrentState;
    use crate::queries::symmetric::SymmetricStartPolicy;

    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut after_topo = Topology::default();
    add_box_caps_to_topology(
        &mut after_topo,
        2,
        Some("Ext2"),
        None,
        origin,
        n,
        &[(20, -5.0), (21, 5.0)],
    );
    let wrong_cfg = crate::design::ids::ConfigurationId::mint("test:design:config#other").unwrap();
    let ancestor = Evaluation {
        configuration: Some(wrong_cfg),
        content: Some(StateContent {
            base: StateBase::Current(Position::Start(container_id(1))),
            delta: StateDelta::default(),
        }),
        ..Evaluation::new(
            eval_id(1),
            definition(),
            Evaluated::State(Position::Start(container_id(1))),
            EvaluationStatus::Current,
        )
    };
    let leaf = Evaluation {
        content: Some(StateContent {
            base: StateBase::Evaluation(eval_id(1)),
            delta: StateDelta {
                records: after_topo.clone(),
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            eval_id(2),
            definition(),
            Evaluated::State(Position::After(Member::Feature(feature(2)))),
            EvaluationStatus::Current,
        )
    };
    let mut doc = build_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        vec![placed_sketch(1, feature(2), origin, n)],
        vec![ancestor, leaf],
        vec![Member::Feature(feature(2))],
    );
    doc.geometry = after_topo;
    doc.design.scopes[0].current.push(CurrentState {
        bodies: Vec::new(),
        ..CurrentState::new(Position::Start(container_id(1)), EvaluationStatus::Current)
    });
    let desktop = DecodeLimits::desktop();
    assert_eq!(
        doc.resolve_symmetric_extrude_measure_with_policy(
            &feature(2),
            None,
            &desktop,
            SymmetricStartPolicy::RequireStoredState,
        ),
        None
    );
}

#[test]
fn a_kept_face_under_a_new_id_is_no_new_cap() {
    let limits = DecodeLimits::desktop();
    let n = unit(0.0, 0.0, 1.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut before = Topology::default();
    add_box_caps_to_topology(&mut before, 1, None, None, origin, n, &[(1, 25.0)]);
    let mut after = Topology::default();
    add_box_caps_to_topology(&mut after, 1, None, None, origin, n, &[(100, 25.0)]);
    add_box_caps_to_topology(
        &mut after,
        2,
        None,
        None,
        origin,
        n,
        &[(10, -5.0), (11, 5.0)],
    );
    let doc = span_doc(
        vec![symmetric_extrude_feature(
            2,
            None,
            1,
            10.0,
            None,
            None,
            Boolean::NewBody,
        )],
        origin,
        n,
        before,
        after,
    );
    assert_eq!(
        doc.resolve_symmetric_extrude_measure(&feature(2), None, &limits),
        Some(SymmetricMeasure::Total)
    );
}
