// SPDX-License-Identifier: Apache-2.0
//! The `Sketch` items a Base Feature design writes before its `Base Feature`
//! (f3d.md §3.1, "Records of a Sketch item"), decoded back and read from the
//! archive's Design segment.

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, InputRole, Relation,
    Subject,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::sketch::{
    Contact, DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, Sketch,
    SketchConstraint, SketchEntity, SketchPlane, SketchRelation, SketchSolve,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FinitePoint2, UnitVector3};
use cadmpeg_test_support::design::bare_feature;

use super::roster::segment;
use super::{loss, residual_note, scoped_cube, write, write_bytes, EXTRUDE};
use crate::loss::F3dLossCode;

const TOLERANCE: f64 = 1e-9;

pub(super) fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(format!("test:design:feature#{name}")).expect("identity grammar")
}

pub(super) fn sketch_id(name: &str) -> SketchId {
    SketchId::mint(format!("test:design:sketch#{name}")).expect("identity grammar")
}

pub(super) fn entity_id(sketch: &str, name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("test:design:entity#{sketch}-{name}")).expect("identity grammar")
}

pub(super) fn constraint_id(sketch: &str, name: &str) -> SketchConstraintId {
    SketchConstraintId::mint(format!("test:design:constraint#{sketch}-{name}"))
        .expect("identity grammar")
}

pub(super) fn feature(name: &str, operation: FeatureOperation) -> Feature {
    bare_feature(feature_id(name), operation)
}

fn unit(x: f64, y: f64, z: f64) -> UnitVector3 {
    UnitVector3::new(Vector3::new(x, y, z)).expect("a unit vector")
}

pub(super) fn point2(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2 { u, v }).expect("a finite point")
}

/// A frame from its origin and its x and y axes.
pub(super) fn frame(origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> FrameValue {
    let z = Vector3::from(x).cross(Vector3::from(y));
    FrameValue {
        origin: FinitePoint3::new(Point3 {
            x: origin[0],
            y: origin[1],
            z: origin[2],
        })
        .expect("a finite point"),
        x_axis: unit(x[0], x[1], x[2]),
        y_axis: unit(y[0], y[1], y[2]),
        z_axis: unit(z.x, z.y, z.z),
    }
}

pub(super) fn picked(target: PickTarget) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Named(
                Members::new(vec![Picked {
                    target,
                    context: None,
                    native: None,
                    domain: None,
                    witness: None,
                    resolved: None,
                    resolution: None,
                }])
                .expect("one pick"),
            ),
            native: None,
        })),
        value: None,
        reversed: None,
    }
}

pub(super) fn unread() -> ConstructionInput {
    ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        })),
        value: None,
        reversed: None,
    }
}

pub(super) fn principal(entity: PrincipalEntity) -> PickTarget {
    PickTarget::Principal {
        entity,
        container: None,
    }
}

