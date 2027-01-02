// SPDX-License-Identifier: Apache-2.0
//! The sketch-driven `Revolve` a design writes in place of its Base Feature
//! (f3d.md §3.1, "Records of a sketch-driven Revolve"), decoded back and read
//! from the archive's Design segment.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::codec::write::MissingStateForm;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{DefiningRole, PlanarCurve};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, LoopNesting, SolidOutput};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner, ParameterValue};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{ConeSurface, SphereSurface, TorusSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector3};
use cadmpeg_ir::topology::BodyKind;

use cadmpeg_test_support::design;

use crate::loss::F3dLossCode;

use super::super::item::{Decision, Item};
use super::super::parameters::OwnedParameter;
use super::super::{plan, Fallback};
use super::roster::segment;
use super::sketch::{
    entity_id, feature, feature_id, frame, picked, point2, principal, sketch_id, unread, Source,
};
use super::{
    loss, neutral, number, parameter, parameter_id, reference, root, write, write_bytes,
    write_bytes_as,
};

mod body;

use body::{faces_only, revolved, revolved_about};

const TOLERANCE: f64 = 1e-9;
const EVALUATION_MISSING: &str = "export/evaluation.missing";
const INNER: f64 = 2.0;
const OUTER: f64 = 4.0;
const HEIGHT: f64 = 6.0;
const TAIL: usize = 287;

fn tube() -> Vec<(f64, f64)> {
    vec![(INNER, 0.0), (OUTER, 0.0), (OUTER, HEIGHT), (INNER, HEIGHT)]
}

fn cylinder() -> Vec<(f64, f64)> {
    vec![(0.0, 0.0), (OUTER, 0.0), (OUTER, HEIGHT), (0.0, HEIGHT)]
}

#[derive(Clone, Copy)]
enum Plane {
    Xz,
    Xy,
}

impl Plane {
    fn sketch(self) -> Source {
        let (entity, v) = match self {
            Self::Xz => (PrincipalEntity::XzPlane, [0.0, 0.0, -1.0]),
            Self::Xy => (PrincipalEntity::XyPlane, [0.0, 1.0, 0.0]),
        };
        Source::new(
            "profile",
            picked(principal(entity)),
            frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], v),
        )
    }

    fn at(self, r: f64, z: f64) -> FinitePoint2 {
        match self {
            Self::Xz => point2(r, -z),
            Self::Xy => point2(r, z),
        }
    }
}

fn profile(corners: &[(f64, f64)], centreline: Option<f64>) -> Source {
    profile_on(Plane::Xz, corners, centreline)
}

fn profile_on(plane: Plane, corners: &[(f64, f64)], centreline: Option<f64>) -> Source {
    let mut sketch = plane.sketch();
    let count = corners.len();
    for (index, (r, z)) in corners.iter().enumerate() {
        let before = (index + count - 1) % count;
        let start_of = format!("l{index}");
        let end_of = format!("l{before}");
        sketch.entity(
            &format!("p{index}"),
            PlanarCurve::Point(plane.at(*r, *z)),
            &[
                (start_of.as_str(), DefiningRole::Start),
                (end_of.as_str(), DefiningRole::End),
            ],
        );
    }
    for (index, (r, z)) in corners.iter().enumerate() {
        let (rn, zn) = corners[(index + 1) % count];
        sketch.entity(
            &format!("l{index}"),
            PlanarCurve::Line {
                start: plane.at(*r, *z),
                end: plane.at(rn, zn),
            },
            &[],
        );
    }
    if let Some(r) = centreline {
        sketch.entity(
            "axis",
            PlanarCurve::Line {
                start: plane.at(r, -1.0),
                end: plane.at(r, HEIGHT + 1.0),
            },
            &[],
        );
        sketch.construction("axis");
    }
    sketch
}

fn z_axis() -> AxisValue {
    AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite"),
        direction: UnitVector3::Z_AXIS,
    }
}

