// SPDX-License-Identifier: Apache-2.0
//! A planar sketch of the design as a native sketch on a default plane.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, Relation as InputRelation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension as Value;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, DistanceAxis, EntityDefinition, Operand as DesignOperand, Planar, PlanarCurve,
    RadialMeasure, Sketch as DesignSketch, SketchConstraint, SketchEntity, SketchPlane,
    SketchRelation,
};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::topology::Sense;

use super::super::sketch::{Curve, Dimension, DimensionClass, Operand, Point, Relation, Sketch};
use super::super::tree::Plane;
use super::resolve;
use crate::design_v11::profile_check;
use crate::records::SketchRelationKind;
use crate::stored::IR_TO_NATIVE;

/// Largest sine of the angle between a sketch normal and the normal of its
/// default plane.
const PLANE_NORMAL_SINE: f64 = 4.472_135_953_881_545e-5;

/// Largest sine of the angle between a sketch axis and an axis of its default
/// plane.
const PLANE_AXIS_TOLERANCE: f64 = 1.0e-9;

const PLANE_OFFSET_TOLERANCE_MM: f64 = 1.0e-6;

const CIRCLE_POINT_DEGREES: f64 = 17.0;

pub(super) struct Written<'a> {
    pub(super) sketch: Sketch,
    pub(super) flipped: bool,
    pub(super) closed: Option<Arrangement>,
    pub(super) constraints: Vec<&'a SketchConstraint<Planar>>,
    pub(super) dropped: Vec<(&'a SketchConstraint<Planar>, String)>,
    /// The constraint and the parameter of each dimension of `sketch`.
    pub(super) dimensions: Vec<(&'a SketchConstraint<Planar>, Option<&'a ParameterId>)>,
    /// Whether the design attaches the sketch to more than its default plane.
    pub(super) attached: bool,
}

pub(super) fn sketch<'a>(
    ir: &'a CadIr,
    sketch: &DesignSketch,
    feature_id: u32,
) -> Result<Written<'a>, String> {
    let frame = Frame::of(sketch)?;
    let mut entities = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .collect::<Vec<_>>();
    entities.sort_by(|left, right| left.id.cmp(&right.id));
    let geometry = Geometry::of(&frame, &entities, ir.tolerances.linear)?;
    let (closed, chains) = geometry.chains(ir, sketch).unzip();
    let mut written = Written {
        sketch: Sketch {
            name: String::new(),
            feature_id,
            plane: frame.plane,
            points: Vec::new(),
            curves: Vec::new(),
            relations: Vec::new(),
            dimensions: Vec::new(),
            chains: chains.unwrap_or_default(),
        },
        flipped: frame.flipped,
        closed,
        constraints: Vec::new(),
        dropped: Vec::new(),
        dimensions: Vec::new(),
        attached: frame.attached,
    };
    let mut constraints = ir
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| constraint.sketch == sketch.id)
        .collect::<Vec<_>>();
    constraints.sort_by(|left, right| left.id.cmp(&right.id));
    for constraint in constraints {
        match rows(ir, constraint, &frame, &geometry) {
            Ok(Rows::Relations(relations)) => written.sketch.relations.extend(relations),
            Ok(Rows::Dimension(dimension, parameter)) => {
                written.dimensions.push((constraint, parameter));
                written.sketch.dimensions.push(dimension);
            }
            Err(reason) => {
                written.dropped.push((constraint, reason));
                continue;
            }
        }
        written.constraints.push(constraint);
    }
    written.sketch.points = geometry.points;
    written.sketch.curves = geometry.lines;
    written.sketch.curves.extend(geometry.arcs);
    Ok(written)
}