pub(super) fn datum(name: &str, plane: PrincipalEntity) -> Feature {
    feature(
        name,
        FeatureOperation::Datum(Box::new(Datum {
            element: DatumElement::Plane(Construction::<kinds::Plane> {
                inputs: vec![picked(principal(plane))],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: std::collections::BTreeMap::new(),
            }),
            link: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
    )
}

/// One source sketch: its feature, record, entities and constraints.
pub(super) struct Source {
    name: &'static str,
    input: ConstructionInput,
    frame: FrameValue,
    entities: Vec<SketchEntity<Planar>>,
    constraints: Vec<SketchConstraint<Planar>>,
}

impl Source {
    pub(super) fn new(name: &'static str, input: ConstructionInput, frame: FrameValue) -> Self {
        Self {
            name,
            input,
            frame,
            entities: Vec::new(),
            constraints: Vec::new(),
        }
    }

    pub(super) fn entity(
        &mut self,
        name: &str,
        curve: PlanarCurve,
        roles: &[(&str, DefiningRole)],
    ) -> &mut Self {
        self.entities.push(SketchEntity {
            id: entity_id(self.name, name),
            sketch: sketch_id(self.name),
            definition: EntityDefinition::Free(curve),
            roles: roles
                .iter()
                .map(|(of, role)| EntityRole {
                    of: entity_id(self.name, of),
                    role: role.clone(),
                })
                .collect(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
        self
    }

    /// Mark the entity `name` a construction entity.
    pub(super) fn construction(&mut self, name: &str) -> &mut Self {
        let id = entity_id(self.name, name);
        for entity in self.entities.iter_mut().filter(|entity| entity.id == id) {
            entity.construction = Some(true);
        }
        self
    }

    pub(super) fn constraint(&mut self, name: &str, relation: SketchRelation<Planar>) -> &mut Self {
        self.constraints.push(SketchConstraint {
            id: constraint_id(self.name, name),
            sketch: sketch_id(self.name),
            relation,
            name: None,
            active: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
        self
    }

    pub(super) fn operand(&self, name: &str) -> Operand<Planar> {
        Operand::Entity(entity_id(self.name, name))
    }

    pub(super) fn add_to(self, ir: &mut CadIr) -> FeatureId {
        let id = feature_id(self.name);
        ir.design.features.push(feature(
            self.name,
            FeatureOperation::Sketch(sketch_id(self.name)),
        ));
        ir.design.sketches.push(Sketch {
            loops: Vec::new(),
            id: sketch_id(self.name),
            owner: id.clone(),
            name: None,
            plane: SketchPlane::Placed(Box::new(Construction {
                inputs: vec![self.input],
                resolved: Some(self.frame),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: std::collections::BTreeMap::new(),
            })),
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
        ir.design.sketch_entities.extend(self.entities);
        ir.design.sketch_constraints.extend(self.constraints);
        id
    }
}

/// The world position of the source sketch point `(u, v)`.
pub(super) fn world(frame: &FrameValue, u: f64, v: f64) -> [f64; 3] {
    let origin = frame.origin.get();
    let (x_axis, y_axis) = (frame.x_axis.as_raw(), frame.y_axis.as_raw());
    [
        origin.x + u * x_axis.x + v * y_axis.x,
        origin.y + u * x_axis.y + v * y_axis.y,
        origin.z + u * x_axis.z + v * y_axis.z,
    ]
}

/// A rectangle of four lines whose corners are four points with two roles
/// each, on Top (`XZ`) with its x axis along +Z; a circle on Front (`XY`);
/// an arc and a chord on Right (`YZ`); a sketch on a plane tilted 30° about
/// X; and a line on `XZ` whose normal is −Y.
fn scoped_sketches() -> (CadIr, Vec<(&'static str, FrameValue)>) {
    let mut ir = scoped_cube();
    let mut members = vec![
        datum("front", PrincipalEntity::XyPlane),
        datum("top", PrincipalEntity::XzPlane),
        datum("right", PrincipalEntity::YzPlane),
    ];
    let datums = members
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    ir.design.features.append(&mut members);
    let mut timeline = datums
        .iter()
        .cloned()
        .map(Member::Feature)
        .collect::<Vec<_>>();
    let mut frames = Vec::new();

    let top = frame([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let mut sketch1 = Source::new(
        "sketch1",
        picked(PickTarget::Datum {
            feature: datums[1].clone(),
            part: None,
        }),
        top.clone(),
    );
    let corners = [(0.0, 0.0), (13.0, 0.0), (13.0, 95.0), (0.0, 95.0)];
    for (index, (u, v)) in corners.iter().enumerate() {
        let start_of = format!("l{}", index + 1);
        let end_of = format!("l{}", (index + 3) % 4 + 1);
        sketch1.entity(
            &format!("p{}", index + 1),
            PlanarCurve::Point(point2(*u, *v)),
            &[
                (start_of.as_str(), DefiningRole::Start),
                (end_of.as_str(), DefiningRole::End),
            ],
        );
    }
    for (index, start) in corners.iter().enumerate() {
        let end = corners[(index + 1) % 4];
        sketch1.entity(
            &format!("l{}", index + 1),
            PlanarCurve::Line {
                start: point2(start.0, start.1),
                end: point2(end.0, end.1),
            },
            &[],
        );
    }
    let (w2, w4) = (sketch1.operand("l2"), sketch1.operand("l4"));
    let (l1, l2, l3, l4, p1) = (
        sketch1.operand("l1"),
        sketch1.operand("l2"),
        sketch1.operand("l3"),
        sketch1.operand("l4"),
        sketch1.operand("p1"),
    );
    sketch1
        .constraint(
            "h1",
            SketchRelation::Horizontal {
                a: l1.clone(),
                b: None,
            },
        )
        .constraint("h3", SketchRelation::Horizontal { a: l3, b: None })
        .constraint(
            "v2",
            SketchRelation::Vertical {
                a: l2.clone(),
                b: None,
            },
        )
        .constraint("v4", SketchRelation::Vertical { a: l4, b: None })
        .constraint(
            "perpendicular",
            SketchRelation::Perpendicular { a: l1, b: l2 },
        )
        .constraint("fixed", SketchRelation::Fixed { of: p1 })
        .constraint(
            "width",
            SketchRelation::Distance {
                a: w2,
                b: w4,
                along: None,
                doubled: None,
                value: Dimension::Literal(Length::new(13.0).expect("a length")),
            },
        );
    frames.push(("sketch1", top));
    timeline.push(Member::Feature(sketch1.add_to(&mut ir)));

    let front = frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut sketch2 = Source::new(
        "sketch2",
        picked(principal(PrincipalEntity::XyPlane)),
        front.clone(),
    );
    sketch2.entity(
        "c",
        PlanarCurve::Circle {
            center: point2(5.0, 5.0),
            radius: PositiveLength::new(20.0).expect("a radius"),
        },
        &[],
    );
    frames.push(("sketch2", front));
    timeline.push(Member::Feature(sketch2.add_to(&mut ir)));

    let right = frame([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let mut sketch3 = Source::new(
        "sketch3",
        picked(PickTarget::Datum {
            feature: datums[2].clone(),
            part: None,
        }),
        right.clone(),
    );
    sketch3
        .entity(
            "a",
            PlanarCurve::Arc {
                center: point2(0.0, 0.0),
                radius: PositiveLength::new(10.0).expect("a radius"),
                start: Angle::ZERO,
                end: Angle::QUARTER_TURN,
            },
            &[],
        )
        .entity(
            "q1",
            PlanarCurve::Point(point2(10.0, 0.0)),
            &[("chord", DefiningRole::Start)],
        )
        .entity(
            "q2",
            PlanarCurve::Point(point2(0.0, 10.0)),
            &[("chord", DefiningRole::End)],
        )
        .entity(
            "chord",
            PlanarCurve::Line {
                start: point2(10.0, 0.0),
                end: point2(0.0, 10.0),
            },
            &[],
        );
    let (q1, chord) = (sketch3.operand("q1"), sketch3.operand("chord"));
    let arc = sketch3.operand("a");
    sketch3.constraint("on-arc", SketchRelation::Coincident { a: q1, b: arc });
    let arc_again = sketch3.operand("a");
    sketch3.constraint(
        "tangent",
        SketchRelation::Tangent {
            a: chord,
            b: arc_again,
            contact: None,
        },
    );
    frames.push(("sketch3", right));
    timeline.push(Member::Feature(sketch3.add_to(&mut ir)));

    let (sin, cos) = std::f64::consts::FRAC_PI_6.sin_cos();
    let tilted = frame([0.0, 0.0, 5.0], [1.0, 0.0, 0.0], [0.0, cos, sin]);
    let mut sketch4 = Source::new("sketch4", unread(), tilted);
    sketch4.entity("p", PlanarCurve::Point(point2(1.0, 1.0)), &[]);
    timeline.push(Member::Feature(sketch4.add_to(&mut ir)));

    let flipped = frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let mut sketch5 = Source::new("sketch5", unread(), flipped.clone());
    sketch5.entity(
        "line",
        PlanarCurve::Line {
            start: point2(1.0, 2.0),
            end: point2(4.0, 6.0),
        },
        &[],
    );
    frames.push(("sketch5", flipped));
    timeline.push(Member::Feature(sketch5.add_to(&mut ir)));

    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    timeline.append(members);
    *members = timeline;
    (ir, frames)
}

/// The model-space position of every decoded sketch point and line end.
pub(super) fn decoded_points(decoded: &CadIr) -> Vec<[f64; 3]> {
    let mut points = Vec::new();
    for sketch in &decoded.design.sketches {
        let SketchPlane::Placed(frame) = &sketch.plane else {
            continue;
        };
        let frame = frame.resolved.as_ref().expect("a decoded frame");
        let (origin, u, v) = (
            frame.origin.get(),
            Vector3::from(frame.x_axis),
            Vector3::from(frame.y_axis),
        );
        for entity in decoded
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
        {
            let at = |p: &FinitePoint2| {
                let p = p.get();
                [
                    origin.x + p.u * u.x + p.v * v.x,
                    origin.y + p.u * u.y + p.v * v.y,
                    origin.z + p.u * u.z + p.v * v.z,
                ]
            };
            let (EntityDefinition::Free(curve)
            | EntityDefinition::Defined {
                solved: Some(curve),
                ..
            }) = &entity.definition
            else {
                continue;
            };
            match curve {
                PlanarCurve::Point(position) => points.push(at(position)),
                PlanarCurve::Line { start, end } => {
                    points.push(at(start));
                    points.push(at(end));
                }
                _ => {}
            }
        }
    }
    points
}

pub(super) fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|axis| (a[axis] - b[axis]).abs() <= TOLERANCE)
}

fn make_unordered(ir: &mut CadIr) {
    for container in &mut ir.design.containers {
        if let Container::Ordered { id, members, .. } = container {
            *container = Container::Unordered {
                name: None,
                id: id.clone(),
                kind: UnorderedKind::Group,
                members: members.iter().cloned().collect(),
            };
        }
    }
    for scope in &mut ir.design.scopes {
        scope.current.clear();
    }
}

fn timeline_less_sketches() -> CadIr {
    let (source, _) = scoped_sketches();
    let (_, mut ir) = write(&source);
    make_unordered(&mut ir);
    let wire = serde_json::to_vec(&ir).expect("CADIR serializes");
    cadmpeg_core::serde_erase::json::from_slice(&wire).expect("CADIR deserializes")
}

/// The record count of the `arena.omitted` loss of `report` that charges
/// design arena `label`, which omits the whole arena; `None` when no loss
/// charges it.
fn omitted_arena(report: &cadmpeg_ir::report::export::ExportReport, label: &str) -> Option<u64> {
    let arena = format!("arena `{label}`");
    report
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "arena.omitted" && loss.message.contains(&arena))
        .map(|loss| loss.count.expect("an omitted arena states its count"))
}

#[test]
fn sketches_are_written_beside_an_empty_native_namespace() {
    let (mut ir, _) = scoped_sketches();
    make_unordered(&mut ir);
    crate::test_support::native_fixture::add_empty_f3d_native(&mut ir);
    let (report, decoded) = write(&ir);
    assert_eq!(omitted_arena(&report, "design.sketches"), None);
    assert!(decoded.design.sketch_entities.iter().any(|entity| matches!(
        &entity.definition,
        EntityDefinition::Free(PlanarCurve::Circle { radius, .. })
            if (radius.get() - 20.0).abs() < TOLERANCE
    )));
}

#[test]
fn sketches_without_a_body_are_reported_when_unwritten() {
    let (mut ir, _) = scoped_sketches();
    make_unordered(&mut ir);
    ir.geometry = CadIr::empty().geometry;
    crate::test_support::native_fixture::add_empty_f3d_native(&mut ir);
    let sketches = u64::try_from(ir.design.sketches.len()).unwrap();
    let (report, _) = write(&ir);
    assert_eq!(
        omitted_arena(&report, "design.sketches"),
        Some(sketches),
        "{:#?}",
        report.losses
    );
}

#[test]
fn unwritten_timeline_less_sketches_are_reported() {
    let ir = timeline_less_sketches();
    assert!(!ir.design.sketches.is_empty());
    let (report, decoded) = write(&ir);
    let charged = |label: &str, count: usize, written: usize| {
        let charged = omitted_arena(&report, label);
        if written == 0 {
            assert_eq!(
                charged,
                Some(u64::try_from(count).unwrap()),
                "{label}: {:#?}",
                report.losses
            );
        } else {
            assert_eq!(written, count, "{label}");
            assert_eq!(charged, None, "{label}: {:#?}", report.losses);
        }
    };
    let written = |ids: &mut dyn Iterator<Item = bool>| ids.filter(|written| *written).count();
    charged(
        "design.sketches",
        ir.design.sketches.len(),
        written(&mut ir.design.sketches.iter().map(|sketch| {
            decoded
                .design
                .sketches
                .iter()
                .any(|item| item.id == sketch.id)
        })),
    );
    charged(
        "design.sketch_entities",
        ir.design.sketch_entities.len(),
        written(&mut ir.design.sketch_entities.iter().map(|entity| {
            decoded
                .design
                .sketch_entities
                .iter()
                .any(|item| item.id == entity.id)
        })),
    );
    charged(
        "design.sketch_constraints",
        ir.design.sketch_constraints.len(),
        written(&mut ir.design.sketch_constraints.iter().map(|constraint| {
            decoded
                .design
                .sketch_constraints
                .iter()
                .any(|item| item.id == constraint.id)
        })),
    );
}

#[test]
fn edited_timeline_less_sketch_is_reported_as_omitted() {
    let mut ir = timeline_less_sketches();
    let circle = ir.design.sketch_entities.iter_mut().find(|entity| {
        matches!(&entity.definition, EntityDefinition::Free(PlanarCurve::Circle { radius, .. }) if (radius.get() - 20.0).abs() < TOLERANCE)
    }).expect("decoded circle");
    if let EntityDefinition::Free(PlanarCurve::Circle { radius, .. }) = &mut circle.definition {
        *radius = PositiveLength::new(25.0).expect("a radius");
    }
    let sketch = circle.sketch.clone();
    let (report, decoded) = write(&ir);
    assert!(!decoded.design.sketches.iter().any(|item| item.id == sketch));
    for (label, count) in [
        ("design.sketches", ir.design.sketches.len()),
        ("design.sketch_entities", ir.design.sketch_entities.len()),
    ] {
        assert_eq!(
            omitted_arena(&report, label),
            Some(u64::try_from(count).unwrap()),
            "{label}: {:#?}",
            report.losses
        );
    }
}

#[test]
fn sketches_on_origin_planes_decode_back() {
    let (ir, frames) = scoped_sketches();
    let (_, decoded) = write(&ir);
    assert_eq!(
        decoded.design.sketches.len(),
        4,
        "{:#?}",
        decoded.design.sketches
    );
    let points = decoded_points(&decoded);
    for (name, frame) in &frames {
        for entity in ir
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch_id(name))
        {
            let expected = match &entity.definition {
                EntityDefinition::Free(PlanarCurve::Point(p)) => vec![p.get()],
                EntityDefinition::Free(PlanarCurve::Line { start, end }) => {
                    vec![start.get(), end.get()]
                }
                _ => Vec::new(),
            };
            for p in expected {
                let at = world(frame, p.u, p.v);
                assert!(
                    points.iter().any(|point| near(*point, at)),
                    "{name}: {at:?} among {points:?}"
                );
            }
        }
    }
    let curves = decoded
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(curve)
            | EntityDefinition::Defined {
                solved: Some(curve),
                ..
            } => Some(curve),
            EntityDefinition::Defined { .. } => None,
        })
        .collect::<Vec<_>>();
    assert!(curves.iter().any(|curve| matches!(curve, PlanarCurve::Circle { radius, .. } if (radius.get() - 20.0).abs() <= TOLERANCE)));
    assert!(curves.iter().any(|curve| matches!(curve, PlanarCurve::Arc { radius, .. } if (radius.get() - 10.0).abs() <= TOLERANCE)));
    let top = decoded
        .design
        .sketches
        .iter()
        .filter_map(|sketch| match &sketch.plane {
            SketchPlane::Placed(frame) => frame.resolved.as_ref(),
            SketchPlane::Block => None,
        })
        .filter(|frame| (Vector3::from(frame.z_axis).y - 1.0).abs() <= TOLERANCE)
        .count();
    assert_eq!(
        top, 2,
        "Sketch1 and Sketch5 lie on XZ with Fusion's normal +Y"
    );
}

#[test]
fn sketch_items_precede_the_base_feature() {
    let (ir, _) = scoped_sketches();
    let (_, decoded, bytes) = write_bytes(&ir);
    let kinds = super::extrude::kinds(&decoded);
    assert_eq!(kinds, ["sketch", "sketch", "sketch", "sketch", "base"]);
    let (_, _, cube) = write_bytes(&scoped_cube());
    let (written, roster) = (
        segment(&bytes, "FusionDesignSegmentType1"),
        segment(&cube, "FusionDesignSegmentType1"),
    );
    for (index, _) in roster.primary.iter().filter(|(index, _)| *index < 225) {
        if *index == 10 || *index == 198 || (199..=203).contains(index) || *index == 207 {
            continue;
        }
        assert_eq!(
            written.type_of(*index),
            roster.type_of(*index),
            "record {index}"
        );
        assert_eq!(
            written.record(*index).len(),
            roster.record(*index).len(),
            "record {index}"
        );
    }
}

#[test]
fn sketch_relations_decode_by_kind() {
    let (ir, _) = scoped_sketches();
    let (report, decoded) = write(&ir);
    let kinds = decoded
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| format!("{:?}", constraint.relation))
        .collect::<Vec<_>>();
    let count = |prefix: &str| kinds.iter().filter(|kind| kind.starts_with(prefix)).count();
    assert_eq!(count("Horizontal"), 2, "{kinds:?}");
    assert_eq!(count("Vertical"), 2, "{kinds:?}");
    assert_eq!(count("Perpendicular"), 1, "{kinds:?}");
    assert_eq!(count("Tangent"), 1, "{kinds:?}");
    assert!(count("Coincident") >= 1, "{kinds:?}");
    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    );
    let all = omitted.join("\n");
    assert!(
        all.contains(constraint_id("sketch1", "fixed").as_str()),
        "{all}"
    );
    assert!(
        all.contains(constraint_id("sketch1", "width").as_str()),
        "{all}"
    );
}

#[test]
fn written_sketches_leave_evaluation_missing() {
    let (ir, _) = scoped_sketches();
    let (report, _) = write(&ir);
    let missing = loss(&report, "export/evaluation.missing");
    assert_eq!(missing.len(), 1, "{:#?}", report.losses);
    let note = missing[0];
    assert!(
        note.contains(&format!(
            "{} (its sketch lies on a plane tilted from every origin plane)",
            feature_id("sketch4")
        )),
        "{note}"
    );
    assert!(note.contains(EXTRUDE), "{note}");
    for written in ["sketch1", "sketch2", "sketch3", "sketch5"] {
        assert!(!note.contains(feature_id(written).as_str()), "{note}");
    }
}

#[test]
fn the_sketch_note_names_the_point_and_curve_identities() {
    let (ir, _) = scoped_sketches();
    let (report, _) = write(&ir);
    let notes = loss(&report, "export/record.residual-unavailable");
    for named in [
        "point and curve identities (`pt_tag`, `crv_primary_id`): one sequence from 100",
        "record 10 (sketch collection: `crv_tag_id_idx`",
    ] {
        let holding = notes
            .iter()
            .filter(|message| message.contains(named))
            .collect::<Vec<_>>();
        let [note] = holding.as_slice() else {
            panic!("{named} in one note: {notes:#?}");
        };
        assert!(note.contains("DR-901 leaves their rule open"), "{note}");
        assert_eq!(note.matches(named).count(), 1, "{note}");
    }
}

/// The record-timestamp tables of the written Design segment `bytes`, each
/// of which the one fixed-clock note of `report` names.
pub(super) fn fixed_clock_tables(
    report: &cadmpeg_ir::report::export::ExportReport,
    bytes: &[u8],
) -> Vec<u64> {
    let design = segment(bytes, "FusionDesignSegmentType1");
    let tables = design
        .primary
        .iter()
        .map(|(index, _)| *index)
        .filter(|index| {
            design
                .type_of(*index)
                .0
                .eq_ignore_ascii_case(super::super::types::RECORD_TIMESTAMPS.guid)
        })
        .collect::<Vec<_>>();
    let note = residual_note(report, "fixed-clock", "one fixed-clock note");
    for table in &tables {
        assert!(
            note.contains(&format!("record {table} (")),
            "{table}: {note}"
        );
    }
    assert_eq!(
        note.matches("(record-timestamp table)").count(),
        tables.len(),
        "{note}"
    );
    tables
}

#[test]
fn the_fixed_clock_note_names_every_record_timestamp_table() {
    let (ir, _) = scoped_sketches();
    let (report, _, bytes) = write_bytes(&ir);
    // The component, Base Feature scope and result tables, and three for
    // each of the four sketches.
    assert_eq!(fixed_clock_tables(&report, &bytes).len(), 3 + 3 * 4);
}

#[test]
fn the_id_table_lists_sketches_then_the_base_feature() {
    let (ir, _) = scoped_sketches();
    let (_, decoded, bytes) = write_bytes(&ir);
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let timeline = design.record(207);
    let count = super::u32_at(timeline, 32);
    assert_eq!(count, 5);
    let scopes = (0..5)
        .map(|item| super::u64_at(timeline, 37 + 11 * item))
        .collect::<Vec<_>>();
    assert_eq!(scopes[4], 209);
    assert!(scopes[..4].iter().all(|scope| *scope > 224));
    let table = design.record(203);
    let forward = super::u32_at(table, 21);
    assert_eq!(forward, 5);
    let pairs_at = 25 + 20 * 5;
    assert_eq!(super::u32_at(table, pairs_at), 5);
    let pairs = (0..5)
        .map(|pair| {
            let at = pairs_at + 4 + 16 * pair;
            (super::u64_at(table, at), super::u64_at(table, at + 8))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        pairs,
        (300..305).zip(scopes.iter().copied()).collect::<Vec<_>>()
    );
    let native = crate::test_support::native_fixture::f3d_native(&decoded);
    assert!(!native.persistent_subentity_tags.is_empty());
    assert!(native
        .persistent_subentity_tags
        .iter()
        .all(|tag| tag.design_references == [-304]));
}

#[test]
fn a_sketch_of_lines_only_is_written_with_its_base_feature() {
    let mut ir = scoped_cube();
    let front = frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut sketch = Source::new(
        "lines",
        picked(principal(PrincipalEntity::XyPlane)),
        front.clone(),
    );
    sketch.entity(
        "line",
        PlanarCurve::Line {
            start: point2(0.0, 0.0),
            end: point2(3.0, 4.0),
        },
        &[],
    );
    let id = sketch.add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));
    let (report, decoded) = write(&ir);
    assert_eq!(decoded.design.sketches.len(), 1, "{:#?}", report.losses);
    let points = decoded_points(&decoded);
    for at in [world(&front, 0.0, 0.0), world(&front, 3.0, 4.0)] {
        assert!(
            points.iter().any(|point| near(*point, at)),
            "{at:?} among {points:?}"
        );
    }
    assert!(decoded.design.features.iter().any(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::Stored { .. }
    )));
}

/// A sketch on Front (`XY`) whose source origin lies at `origin`, with a
/// point at the source origin that a relation joins to the sketch origin.
fn origin_sketch(origin: [f64; 3]) -> (CadIr, SketchConstraintId) {
    let mut ir = scoped_cube();
    let mut sketch = Source::new(
        "origin",
        picked(principal(PrincipalEntity::XyPlane)),
        frame(origin, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    sketch.entity("p", PlanarCurve::Point(point2(0.0, 0.0)), &[]);
    let on_origin = Operand::Frame(PrincipalEntity::Origin);
    let relation = SketchRelation::Coincident {
        a: sketch.operand("p"),
        b: on_origin,
    };
    sketch.constraint("on-origin", relation);
    let id = sketch.add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));
    (ir, constraint_id("origin", "on-origin"))
}

#[test]
fn a_relation_on_the_sketch_origin_names_the_origin_point_and_decodes_back() {
    let (ir, constraint) = origin_sketch([0.0, 0.0, 0.0]);
    let (report, decoded) = write(&ir);
    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    );
    assert!(
        omitted
            .iter()
            .all(|message| !message.contains(constraint.as_str())),
        "{omitted:#?}"
    );
    let points = decoded
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Point(_))
            )
        })
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    let [point] = points.as_slice() else {
        panic!("one point entity: {points:#?}");
    };
    let origin = Operand::Frame(PrincipalEntity::Origin);
    let point = Operand::Entity(point.clone());
    assert!(
        decoded
            .design
            .sketch_constraints
            .iter()
            .any(|constraint| matches!(
                &constraint.relation,
                SketchRelation::Coincident { a, b }
                    if (*a == point && *b == origin) || (*a == origin && *b == point)
            )),
        "{:#?}",
        decoded.design.sketch_constraints
    );
}