fn axis(line: &str) -> Construction<cadmpeg_ir::design::construction::kinds::Axis> {
    Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(design::picked(
                PickTarget::SketchEntity(entity_id("profile", line)),
            ))),
            ..ConstructionInput::new()
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(z_axis()),
        resolved_in: std::collections::BTreeMap::new(),
    }
}

fn turn(angle: f64) -> Span<Angle> {
    Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(
            Angle::new(angle).expect("finite angle"),
        ))),
    }
}

fn revolve(axis: Option<Construction<cadmpeg_ir::design::construction::kinds::Axis>>) -> Revolve {
    Revolve {
        axis,
        span: Some(turn(TAU)),
        ..Revolve::new(
            design::picked(PickTarget::Sketch(super::sketch::sketch_id("profile"))),
            SolidOutput {
                body: Some(BodyForm::Solid),
                boolean: Some(Boolean::NewBody),
                ..SolidOutput::new()
            },
        )
    }
}

fn design(mut ir: CadIr, profile: Source, revolve: Revolve) -> CadIr {
    let sketch = profile.add_to(&mut ir);
    ir.design.features.push(feature(
        "revolve",
        FeatureOperation::Revolve(Box::new(revolve)),
    ));
    let revolve = feature_id("revolve");
    let timeline = ContainerId::mint("test:design:container#timeline").expect("identity grammar");
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: timeline.clone(),
        kind: OrderedKind::Timeline,
        members: vec![Member::Feature(sketch), Member::Feature(revolve.clone())],
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
    let body = ir.geometry.bodies[0].id.clone();
    ir.design.scopes.push(DesignScope {
        definition: root(),
        roots: vec![timeline],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: vec![CurrentState {
            bodies: vec![body],
            ..CurrentState::new(
                Position::After(Member::Feature(revolve)),
                EvaluationStatus::Current,
            )
        }],
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    ir
}

fn tube_design() -> CadIr {
    design(
        revolved(&tube()),
        profile(&tube(), Some(0.0)),
        revolve(Some(axis("axis"))),
    )
}

fn decided(ir: &CadIr) -> Result<usize, String> {
    let design = plan(
        ir,
        MissingStateForm::GeometryTrue,
        &cadmpeg_core::decode::ResourceLimits::default(),
        &Fallback::default(),
    )
    .expect("a plan")
    .expect("a design scope");
    match design.item {
        Decision::Items(items) => match items.as_slice() {
            [Item::Revolve(plan)] => {
                Ok(plan.result.as_ref().map_or(0, |result| result.sides.len()))
            }
            other => Err(format!("{other:?}")),
        },
        Decision::BaseFeature { reason, .. } => Err(reason),
        Decision::None => Err("no item".to_owned()),
    }
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

fn f64_at(bytes: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

fn reference_at(bytes: &[u8], at: usize) -> u64 {
    assert_eq!(bytes[at], 1, "a marked reference at {at}");
    u64_at(bytes, at + 1)
}

fn decoded_revolve(decoded: &CadIr) -> &Revolve {
    decoded
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Revolve(revolve) => Some(revolve.as_ref()),
            _ => None,
        })
        .expect("a decoded Revolve")
}

#[test]
fn a_rectangle_beside_a_centreline_is_a_revolve_of_four_sides() {
    assert_eq!(decided(&tube_design()), Ok(4));
    let (report, decoded, bytes) = write_bytes(&tube_design());
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(!missing.contains("feature#revolve"), "{missing}");
    let revolve = decoded_revolve(&decoded);
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
    let Some(Span::Between { start, end }) = &revolve.span else {
        panic!("one-sided span: {:?}", revolve.span)
    };
    assert!(matches!(**start, Limit::AtOrigin));
    let Limit::Amount(Dimension::Parameter(parameter)) = &**end else {
        panic!("angle: {end:?}")
    };
    let parameter = decoded
        .design
        .parameters
        .iter()
        .find(|row| &row.id == parameter)
        .expect("angle parameter");
    assert!(
        matches!(&parameter.value, Some(ParameterValue::Number(angle)) if (angle.get() - TAU).abs() <= TOLERANCE)
    );
    let axis = revolve.axis.as_ref().expect("axis");
    assert!(!axis.inputs.is_empty(), "{axis:?}");
    let direction = Vector3::from(axis.resolved.as_ref().expect("resolved axis").direction);
    assert!((direction.z.abs() - 1.0).abs() <= TOLERANCE, "{axis:?}");

    let design = segment(&bytes, "FusionDesignSegmentType1");
    let [(scope, version)] = design.records_of("E3849A15-2FC6-42A0-AF3A-2F1D7273B406")[..] else {
        panic!("one Revolve scope");
    };
    assert_eq!(version, 2);
    let frame = design.record(scope);
    let tracked = design.record(reference_at(frame, TAIL + 19));
    assert_eq!(u32_at(tracked, 21), 5, "four side entries and the body");
    let keys = (0..5)
        .map(|entry| u64_at(tracked, 25 + 19 * entry + 11))
        .collect::<Vec<_>>();
    assert_eq!(keys, [3, 4, 5, 6, 7]);
}

#[test]
fn a_profile_line_on_the_axis_takes_no_side_entry() {
    let ir = design(
        revolved(&cylinder()),
        profile(&cylinder(), None),
        revolve(Some(axis("l3"))),
    );
    assert_eq!(decided(&ir), Ok(3));
    let (_, decoded, bytes) = write_bytes(&ir);
    decoded_revolve(&decoded);
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let [(scope, _)] = design.records_of("E3849A15-2FC6-42A0-AF3A-2F1D7273B406")[..] else {
        panic!("one Revolve scope");
    };
    let tracked = design.record(reference_at(design.record(scope), TAIL + 19));
    assert_eq!(u32_at(tracked, 21), 4, "three side entries and the body");
}

#[test]
fn a_full_turn_in_the_negative_sense_is_the_same_full_turn() {
    let mut operation = revolve(Some(axis("axis")));
    operation.span = Some(turn(-TAU));
    let ir = design(revolved(&tube()), profile(&tube(), Some(0.0)), operation);
    assert_eq!(decided(&ir), Ok(4));
}

#[test]
fn an_arc_about_the_axis_sweeps_a_sphere_and_one_off_it_a_torus() {
    let mut half = Source::new(
        "profile",
        picked(principal(PrincipalEntity::XzPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
    );
    half.entity(
        "arc",
        PlanarCurve::Arc {
            center: point2(0.0, 0.0),
            radius: cadmpeg_ir::scalar::PositiveLength::new(3.0).expect("radius"),
            start: Angle::new(-TAU / 4.0).expect("angle"),
            end: Angle::new(TAU / 4.0).expect("angle"),
        },
        &[],
    )
    .entity(
        "line",
        PlanarCurve::Line {
            start: point2(0.0, 3.0),
            end: point2(0.0, -3.0),
        },
        &[],
    );
    let sphere = SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
        )
        .expect("sphere"),
    );
    let ir = design(faces_only(vec![sphere]), half, revolve(Some(axis("line"))));
    assert_eq!(decided(&ir), Ok(1));

    let mut ring = Source::new(
        "profile",
        picked(principal(PrincipalEntity::XzPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
    );
    ring.entity(
        "circle",
        PlanarCurve::Circle {
            center: point2(3.0, 0.0),
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
        },
        &[],
    )
    .entity(
        "axis",
        PlanarCurve::Line {
            start: point2(0.0, 2.0),
            end: point2(0.0, -2.0),
        },
        &[],
    )
    .construction("axis");
    let torus = SolvedSurfaceGeometry::Torus(
        TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            3.0,
            1.0,
        )
        .expect("torus"),
    );
    let ir = design(faces_only(vec![torus]), ring, revolve(Some(axis("axis"))));
    assert_eq!(decided(&ir), Ok(1));
}

#[test]
fn each_line_of_a_double_cone_finds_its_own_cone() {
    let corners = [(0.0, -3.0), (3.0, 0.0), (0.0, 3.0)];
    let cone = |half_angle: f64| {
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                3.0,
                1.0,
                half_angle,
            )
            .expect("cone"),
        )
    };
    let ir = design(
        faces_only(vec![cone(TAU / 8.0), cone(-TAU / 8.0)]),
        profile(&corners, None),
        revolve(Some(axis("l2"))),
    );
    assert_eq!(decided(&ir), Ok(2));
}

#[test]
fn each_row_outside_the_slice_names_its_reason() {
    let with = |change: fn(&mut Revolve)| {
        let mut operation = revolve(Some(axis("axis")));
        change(&mut operation);
        decided(&design(
            revolved(&tube()),
            profile(&tube(), Some(0.0)),
            operation,
        ))
    };
    let reason = |text: &str| Err(text.to_owned());
    assert_eq!(
        with(|revolve| revolve.span = Some(turn(TAU / 2.0))),
        reason("its extent is not one-sided full turn")
    );
    assert_eq!(
        with(|revolve| revolve.span = None),
        reason("its extent is not one-sided full turn")
    );
    assert_eq!(
        with(|revolve| revolve.axis = None),
        reason("its axis is not established")
    );
    assert_eq!(
        with(|revolve| revolve.loops = Some(LoopNesting::Independent)),
        reason("the profile's loop nesting is not established as alternating")
    );
    assert_eq!(
        with(|revolve| {
            if let Some(axis) = &mut revolve.axis {
                axis.inputs[0] = ConstructionInput {
                    reference: Some(InputReference::Picks(Selection::new(
                        Anchor::Input,
                        Picks::Unread,
                    ))),
                    ..ConstructionInput::new()
                };
                axis.resolved = None;
            }
        }),
        reason("its axis input is not read")
    );
    assert_eq!(
        with(|revolve| {
            if let Some(axis) = &mut revolve.axis {
                axis.inputs.push(axis.inputs[0].clone());
                axis.resolved = None;
            }
        }),
        reason("its axis has more than one input")
    );
    assert_eq!(
        with(|revolve| {
            revolve.output.boolean = Some(Boolean::Apply {
                op: BooleanOp::Cut,
                targets: Some(cadmpeg_ir::design::options::Targets::All),
            });
        }),
        reason("it does not make one new solid")
    );
    assert_eq!(
        with(|revolve| {
            if let Some(axis) = &mut revolve.axis {
                axis.resolved = Some(AxisValue {
                    origin: FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite"),
                    direction: UnitVector3::Z_AXIS,
                });
            }
        }),
        reason("its axis value does not lie on its picked line")
    );
    let mut crossing = revolve(Some(axis("axis")));
    if let Some(axis) = &mut crossing.axis {
        axis.resolved = None;
    }
    assert_eq!(
        decided(&design(
            revolved(&tube()),
            profile(&tube(), Some(f64::midpoint(INNER, OUTER))),
            crossing
        )),
        reason("its profile crosses its axis")
    );
    assert_eq!(
        decided(&design(
            revolved(&cylinder()),
            profile(&tube(), Some(0.0)),
            revolve(Some(axis("axis")))
        )),
        reason("its faces do not match its profile")
    );
}

#[test]
fn revolve_accepts_negative_full_turn_angle_parameter() {
    let ir = bound_to(vec![turn_parameter(-360.0)]);
    let angle = planned_angle(&ir).expect("-360 deg full-turn parameter must be accepted");
    assert_eq!(angle.name, "Turn");
}

fn turn_parameter(degrees: f64) -> DesignParameter {
    let value = number(degrees.abs(), Some(UnitSymbol::Deg));
    let node = if degrees < 0.0 {
        cadmpeg_ir::design::expr::Node::Unary {
            op: cadmpeg_ir::design::expr::UnaryOp::Negate,
            operand: Box::new(value),
        }
    } else {
        value
    };
    let mut turn = parameter("turn", "Turn", neutral(node), Some(degrees.to_radians()));
    turn.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    turn
}

fn bound_to(parameters: Vec<DesignParameter>) -> CadIr {
    let mut operation = revolve(Some(axis("axis")));
    operation.span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Parameter(parameter_id("turn")))),
    });
    let mut ir = design(revolved(&tube()), profile(&tube(), Some(0.0)), operation);
    ir.design.parameters.extend(parameters);
    ir
}