/// Whether `placement` is attached to more than the default plane `plane`.
fn is_attached(placement: &Construction<kinds::Frame>, plane: Plane) -> bool {
    let lies_on_plane = |input: &ConstructionInput| {
        let whole = input.role.as_ref().is_none_or(|role| {
            role.subject == Subject::Whole && role.relation == InputRelation::Coincident
        });
        let entity = input.principal().map(|(entity, _)| entity);
        whole && entity.and_then(Plane::of) == Some(plane)
    };
    !placement.after.is_empty()
        || match placement.inputs.as_slice() {
            [] => false,
            [input] => !lies_on_plane(input),
            _ => true,
        }
}

struct Frame {
    plane: Plane,
    attached: bool,
    flipped: bool,
    origin: Point3,
    x: Vector3,
    y: Vector3,
}

impl Frame {
    fn of(sketch: &DesignSketch) -> Result<Self, String> {
        let SketchPlane::Placed(placement) = &sketch.plane else {
            return Err(format!("sketch {} is a block definition", sketch.id));
        };
        let frame = placement
            .resolved
            .as_ref()
            .ok_or_else(|| format!("sketch {} states no solved frame", sketch.id))?;
        let origin = frame.origin.get();
        let (plane, sense) =
            PrincipalEntity::parallel_plane(origin, frame.z_axis, PLANE_NORMAL_SINE)
                .filter(|(_, _, offset)| offset.abs() <= PLANE_OFFSET_TOLERANCE_MM)
                .and_then(|(plane, sense, _)| Some((Plane::of(plane)?, sense)))
                .ok_or_else(|| format!("sketch {} lies on no default plane", sketch.id))?;
        Ok(Self {
            plane,
            attached: is_attached(placement, plane),
            flipped: sense == Sense::Reversed,
            origin,
            x: *frame.x_axis.as_raw(),
            y: *frame.y_axis.as_raw(),
        })
    }

    fn place(&self, point: Point2) -> [f64; 2] {
        let model = Vector3::new(
            self.origin.x + point.u * self.x.x + point.v * self.y.x,
            self.origin.y + point.u * self.x.y + point.v * self.y.y,
            self.origin.z + point.u * self.x.z + point.v * self.y.z,
        );
        let [u, v, _] = self.plane.axes();
        [u, v].map(|axis| unsigned_zero(dot(model, axis) * IR_TO_NATIVE))
    }

    fn aligned(&self, axis: Vector3) -> Option<(bool, bool)> {
        let [u, v, _] = self.plane.axes();
        let (across, up) = (dot(axis, u), dot(axis, v));
        if up.abs() <= PLANE_AXIS_TOLERANCE {
            Some((true, across < 0.0))
        } else if across.abs() <= PLANE_AXIS_TOLERANCE {
            Some((false, up < 0.0))
        } else {
            None
        }
    }
}

struct Geometry<'a> {
    points: Vec<Point>,
    lines: Vec<Curve>,
    arcs: Vec<Curve>,
    handles: BTreeMap<&'a SketchEntityId, Operand>,
    roles: BTreeMap<(&'a SketchEntityId, u8), Option<usize>>,
    positions: Vec<Point2>,
    moved: BTreeSet<usize>,
    tolerance: f64,
}

const START: u8 = 0;
const END: u8 = 1;
const CENTRE: u8 = 2;