#[test]
fn a_relation_on_a_sketch_origin_off_the_plane_origin_is_omitted_with_its_reason() {
    let (ir, constraint) = origin_sketch([5.0, 0.0, 0.0]);
    let (report, _) = write(&ir);
    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    );
    assert!(
        omitted
            .iter()
            .any(|message| message.contains(constraint.as_str())
                && message.contains("lies off the origin of Fusion's sketch plane")),
        "{omitted:#?}"
    );
}

/// A sketch on `plane` with source axes `x` and `y`: a line along each axis
/// and a point pair along each, with a horizontal and a vertical relation on
/// each line and pair.
fn oriented(
    name: &'static str,
    plane: PrincipalEntity,
    x_axis: [f64; 3],
    y_axis: [f64; 3],
) -> Source {
    let origin = [0.0, 0.0, 0.0];
    let mut sketch = Source::new(
        name,
        picked(principal(plane)),
        frame(origin, x_axis, y_axis),
    );
    sketch
        .entity(
            "h",
            PlanarCurve::Line {
                start: point2(1.0, 2.0),
                end: point2(11.0, 2.0),
            },
            &[],
        )
        .entity(
            "v",
            PlanarCurve::Line {
                start: point2(1.0, 2.0),
                end: point2(1.0, 9.0),
            },
            &[],
        )
        .entity("p", PlanarCurve::Point(point2(3.0, 5.0)), &[])
        .entity("q", PlanarCurve::Point(point2(8.0, 5.0)), &[])
        .entity("r", PlanarCurve::Point(point2(3.0, 12.0)), &[]);
    let (along_x, along_y) = (sketch.operand("h"), sketch.operand("v"));
    let (point, beside, above) = (
        sketch.operand("p"),
        sketch.operand("q"),
        sketch.operand("r"),
    );
    sketch
        .constraint(
            "h",
            SketchRelation::Horizontal {
                a: along_x,
                b: None,
            },
        )
        .constraint(
            "v",
            SketchRelation::Vertical {
                a: along_y,
                b: None,
            },
        )
        .constraint(
            "pq",
            SketchRelation::Horizontal {
                a: point.clone(),
                b: Some(beside),
            },
        )
        .constraint(
            "pr",
            SketchRelation::Vertical {
                a: point,
                b: Some(above),
            },
        );
    sketch
}