fn planned_angle(ir: &CadIr) -> Result<OwnedParameter, String> {
    let design = plan(
        ir,
        MissingStateForm::GeometryTrue,
        &cadmpeg_core::decode::ResourceLimits::default(),
        &Fallback::default(),
    )
    .expect("a plan")
    .expect("a design scope");
    match design.item {
        Decision::Items(items) => match items.as_slice() {
            [Item::Revolve(plan)] => Ok(plan.angle.clone()),
            other => Err(format!("{other:?}")),
        },
        Decision::BaseFeature { reason, .. } => Err(reason),
        Decision::None => Err("no item".to_owned()),
    }
}

fn decoded_parameter<'a>(
    decoded: &'a CadIr,
    name: &str,
) -> (&'a DesignParameter, &'a cadmpeg_ir::design::ids::FeatureId) {
    let revolve = decoded
        .design
        .features
        .iter()
        .find(|feature| matches!(feature.definition.operation, FeatureOperation::Revolve(_)))
        .expect("a decoded Revolve");
    let parameter = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|value| value.as_str() == name)
        })
        .unwrap_or_else(|| panic!("a decoded parameter {name}"));
    (parameter, &revolve.id)
}

#[test]
fn an_angle_bound_to_a_full_turn_parameter_is_owned_by_the_revolve() {
    let ir = bound_to(vec![turn_parameter(360.0)]);
    let angle = planned_angle(&ir).expect("a Revolve");
    assert_eq!(
        (angle.name.as_str(), angle.unit, angle.names_parameter),
        ("Turn", UnitSymbol::Deg, false)
    );
    assert!((angle.value - TAU).abs() <= TOLERANCE, "{angle:?}");
    let (report, decoded) = write(&ir);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(!missing.contains("feature#revolve"), "{missing}");
    let (turn, revolve) = decoded_parameter(&decoded, "Turn");
    assert_eq!(
        turn.owner,
        Some(ParameterOwner::Feature(revolve.clone())),
        "{turn:#?}"
    );
    let Some(ParameterValue::Number(value)) = &turn.value else {
        panic!("Turn is an angle: {turn:#?}");
    };
    assert!((value.get() - TAU).abs() <= TOLERANCE, "{turn:#?}");
}