impl<'a> Geometry<'a> {
    fn of(
        frame: &Frame,
        entities: &[&'a SketchEntity<Planar>],
        tolerance: PositiveLength,
    ) -> Result<Self, String> {
        let mut geometry = Self {
            points: Vec::new(),
            lines: Vec::new(),
            arcs: Vec::new(),
            handles: BTreeMap::new(),
            roles: BTreeMap::new(),
            positions: Vec::new(),
            moved: BTreeSet::new(),
            tolerance: tolerance.get() * IR_TO_NATIVE,
        };
        let mut curves = Vec::new();
        for &entity in entities {
            if entity.construction == Some(true) || entity.centerline == Some(true) {
                return Err(format!(
                    "sketch entity {} is construction geometry",
                    entity.id
                ));
            }
            let (EntityDefinition::Free(curve)
            | EntityDefinition::Defined {
                solved: Some(curve),
                ..
            }) = &entity.definition
            else {
                return Err(format!("sketch entity {} has no solved curve", entity.id));
            };
            match curve {
                PlanarCurve::Point(position) => geometry.point_entity(frame, entity, *position),
                _ => curves.push((&entity.id, curve)),
            }
        }
        for (id, curve) in curves {
            let operand = geometry.curve(frame, id, curve)?;
            geometry.handles.insert(id, operand);
        }
        Ok(geometry)
    }

    fn point_entity(
        &mut self,
        frame: &Frame,
        entity: &'a SketchEntity<Planar>,
        position: FinitePoint2,
    ) {
        let index = self.points.len();
        self.points.push(Point {
            at: frame.place(position.get()),
            kind: 0,
        });
        self.positions.push(position.get());
        self.handles.insert(&entity.id, Operand::Point(index));
        for role in &entity.roles {
            let key = match role.role {
                DefiningRole::Start => START,
                DefiningRole::End => END,
                DefiningRole::Center => CENTRE,
                _ => continue,
            };
            cadmpeg_core::decode::insert_unique(&mut self.roles, (&role.of, key), index);
        }
    }

    fn point(
        &mut self,
        curve: &SketchEntityId,
        role: u8,
        at: [f64; 2],
        kind: u32,
    ) -> Result<usize, String> {
        match self.roles.get(&(curve, role)) {
            None => Ok(self.own_point(at, kind)),
            Some(None) => Err(format!(
                "sketch entity {curve} has several points of one role"
            )),
            Some(&Some(index)) => {
                let point = &mut self.points[index];
                if point.kind != 0 && point.kind != kind {
                    return Err(format!(
                        "a point of sketch entity {curve} is also one of a curve of another kind"
                    ));
                }
                point.kind = kind;
                let [across, up] = [point.at[0] - at[0], point.at[1] - at[1]];
                if across.portable_hypot(up) > self.tolerance {
                    self.moved.insert(index);
                }
                Ok(index)
            }
        }
    }

    fn own_point(&mut self, at: [f64; 2], kind: u32) -> usize {
        let index = self.points.len();
        self.points.push(Point { at, kind });
        index
    }

    fn curve(
        &mut self,
        frame: &Frame,
        id: &SketchEntityId,
        curve: &PlanarCurve,
    ) -> Result<Operand, String> {
        match curve {
            PlanarCurve::Line { start, end } => {
                let start = self.point(id, START, frame.place(start.get()), 1)?;
                let end = self.point(id, END, frame.place(end.get()), 1)?;
                let index = self.lines.len();
                self.lines.push(Curve::Line { start, end });
                Ok(Operand::Line(index))
            }
            PlanarCurve::Circle { center, radius } => {
                let centre = self.point(id, CENTRE, frame.place(center.get()), 1)?;
                let at = self.points[centre].at;
                let radius = radius.get() * IR_TO_NATIVE;
                let point = on_circle(
                    Point2::new(at[0], at[1]),
                    radius,
                    CIRCLE_POINT_DEGREES.to_radians(),
                );
                let on = self.own_point([point.u, point.v], 1);
                let index = self.arcs.len();
                self.arcs.push(Curve::Circle { on, centre });
                Ok(Operand::Arc(index))
            }
            PlanarCurve::Arc { center, .. } => {
                let [start, end] = curve
                    .ends()
                    .ok_or_else(|| format!("sketch entity {id} ends outside the finite plane"))?
                    .map(|end| frame.place(end.get()));
                let mut ends = [(START, start), (END, end)];
                if frame.flipped {
                    ends.reverse();
                }
                let [start, end] = ends;
                let start = self.point(id, start.0, start.1, 2)?;
                let end = self.point(id, end.0, end.1, 2)?;
                let centre = self.point(id, CENTRE, frame.place(center.get()), 2)?;
                let index = self.arcs.len();
                self.arcs.push(Curve::Arc { start, end, centre });
                Ok(Operand::Arc(index))
            }
            _ => Err(format!("sketch entity {id} has no native curve form here")),
        }
    }

    fn walked<'c>(
        &self,
        id: &SketchEntityId,
        curve: &'c PlanarCurve,
    ) -> Option<Cow<'c, PlanarCurve>> {
        let moved = |role| {
            let index = self.roles.get(&(id, role)).copied().flatten()?;
            self.moved.contains(&index).then(|| self.positions[index])
        };
        let (start, end, centre) = (moved(START), moved(END), moved(CENTRE));
        if start.is_none() && end.is_none() && centre.is_none() {
            return Some(Cow::Borrowed(curve));
        }
        let place = |moved: Option<Point2>, stated: Point2| moved.unwrap_or(stated);
        Some(Cow::Owned(match curve {
            PlanarCurve::Line {
                start: from,
                end: to,
            } => PlanarCurve::Line {
                start: FinitePoint2::new(place(start, from.get()))?,
                end: FinitePoint2::new(place(end, to.get()))?,
            },
            PlanarCurve::Circle { center, radius } => PlanarCurve::Circle {
                center: FinitePoint2::new(place(centre, center.get()))?,
                radius: *radius,
            },
            PlanarCurve::Arc { center, .. } => {
                let [from, to] = curve.ends()?;
                let centre = place(centre, center.get());
                let out = |point: Point2| [point.u - centre.u, point.v - centre.v];
                let [across, up] = out(place(start, from.get()));
                let [to_across, to_up] = out(place(end, to.get()));
                let radius = across.portable_hypot(up);
                let apart = (radius - to_across.portable_hypot(to_up)).abs();
                if apart * IR_TO_NATIVE > self.tolerance {
                    return None;
                }
                PlanarCurve::Arc {
                    center: FinitePoint2::new(centre)?,
                    radius: PositiveLength::new(radius)?,
                    start: Angle::new(up.portable_atan2(across))?,
                    end: Angle::new(to_up.portable_atan2(to_across))?,
                }
            }
            _ => return None,
        }))
    }

    fn chains(&self, ir: &CadIr, sketch: &DesignSketch) -> Option<(Arrangement, Vec<Vec<usize>>)> {
        let position = |id: &SketchEntityId| match self.handles.get(id) {
            Some(Operand::Line(position)) => Some(*position),
            Some(Operand::Arc(position)) => self.lines.len().checked_add(*position),
            Some(Operand::Point(_)) | None => None,
        };
        let walked = profile_check::curves(&sketch.id, &ir.design.sketch_entities)
            .ok()?
            .into_iter()
            .map(|(id, curve)| Some((id, self.walked(id, curve)?)))
            .collect::<Option<Vec<_>>>()?;
        let curves = walked
            .iter()
            .map(|(id, curve)| (*id, curve.as_ref()))
            .collect();
        let arrangement = profile_check::arrange(&sketch.id, &curves, |_| false).ok()?;
        let chains = profile_check::whole_chains(&arrangement)?
            .into_iter()
            .map(|chain| chain.into_iter().map(position).collect())
            .collect::<Option<Vec<Vec<_>>>>()?;
        (!chains.is_empty()).then_some((arrangement, chains))
    }

    fn entity(&self, id: &SketchEntityId) -> Result<Operand, String> {
        self.handles
            .get(id)
            .copied()
            .ok_or_else(|| format!("its operand {id} is not in the sketch"))
    }

    fn operand(&self, operand: &DesignOperand<Planar>) -> Result<Operand, String> {
        match operand {
            DesignOperand::Entity(id) => self.entity(id),
            DesignOperand::Frame(_) | DesignOperand::Model(_) => {
                Err("its operand is outside the sketch".into())
            }
        }
    }
}