/// Whether the decoded orientation relation `definition` holds on the
/// decoded geometry: a horizontal line has no v extent, a vertical line no
/// u extent, and a point pair shares its stated coordinate. `None` for
/// another kind.
fn orientation_holds(decoded: &CadIr, relation: &SketchRelation<Planar>) -> Option<bool> {
    let curve = |operand: &Operand<Planar>| {
        let Operand::Entity(id) = operand else {
            return None;
        };
        let entity = decoded
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == id)?;
        match &entity.definition {
            EntityDefinition::Free(curve)
            | EntityDefinition::Defined {
                solved: Some(curve),
                ..
            } => Some(curve),
            EntityDefinition::Defined { .. } => None,
        }
    };
    let (horizontal, a, b) = match relation {
        SketchRelation::Horizontal { a, b } => (true, a, b),
        SketchRelation::Vertical { a, b } => (false, a, b),
        _ => return None,
    };
    if let Some(b) = b {
        let (Some(PlanarCurve::Point(a)), Some(PlanarCurve::Point(b))) = (curve(a), curve(b))
        else {
            return Some(false);
        };
        let (a, b) = (a.get(), b.get());
        Some(if horizontal {
            (a.v - b.v).abs() <= TOLERANCE
        } else {
            (a.u - b.u).abs() <= TOLERANCE
        })
    } else {
        let Some(PlanarCurve::Line { start, end }) = curve(a) else {
            return Some(false);
        };
        let (start, end) = (start.get(), end.get());
        let (du, dv) = (end.u - start.u, end.v - start.v);
        Some(if horizontal {
            dv.abs() <= TOLERANCE * du.hypot(dv)
        } else {
            du.abs() <= TOLERANCE * du.hypot(dv)
        })
    }
}