#[test]
fn an_angle_bound_to_a_parameter_another_names_is_named_by_its_own_parameter() {
    let mut again = parameter("again", "Again", neutral(reference("turn")), Some(TAU));
    again.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    let ir = bound_to(vec![turn_parameter(360.0), again]);
    let angle = planned_angle(&ir).expect("a Revolve");
    assert_eq!(angle.expression, "Turn", "{angle:?}");
    assert!(angle.names_parameter, "{angle:?}");
    assert_ne!(angle.name, "Turn", "{angle:?}");
    assert!((angle.value - TAU).abs() <= TOLERANCE, "{angle:?}");
    let (report, decoded) = write(&ir);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(!missing.contains("feature#revolve"), "{missing}");
    let (turn, _) = decoded_parameter(&decoded, "Turn");
    assert_eq!(turn.owner, None, "{turn:#?}");
    let (owned, revolve) = decoded_parameter(&decoded, &angle.name);
    assert_eq!(
        owned.owner,
        Some(ParameterOwner::Feature(revolve.clone())),
        "{owned:#?}"
    );
}

#[test]
fn a_revolve_refused_after_its_angle_row_leaves_the_parameter_a_user_parameter() {
    let mut ir = bound_to(vec![turn_parameter(360.0)]);
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    let design = plan(
        &ir,
        MissingStateForm::GeometryTrue,
        &cadmpeg_core::decode::ResourceLimits::default(),
        &Fallback::default(),
    )
    .expect("a plan")
    .expect("a design scope");
    let Decision::BaseFeature { reason, .. } = &design.item else {
        panic!("the Base Feature holds the revolve: {:?}", design.item);
    };
    assert_eq!(reason, "its body is not a solid");
    let turn = parameter_id("turn");
    assert!(
        design.parameters.written().any(|written| *written == turn),
        "Turn stays a user parameter"
    );
}