enum Rows<'a> {
    Relations(Vec<Relation>),
    Dimension(Dimension, Option<&'a ParameterId>),
}

fn rows<'a>(
    ir: &'a CadIr,
    constraint: &'a SketchConstraint<Planar>,
    frame: &Frame,
    geometry: &Geometry<'_>,
) -> Result<Rows<'a>, String> {
    use SketchRelationKind as Kind;

    if resolve(ir, constraint.active.as_ref())? == Some(false) {
        return Err("it is inactive".into());
    }
    let row = |kind: Kind, operands: Vec<Operand>| {
        Ok(Rows::Relations(vec![Relation {
            code: kind.native_code(),
            operands,
        }]))
    };
    let pair = |kind: Kind, a: &DesignOperand<Planar>, b: &DesignOperand<Planar>| {
        row(kind, vec![geometry.operand(a)?, geometry.operand(b)?])
    };
    match &constraint.relation {
        SketchRelation::Coincident { a, b } => {
            let (a, b) = (geometry.operand(a)?, geometry.operand(b)?);
            if a == b {
                return Ok(Rows::Relations(Vec::new()));
            }
            row(Kind::Coincident, vec![a, b])
        }
        SketchRelation::Concentric { a, b } => pair(Kind::Concentric, a, b),
        SketchRelation::Collinear { a, b } => pair(Kind::Collinear, a, b),
        SketchRelation::Parallel { a, b } => pair(Kind::Parallel, a, b),
        SketchRelation::Perpendicular { a, b } => pair(Kind::Perpendicular, a, b),
        SketchRelation::Tangent {
            a,
            b,
            contact: None,
        } => pair(Kind::Tangent, a, b),
        SketchRelation::Midpoint { point, of } => row(
            Kind::Midpoint,
            vec![geometry.entity(point)?, geometry.operand(of)?],
        ),
        SketchRelation::Fixed { of } => row(Kind::Fixed, vec![geometry.operand(of)?]),
        SketchRelation::Horizontal { a, b } => {
            alignment(frame.aligned(frame.x), a, b.as_ref(), geometry)
        }
        SketchRelation::Vertical { a, b } => {
            alignment(frame.aligned(frame.y), a, b.as_ref(), geometry)
        }
        SketchRelation::Equal { members } => {
            let members = members
                .iter()
                .map(|member| geometry.operand(member))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Rows::Relations(
                members
                    .windows(2)
                    .map(|pair| Relation {
                        code: Kind::Equal.native_code(),
                        operands: pair.to_vec(),
                    })
                    .collect(),
            ))
        }
        SketchRelation::Distance { sides: Some(_), .. } => {
            Err("the writer writes no side of an arc for a distance".into())
        }
        SketchRelation::Distance {
            a,
            b,
            along,
            doubled,
            sides: None,
            value,
        } if *doubled != Some(true) => {
            let operands = [geometry.operand(a)?, geometry.operand(b)?];
            let (class, operands) = distance(along.as_ref(), operands, frame)?;
            dimension(ir, constraint, class, Kind::Distance, operands, value)
        }
        SketchRelation::Radial { of, measure, value } => {
            let kind = match measure {
                RadialMeasure::Radius => Kind::Radius,
                RadialMeasure::Diameter => Kind::Diameter,
                _ => return Err("it measures an ellipse".into()),
            };
            let of = geometry.entity(of)?;
            if !matches!(of, Operand::Arc(_)) {
                return Err("it measures no arc or circle".into());
            }
            dimension(
                ir,
                constraint,
                DimensionClass::Circle,
                kind,
                vec![of],
                value,
            )
        }
        _ => Err("it has no native form here".into()),
    }
}