#[test]
fn orientation_relations_follow_each_plane_frame() {
    let mut ir = scoped_cube();
    let (cos, sin) = (3f64.sqrt() / 2.0, 0.5);
    let sources = [
        // Quarter turns from Fusion's frame on each plane.
        oriented(
            "xy",
            PrincipalEntity::XyPlane,
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
        ),
        oriented(
            "xz",
            PrincipalEntity::XzPlane,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
        ),
        oriented(
            "yz",
            PrincipalEntity::YzPlane,
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
        ),
        // Normals opposite the plane's: a reflection, and a reflection with
        // a quarter turn.
        oriented(
            "mirror",
            PrincipalEntity::XzPlane,
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        ),
        oriented(
            "mirror-turn",
            PrincipalEntity::XyPlane,
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ),
        oriented(
            "oblique",
            PrincipalEntity::XyPlane,
            [cos, sin, 0.0],
            [-sin, cos, 0.0],
        ),
    ];
    let mut ids = Vec::new();
    for source in sources {
        ids.push(source.add_to(&mut ir));
    }
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    for (at, id) in ids.into_iter().enumerate() {
        members.insert(at, Member::Feature(id));
    }
    let (report, decoded) = write(&ir);
    assert_eq!(decoded.design.sketches.len(), 6, "{:#?}", report.losses);
    let checked = decoded
        .design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| {
            orientation_holds(&decoded, &constraint.relation)
                .map(|holds| (holds, &constraint.relation))
        })
        .collect::<Vec<_>>();
    assert_eq!(checked.len(), 20, "{checked:#?}");
    assert!(checked.iter().all(|(holds, _)| *holds), "{checked:#?}");
    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    )
    .join("\n");
    for name in ["h", "v", "pq", "pr"] {
        assert!(
            omitted.contains(constraint_id("oblique", name).as_str()),
            "{omitted}"
        );
        for written in ["xy", "xz", "yz", "mirror", "mirror-turn"] {
            assert!(
                !omitted.contains(constraint_id(written, name).as_str()),
                "{omitted}"
            );
        }
    }
}