#[test]
fn a_sketch_on_xy_stores_the_axis_carrier_without_a_matrix() {
    let mut construction = axis("axis");
    construction.resolved = Some(AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite"),
        direction: UnitVector3::Y_AXIS,
    });
    let ir = design(
        revolved_about(
            &tube(),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        ),
        profile_on(Plane::Xy, &tube(), Some(0.0)),
        revolve(Some(construction)),
    );
    assert_eq!(decided(&ir), Ok(4));
    let (_, decoded, bytes) = write_bytes(&ir);
    let axis = decoded_revolve(&decoded).axis.as_ref().expect("axis");
    let direction = Vector3::from(axis.resolved.as_ref().expect("resolved axis").direction);
    assert!((direction.y.abs() - 1.0).abs() <= TOLERANCE, "{axis:?}");

    let design = segment(&bytes, "FusionDesignSegmentType1");
    let [(scope, _)] = design.records_of("E3849A15-2FC6-42A0-AF3A-2F1D7273B406")[..] else {
        panic!("one Revolve scope");
    };
    let axis_group = design.record(reference_at(design.record(scope), 50));
    let selection = reference_at(axis_group, 25);
    let carrier = reference_at(design.record(selection), 200);
    let record = design.record(carrier);
    assert_eq!(record.len(), 104);
    assert_eq!(record[92], 1, "the XY frame stores no matrix");
    assert_eq!(reference_at(record, 93), carrier + 1);
    let at = |offset: usize| [0, 1, 2].map(|axis| f64_at(record, offset + 8 * axis));
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-12);
    assert!(near(at(21), [0.0, -0.1, 0.0]), "{:?}", at(21));
    assert!(near(at(45), [0.0, 0.8, 0.0]), "{:?}", at(45));
}