fn alignment(
    aligned: Option<(bool, bool)>,
    a: &DesignOperand<Planar>,
    b: Option<&DesignOperand<Planar>>,
    geometry: &Geometry<'_>,
) -> Result<Rows<'static>, String> {
    let (horizontal, _) = aligned.ok_or("the sketch axes are turned from its plane's")?;
    let mut operands = vec![geometry.operand(a)?];
    if let Some(b) = b {
        operands.push(geometry.operand(b)?);
    }
    let kind = match (horizontal, operands.as_slice()) {
        (true, [Operand::Line(_)]) => SketchRelationKind::Horizontal,
        (false, [Operand::Line(_)]) => SketchRelationKind::Vertical,
        (true, [Operand::Point(_), Operand::Point(_)]) => SketchRelationKind::HorizontalPoints,
        (false, [Operand::Point(_), Operand::Point(_)]) => SketchRelationKind::VerticalPoints,
        _ => return Err("it aligns other than one line or two points".into()),
    };
    Ok(Rows::Relations(vec![Relation {
        code: kind.native_code(),
        operands,
    }]))
}

fn distance(
    along: Option<&DistanceAxis<Planar>>,
    operands: [Operand; 2],
    frame: &Frame,
) -> Result<(DimensionClass, Vec<Operand>), String> {
    const NO_FORM: &str = "its distance has no native form here";
    let [a, b] = operands;
    let axis = match along {
        Some(DistanceAxis::Aligned) => {
            return match (a, b) {
                (Operand::Point(_), Operand::Point(_)) => {
                    Ok((DimensionClass::PointPoint, vec![a, b]))
                }
                (Operand::Point(_), Operand::Line(_)) => {
                    Ok((DimensionClass::PointLine, vec![a, b]))
                }
                (Operand::Line(_), Operand::Point(_)) => {
                    Ok((DimensionClass::PointLine, vec![b, a]))
                }
                (Operand::Line(_), Operand::Line(_)) => Ok((DimensionClass::LineLine, vec![a, b])),
                _ => Err(NO_FORM.into()),
            }
        }
        Some(DistanceAxis::Horizontal) => frame.x,
        Some(DistanceAxis::Vertical) => frame.y,
        Some(DistanceAxis::Along(_)) | None => return Err(NO_FORM.into()),
    };
    match (frame.aligned(axis), a, b) {
        (Some((true, against)), Operand::Point(_), Operand::Point(_)) => Ok((
            DimensionClass::Horizontal,
            if against { vec![b, a] } else { vec![a, b] },
        )),
        _ => Err(NO_FORM.into()),
    }
}