#[test]
fn a_failure_in_the_sketch_records_keeps_the_design() {
    super::super::FAIL_NEXT_SKETCHES.with(|fail| fail.set(true));
    let (ir, _) = scoped_sketches();
    let (report, decoded) = write(&ir);
    assert!(decoded.design.sketches.is_empty(), "{:#?}", report.losses);
    assert!(decoded.design.features.iter().any(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::Stored { .. }
    )));
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.message.contains("stores no design")
                || loss.message.contains("writes no design")),
        "{:#?}",
        report.losses
    );
    let missing = loss(&report, "export/evaluation.missing").join("\n");
    for dropped in ["sketch1", "sketch2", "sketch3", "sketch5"] {
        assert!(
            missing.contains(&format!(
                "{} (its sketch is dropped because the writer failed with the design's sketches (not implemented yet: a test failure of the sketch records))",
                feature_id(dropped)
            )),
            "{missing}"
        );
    }
    assert!(
        missing.contains(&format!(
            "{} (its sketch lies on a plane tilted from every origin plane)",
            feature_id("sketch4")
        )),
        "{missing}"
    );
    assert!(loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string()
    )
    .is_empty());
}

/// The model-space position of the decoded sketch point `id`.
fn decoded_point(decoded: &CadIr, id: &SketchEntityId) -> Option<[f64; 3]> {
    let entity = decoded
        .design
        .sketch_entities
        .iter()
        .find(|entity| &entity.id == id)?;
    let EntityDefinition::Free(PlanarCurve::Point(position)) = &entity.definition else {
        return None;
    };
    let sketch = decoded
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id == entity.sketch)?;
    let SketchPlane::Placed(frame) = &sketch.plane else {
        return None;
    };
    let frame = frame.resolved.as_ref()?;
    let (origin, u, v, p) = (
        frame.origin.get(),
        Vector3::from(frame.x_axis),
        Vector3::from(frame.y_axis),
        position.get(),
    );
    Some([
        origin.x + p.u * u.x + p.v * v.x,
        origin.y + p.u * u.y + p.v * v.y,
        origin.z + p.u * u.z + p.v * v.z,
    ])
}

/// The positions of the decoded points that hold `role` in the arc.
fn arc_role_points(decoded: &CadIr, role: &DefiningRole) -> Vec<[f64; 3]> {
    let arc = decoded
        .design
        .sketch_entities
        .iter()
        .find(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Arc { .. })
            )
        })
        .expect("the written arc");
    decoded
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            entity
                .roles
                .iter()
                .any(|held| held.of == arc.id && held.role == *role)
        })
        .filter_map(|entity| decoded_point(decoded, &entity.id))
        .collect()
}

#[test]
fn a_point_off_the_end_it_names_does_not_bound_the_written_arc() {
    let mut ir = scoped_cube();
    let mut sketch = Source::new(
        "off",
        picked(principal(PrincipalEntity::XyPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    sketch
        .entity(
            "start",
            PlanarCurve::Point(point2(6.0, 0.0)),
            &[("arc", DefiningRole::Start)],
        )
        .entity(
            "end",
            PlanarCurve::Point(point2(0.0, 5.0)),
            &[("arc", DefiningRole::End)],
        )
        .entity(
            "arc",
            PlanarCurve::Arc {
                center: point2(0.0, 0.0),
                radius: PositiveLength::new(5.0).expect("a radius"),
                start: Angle::ZERO,
                end: Angle::QUARTER_TURN,
            },
            &[],
        );
    let id = sketch.add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));

    let (report, decoded) = write(&ir);
    let at = |role: &DefiningRole, expected: [f64; 3]| {
        let points = arc_role_points(&decoded, role);
        let [point] = points.as_slice() else {
            panic!("one {role:?} point: {points:?}");
        };
        for (value, expected) in point.iter().zip(expected) {
            assert!((value - expected).abs() < TOLERANCE, "{role:?}: {point:?}");
        }
    };
    at(&DefiningRole::Start, [5.0, 0.0, 0.0]);
    at(&DefiningRole::End, [0.0, 5.0, 0.0]);
    let stray = decoded
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| decoded_point(&decoded, &entity.id))
        .any(|[x, y, _]| (x - 6.0).abs() < TOLERANCE && y.abs() < TOLERANCE);
    assert!(stray, "the source point keeps its position");

    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    );
    let names = |entity: &str| {
        let role = format!("{}'s role", entity_id("off", entity));
        omitted.iter().any(|message| message.contains(&role))
    };
    assert!(names("start"), "{omitted:#?}");
    assert!(!names("end"), "{omitted:#?}");
}