#[test]
fn a_rolled_back_revolve_follows_the_marker_with_its_definition() {
    let mut ir = tube_design();
    let second = feature(
        "second",
        FeatureOperation::Revolve(Box::new(revolve(Some(axis("axis"))))),
    );
    let second_id = second.id.clone();
    ir.design.features.push(second);
    let Some(Container::Ordered {
        members, rollback, ..
    }) = ir.design.containers.last_mut()
    else {
        panic!("the tube's timeline");
    };
    members.push(Member::Feature(second_id.clone()));
    *rollback = Some(Rollback::Before(Member::Feature(second_id.clone())));

    let (report, decoded, _) = write_bytes_as(&ir, MissingStateForm::HistoryTrue);
    let Container::Ordered { members, .. } = &decoded.design.containers[0] else {
        panic!("timeline")
    };
    let revolves = members
        .iter()
        .filter_map(|member| {
            let Member::Feature(id) = member else {
                return None;
            };
            let feature = decoded
                .design
                .features
                .iter()
                .find(|feature| &feature.id == id)?;
            matches!(feature.definition.operation, FeatureOperation::Revolve(_))
                .then_some(feature.name.as_deref())
                .flatten()
        })
        .collect::<Vec<_>>();
    assert_eq!(revolves, ["Revolve1", "Revolve2"], "{:#?}", report.losses);
    let [Container::Ordered {
        members, rollback, ..
    }] = decoded.design.containers.as_slice()
    else {
        panic!("one decoded timeline: {:#?}", decoded.design.containers);
    };
    assert_eq!(members.len(), 3);
    assert_eq!(rollback, &Some(Rollback::Before(members[2].clone())));
    assert_eq!(decoded.geometry.bodies.len(), 1);
    let missing = loss(&report, EVALUATION_MISSING).join("\n");
    assert!(
        missing.contains(&format!(
            "rolled back with their definitions and without their states (1): {second_id}"
        )),
        "{missing}"
    );
}