fn dimension<'a>(
    ir: &'a CadIr,
    constraint: &'a SketchConstraint<Planar>,
    class: DimensionClass,
    kind: SketchRelationKind,
    operands: Vec<Operand>,
    value: &'a Value<Length>,
) -> Result<Rows<'a>, String> {
    let parameter = match value {
        Value::Literal(_) => None,
        Value::Parameter(id) | Value::Negated(id) => ir
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id),
    };
    if parameter.is_some_and(|parameter| parameter.definition == ParameterDefinition::Driven) {
        return Err("its value is driven by the geometry".into());
    }
    let stated = parameter
        .and_then(|parameter| parameter.name.as_ref())
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .or(constraint.name.as_deref())
        .unwrap_or(constraint.id.as_str());
    let value = resolve(ir, Some(value))?.ok_or("it has no value")?.get();
    Ok(Rows::Dimension(
        Dimension {
            class,
            name: stated.to_owned(),
            value: unsigned_zero(value * IR_TO_NATIVE),
            code: kind.native_code(),
            operands,
        },
        parameter.map(|parameter| &parameter.id),
    ))
}

/// `value`, with `0` for the `-0` that a computation gives.
fn unsigned_zero(value: f64) -> f64 {
    value + 0.0
}

fn dot(vector: Vector3, axis: [f64; 3]) -> f64 {
    vector.x * axis[0] + vector.y * axis[1] + vector.z * axis[2]
}