/// A line along +x to `(10, 0)` and an arc from there turning up to
/// `(15, 5)`, each with its own end points: a tangent at the shared ends
/// (`joint`), and a tangent of the arc to a rising line at a point that ends
/// no curve as the writer bounds it (`rise`).
fn tangent_sketch() -> Source {
    let mut sketch = Source::new(
        "tangent",
        picked(principal(PrincipalEntity::XyPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    sketch
        .entity(
            "l0",
            PlanarCurve::Point(point2(0.0, 0.0)),
            &[("line", DefiningRole::Start)],
        )
        .entity(
            "line-end",
            PlanarCurve::Point(point2(10.0, 0.0)),
            &[("line", DefiningRole::End)],
        )
        .entity(
            "arc-start",
            PlanarCurve::Point(point2(10.0, 0.0)),
            &[("arc", DefiningRole::Start)],
        )
        .entity(
            "arc-end",
            PlanarCurve::Point(point2(15.0, 5.0)),
            &[("arc", DefiningRole::End)],
        )
        .entity("stray", PlanarCurve::Point(point2(15.0, 5.0)), &[])
        .entity(
            "line",
            PlanarCurve::Line {
                start: point2(0.0, 0.0),
                end: point2(10.0, 0.0),
            },
            &[],
        )
        .entity(
            "arc",
            PlanarCurve::Arc {
                center: point2(10.0, 5.0),
                radius: PositiveLength::new(5.0).expect("a radius"),
                start: Angle::THREE_QUARTER_TURN,
                end: Angle::ZERO,
            },
            &[],
        )
        .entity(
            "rise",
            PlanarCurve::Line {
                start: point2(15.0, 5.0),
                end: point2(15.0, 15.0),
            },
            &[],
        );
    let (line, arc, rise) = (
        sketch.operand("line"),
        sketch.operand("arc"),
        sketch.operand("rise"),
    );
    let contact = |p: &str, q: &str| {
        Some(Contact::Ends([
            entity_id("tangent", p),
            entity_id("tangent", q),
        ]))
    };
    sketch
        .constraint(
            "joint",
            SketchRelation::Tangent {
                a: line,
                b: arc.clone(),
                contact: contact("line-end", "arc-start"),
            },
        )
        .constraint(
            "rise",
            SketchRelation::Tangent {
                a: arc,
                b: rise,
                contact: contact("arc-end", "stray"),
            },
        );
    sketch
}

#[test]
fn a_tangent_contact_at_the_ends_is_written_as_a_coincidence_or_named() {
    let mut ir = scoped_cube();
    let id = tangent_sketch().add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));
    let (report, decoded) = write(&ir);
    assert_eq!(decoded.design.sketches.len(), 1, "{:#?}", report.losses);
    let kinds = decoded
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| &constraint.relation)
        .collect::<Vec<_>>();
    let tangents = kinds
        .iter()
        .filter(|kind| format!("{kind:?}").starts_with("Tangent"))
        .count();
    assert_eq!(tangents, 2, "{kinds:#?}");
    let joint = [10.0, 0.0, 0.0];
    let joined = kinds.iter().any(|kind| match kind {
        SketchRelation::Coincident { a, b } => [a, b].iter().all(|operand| match operand {
            Operand::Entity(point) => {
                decoded_point(&decoded, point).is_some_and(|at| near(at, joint))
            }
            _ => false,
        }),
        _ => false,
    });
    assert!(joined, "{kinds:#?}");
    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    )
    .join("\n");
    assert!(
        omitted.contains(&format!(
            "the contact of {}",
            constraint_id("tangent", "rise")
        )),
        "{omitted}"
    );
    assert!(
        !omitted.contains(constraint_id("tangent", "joint").as_str()),
        "{omitted}"
    );
}

#[test]
fn a_tangent_contact_at_the_ends_writes_its_endpoint_branch() {
    use super::super::sketch::{plan, RelationKind, TangencyEnds};
    let mut ir = scoped_cube();
    let id = tangent_sketch().add_to(&mut ir);
    let plan = plan(&ir, &[&id], None, &std::collections::BTreeMap::new());
    let [item] = plan.items.as_slice() else {
        panic!("one written sketch: {:?}", plan.unwritten);
    };
    let tangents = item
        .relations
        .iter()
        .filter_map(|relation| match relation.kind {
            RelationKind::Tangent(ends) => Some(ends),
            _ => None,
        })
        .collect::<Vec<_>>();
    // The line's stored end meets the arc's stored start, where both run
    // along +x.
    assert_eq!(
        tangents,
        [
            Some(TangencyEnds {
                starts: [false, true],
                aligned: true,
            }),
            None,
        ]
    );
    let joins = item
        .relations
        .iter()
        .filter(|relation| relation.kind == RelationKind::Coincident)
        .count();
    assert_eq!(joins, 1);
}

#[test]
fn relation_ordinals_are_named_in_a_sketch_without_dimensions() {
    let (ir, _) = scoped_sketches();
    let (report, _) = write(&ir);
    let note = residual_note(&report, "relation ordinals", "one relation-ordinal note");
    assert!(!note.contains("dimension frames"), "{note}");
}

#[test]
fn a_tangent_via_a_shared_endpoint_writes_its_branch_and_branchless_uses_shared_class() {
    use super::super::sketch::{plan, RelationKind, TangencyEnds};
    use super::super::types;
    let mut ir = scoped_cube();
    // A line along +x to `joint`, and an arc from `joint` turning up to
    // `(20, 10)`: `joint` bounds both curves.
    let mut sketch = Source::new(
        "tangent-via",
        picked(principal(PrincipalEntity::XyPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    sketch
        .entity(
            "p0",
            PlanarCurve::Point(point2(0.0, 0.0)),
            &[("line", DefiningRole::Start)],
        )
        .entity(
            "joint",
            PlanarCurve::Point(point2(10.0, 0.0)),
            &[("line", DefiningRole::End), ("arc", DefiningRole::Start)],
        )
        .entity(
            "arc-end",
            PlanarCurve::Point(point2(20.0, 10.0)),
            &[("arc", DefiningRole::End)],
        )
        .entity(
            "line",
            PlanarCurve::Line {
                start: point2(0.0, 0.0),
                end: point2(10.0, 0.0),
            },
            &[],
        )
        .entity(
            "arc",
            PlanarCurve::Arc {
                center: point2(10.0, 10.0),
                radius: PositiveLength::new(10.0).expect("a radius"),
                start: Angle::THREE_QUARTER_TURN,
                end: Angle::ZERO,
            },
            &[],
        );
    let (line, arc) = (sketch.operand("line"), sketch.operand("arc"));
    sketch
        .constraint(
            "via-end",
            SketchRelation::Tangent {
                a: line.clone(),
                b: arc.clone(),
                contact: Some(Contact::Via(entity_id("tangent-via", "joint"))),
            },
        )
        .constraint(
            "no-contact",
            SketchRelation::Tangent {
                a: line,
                b: arc,
                contact: None,
            },
        );
    let id = sketch.add_to(&mut ir);
    let planned = plan(&ir, &[&id], None, &std::collections::BTreeMap::new());
    let [item] = planned.items.as_slice() else {
        panic!("one written sketch: {:?}", planned.unwritten);
    };
    let tangents = item
        .relations
        .iter()
        .filter_map(|relation| match relation.kind {
            RelationKind::Tangent(ends) => Some(ends),
            _ => None,
        })
        .collect::<Vec<_>>();
    // The line's stored end meets the arc's stored start, where both run
    // along +x.
    assert_eq!(
        tangents,
        [
            Some(TangencyEnds {
                starts: [false, true],
                aligned: true,
            }),
            None,
        ]
    );
    let shared = item
        .relations
        .iter()
        .filter(|relation| !matches!(relation.kind, RelationKind::Tangent(Some(_))))
        .count();
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));
    let (report, decoded, bytes) = write_bytes(&ir);
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let records_of = |row: &crate::writer::generate::presentation::TypeRow| {
        design
            .primary
            .iter()
            .filter(|(index, _)| design.type_of(*index).0.eq_ignore_ascii_case(row.guid))
            .count()
    };
    // Only the tangency with an endpoint branch takes the tangency class;
    // every other relation, the branchless tangency among them, takes the
    // shared relation class.
    assert_eq!(records_of(&types::SKETCH_TANGENCY), 1);
    assert_eq!(records_of(&types::SKETCH_RELATION), shared);
    let decoded_tangents = decoded
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| matches!(constraint.relation, SketchRelation::Tangent { .. }))
        .count();
    assert_eq!(decoded_tangents, 2, "{:#?}", report.losses);
}