#[test]
fn one_region_of_two_is_turned_as_that_region() {
    let with = |targets: Vec<PickTarget>| {
        let mut sketch = profile(&tube(), Some(0.0));
        sketch.entity(
            "apart",
            PlanarCurve::Circle {
                center: Plane::Xz.at(3.0 * OUTER, 0.0),
                radius: PositiveLength::new(OUTER / 2.0).expect("a radius"),
            },
            &[],
        );
        let mut operation = revolve(Some(axis("axis")));
        let Picks::Named(members) = &operation.profile.picks else {
            panic!("a named profile");
        };
        let pick = members.as_slice()[0].clone();
        operation.profile.picks = Picks::Named(
            Members::new(
                targets
                    .into_iter()
                    .map(|target| Picked {
                        target,
                        ..pick.clone()
                    })
                    .collect(),
            )
            .expect("distinct picks"),
        );
        decided(&design(revolved(&tube()), sketch, operation))
    };
    let lines = (0..4)
        .map(|line| PickTarget::SketchEntity(entity_id("profile", &format!("l{line}"))))
        .collect();
    assert_eq!(with(lines), Ok(4));
    assert_eq!(
        with(vec![PickTarget::Sketch(sketch_id("profile"))]),
        Err("its profile has several regions".to_owned())
    );
}