/// A sketch feature's name is written as the sketch display name and reads
/// back as the name of the sketch feature; a name with a control character
/// keeps Fusion's default name and is reported.
#[test]
fn sketch_names_are_written_as_display_names() {
    let (mut ir, _) = scoped_sketches();
    let sketches = ir
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Sketch(_)))
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    assert!(sketches.len() >= 2, "{sketches:?}");
    let names = ["Profile A", "Bad\tName"];
    for (feature, name) in ir
        .design
        .features
        .iter_mut()
        .filter(|feature| sketches.contains(&feature.id))
        .zip(names)
    {
        feature.name = Some(name.to_owned());
    }
    let (report, decoded) = write(&ir);
    let read: Vec<&str> = decoded
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Sketch(_)))
        .filter_map(|feature| feature.name.as_deref())
        .collect();
    assert!(read.contains(&"Profile A"), "{read:?}");
    assert!(!read.contains(&"Bad\tName"), "{read:?}");
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.message.contains("without its name"))
        .collect::<Vec<_>>();
    assert_eq!(omitted.len(), 1, "{:#?}", report.losses);
    assert!(omitted[0].message.contains("Bad\tName"), "{omitted:#?}");
}

/// Sets the feature name and the sketch name of the `index`th sketch feature
/// of `ir`.
fn name_sketch(ir: &mut CadIr, index: usize, feature: Option<&str>, sketch: Option<&str>) {
    let owner = ir
        .design
        .features
        .iter_mut()
        .filter(|candidate| matches!(candidate.definition.operation, FeatureOperation::Sketch(_)))
        .nth(index)
        .expect("a sketch feature");
    owner.name = feature.map(str::to_owned);
    let FeatureOperation::Sketch(id) = &owner.definition.operation else {
        panic!("filtered to sketch features");
    };
    let id = id.clone();
    ir.design
        .sketches
        .iter_mut()
        .find(|candidate| candidate.id == id)
        .expect("the feature's sketch")
        .name = sketch.map(str::to_owned);
}

/// The slot holds one name of 1 to 256 UTF-16 code units: a longer name
/// keeps Fusion's default name and is reported; a sketch with no feature
/// name takes its own name; of a feature name and another sketch name, the
/// feature name is written and the sketch name reported.
#[test]
fn one_sketch_name_is_written_and_the_others_are_reported() {
    let (mut ir, _) = scoped_sketches();
    let long = "A".repeat(257);
    name_sketch(&mut ir, 0, Some(&long), None);
    name_sketch(&mut ir, 1, None, Some("Profile"));
    let (report, decoded) = write(&ir);
    let read: Vec<&str> = decoded
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Sketch(_)))
        .filter_map(|feature| feature.name.as_deref())
        .collect();
    assert!(read.contains(&"Profile"), "{read:?}");
    assert!(!read.contains(&long.as_str()), "{read:?}");
    let omitted = |name: &str| {
        report
            .losses
            .iter()
            .filter(|loss| loss.message.contains(&format!("its name {name}")))
            .count()
    };
    assert_eq!(omitted(&long), 1, "{:#?}", report.losses);
    assert_eq!(omitted("Profile"), 0, "{:#?}", report.losses);

    let (mut ir, _) = scoped_sketches();
    name_sketch(&mut ir, 0, Some("Sketch A"), Some("Profile"));
    let (report, decoded) = write(&ir);
    assert!(decoded
        .design
        .features
        .iter()
        .any(|feature| feature.name.as_deref() == Some("Sketch A")));
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.message.contains("its name Profile"))
            .count(),
        1,
        "{:#?}",
        report.losses
    );
}

/// A feature name with a control character over a sketch name that the slot
/// holds: the sketch name is written, and the feature name is reported with
/// the reason that the writer stores the other name.
#[test]
fn an_unstorable_feature_name_gives_way_to_the_sketch_name() {
    let (mut ir, _) = scoped_sketches();
    name_sketch(&mut ir, 0, Some("B\t"), Some("A"));
    let (report, decoded) = write(&ir);
    assert!(
        decoded
            .design
            .features
            .iter()
            .any(|feature| feature.name.as_deref() == Some("A")),
        "{:#?}",
        report.losses
    );
    let reported = report
        .losses
        .iter()
        .filter(|loss| loss.message.contains("its name B\t"))
        .collect::<Vec<_>>();
    assert_eq!(reported.len(), 1, "{:#?}", report.losses);
    assert!(
        reported[0]
            .message
            .contains("so the writer stores the other name"),
        "{reported:#?}"
    );
}

#[test]
fn a_derived_entity_is_written_as_its_solved_curve_without_its_derivation() {
    use cadmpeg_ir::design::ops::sketch::{Derivation, DerivationMode, EntityForm};
    let mut ir = scoped_cube();
    let mut sketch = Source::new(
        "derived",
        picked(principal(PrincipalEntity::XyPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    sketch
        .entity("p", PlanarCurve::Point(point2(2.0, 3.0)), &[])
        .entity(
            "l",
            PlanarCurve::Line {
                start: point2(0.0, 0.0),
                end: point2(4.0, 0.0),
            },
            &[],
        );
    let id = sketch.add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));
    let free = ir.clone();
    for entity in &mut ir.design.sketch_entities {
        let EntityDefinition::Free(curve) = &entity.definition else {
            continue;
        };
        if entity.sketch != sketch_id("derived") {
            continue;
        }
        entity.definition = EntityDefinition::Defined {
            form: Box::new(EntityForm::Derived(Box::new(Derivation {
                mode: DerivationMode::Project,
                source: Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native: None,
                },
                piece: None,
                link: None,
            }))),
            solved: Some(curve.clone()),
        };
    }
    let (report, decoded) = write(&ir);
    let omitted = loss(
        &report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    );
    for name in ["p", "l"] {
        let derivation = format!("{}'s derivation", entity_id("derived", name));
        assert!(
            omitted.iter().any(|message| message.contains(&derivation)),
            "{omitted:#?}"
        );
    }
    let curves = |ir: &CadIr| {
        ir.design
            .sketch_entities
            .iter()
            .map(|entity| &entity.definition)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(curves(&decoded), curves(&write(&free).1));
}