#[test]
fn a_grooved_shaft_is_written_as_a_revolve() {
    let groove = vec![
        (2.0, 0.0),
        (4.0, 0.0),
        (4.0, 2.0),
        (3.0, 2.0),
        (3.0, 4.0),
        (4.0, 4.0),
        (4.0, 6.0),
        (2.0, 6.0),
    ];
    let ir = design(
        revolved(&groove),
        profile(&groove, Some(0.0)),
        revolve(Some(axis("axis"))),
    );
    let (report, decoded) = write(&ir);
    let kinds = decoded
        .design
        .features
        .iter()
        .map(|f| match f.definition.operation {
            FeatureOperation::Sketch(_) => "sketch",
            FeatureOperation::Revolve(_) => "revolve",
            _ => "other",
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds, ["sketch", "revolve"], "{:#?}", report.losses);
}

#[test]
fn a_revolve_about_an_axis_without_a_sketch_line_is_written_as_a_revolve() {
    let value_axis = Construction::new(Vec::new(), Some(z_axis()));
    let ir = design(
        revolved(&tube()),
        profile(&tube(), None),
        revolve(Some(value_axis)),
    );
    let (report, decoded) = write(&ir);
    let kinds = decoded
        .design
        .features
        .iter()
        .map(|f| match f.definition.operation {
            FeatureOperation::Sketch(_) => "sketch",
            FeatureOperation::Revolve(_) => "revolve",
            _ => "other",
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds, ["sketch", "revolve"], "{:#?}", report.losses);
}

/// A tube timeline whose second revolve the rollback bar stands before,
/// written after `edit` changed the scope's roots.
fn written_rollback_with(edit: impl FnOnce(&mut Vec<cadmpeg_ir::design::ids::ContainerId>)) {
    let mut ir = tube_design();
    let second = feature(
        "second",
        FeatureOperation::Revolve(Box::new(revolve(Some(axis("axis"))))),
    );
    let second_id = second.id.clone();
    ir.design.features.push(second);
    let Some(Container::Ordered {
        members, rollback, ..
    }) = ir.design.containers.last_mut()
    else {
        panic!("the tube's timeline");
    };
    members.push(Member::Feature(second_id.clone()));
    *rollback = Some(Rollback::Before(Member::Feature(second_id)));
    edit(&mut ir.design.scopes[0].roots);

    let (_, decoded, _) = write_bytes_as(&ir, MissingStateForm::HistoryTrue);
    let [Container::Ordered {
        members, rollback, ..
    }] = decoded.design.containers.as_slice()
    else {
        panic!("one decoded timeline: {:#?}", decoded.design.containers);
    };
    assert_eq!(members.len(), 3);
    assert_eq!(rollback, &Some(Rollback::Before(members[2].clone())));
}

#[test]
fn a_missing_root_of_a_scope_keeps_the_rollback() {
    written_rollback_with(|roots| {
        roots.push(
            cadmpeg_ir::design::ids::ContainerId::mint("synthetic:test:container#missing")
                .expect("container id"),
        );
    });
}

#[test]
fn a_timeline_listed_twice_keeps_the_rollback() {
    written_rollback_with(|roots| roots.push(roots[0].clone()));
}

#[test]
fn an_axis_input_that_is_no_profile_line_takes_a_line_on_its_value() {
    let edge = || {
        picked(PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Edge,
            feature: feature_id("profile"),
            role: None,
            generator: None,
            index: None,
        }))
    };
    let planes = || {
        [PrincipalEntity::XzPlane, PrincipalEntity::YzPlane]
            .map(|plane| picked(principal(plane)))
            .to_vec()
    };
    let about = |inputs: Vec<ConstructionInput>, centreline: Option<f64>| {
        design(
            revolved(&tube()),
            profile(&tube(), centreline),
            revolve(Some(Construction::new(inputs, Some(z_axis())))),
        )
    };
    let substituted = F3dLossCode::WriterRevolveAxisSubstituted.kind().to_string();
    for (inputs, centreline) in [
        (vec![edge()], Some(0.0)),
        (planes(), Some(0.0)),
        (vec![edge()], None),
        (planes(), None),
    ] {
        let (report, decoded) = write(&about(inputs, centreline));
        let notes = loss(&report, &substituted);
        assert_eq!(notes.len(), 1, "{:#?}", report.losses);
        assert!(notes[0].contains(feature_id("revolve").as_str()));
        let axis = decoded_revolve(&decoded).axis.as_ref().expect("an axis");
        let [ConstructionInput {
            reference: Some(InputReference::Picks(selection)),
            ..
        }] = axis.inputs.as_slice()
        else {
            panic!("one picked axis: {axis:?}");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("a named pick: {selection:?}");
        };
        assert!(matches!(
            picks.as_slice(),
            [Picked {
                target: PickTarget::SketchEntity(_),
                ..
            }]
        ));
    }
    let (report, _) = write(&tube_design());
    assert!(loss(&report, &substituted).is_empty());

    let off_plane = |inputs| {
        let value = AxisValue {
            origin: FinitePoint3::new(Point3::new(0.0, 1.0, 0.0)).expect("finite"),
            direction: UnitVector3::Z_AXIS,
        };
        decided(&design(
            revolved(&tube()),
            profile(&tube(), None),
            revolve(Some(Construction::new(inputs, Some(value)))),
        ))
    };
    assert_eq!(
        off_plane(vec![edge()]),
        Err(
            "its axis input is not a coincident pick of one whole line of its profile sketch"
                .to_owned()
        )
    );
    assert_eq!(
        off_plane(planes()),
        Err("its axis has more than one input".to_owned())
    );
}

#[test]
fn an_axis_input_of_an_unread_role_reports_a_link_that_is_not_written() {
    let substituted = F3dLossCode::WriterRevolveAxisSubstituted.kind().to_string();
    let profile_line = picked(PickTarget::SketchEntity(entity_id("profile", "axis")));
    let of_unread_role = ConstructionInput {
        role: None,
        ..profile_line
    };
    for (input, centreline, reports) in [
        (unread(), Some(0.0), 1),
        (unread(), None, 1),
        (of_unread_role, Some(0.0), 0),
    ] {
        let axis = Construction::new(vec![input], Some(z_axis()));
        let (report, decoded) = write(&design(
            revolved(&tube()),
            profile(&tube(), centreline),
            revolve(Some(axis)),
        ));
        decoded_revolve(&decoded);
        assert_eq!(
            loss(&report, &substituted).len(),
            reports,
            "{:#?}",
            report.losses
        );
    }
}
