// SPDX-License-Identifier: Apache-2.0
//! Planar sketches as `Sketcher::SketchObject`.

mod system;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::dressup::CenterSource;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, DefiningRole, DistanceAxis, EllipseAxes, EntityDefinition, Operand, Planar,
    PlanarCurve, RadialMeasure, Sketch, SketchEntity, SketchPlane, SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::Vector3;

use super::{element, frame_placement, picked_plane, principal_pick, Out};
use crate::builder::FcstdPropertyValue;
use crate::loss::FreecadLossCode;
use crate::property_type::{CONSTRAINT_LIST_TAG, GEOMETRY_LIST_TAG};
use system::{Carrier, Equation, Locus, Refusal, Straight, System};

/// `Sketcher` geometry index for "no geometry".
const UNDEFINED: Geometry = Geometry::Reserved(-2000);
/// `Part::AttachEnginePlane` map mode `ObjectXY`.
pub(super) const OBJECT_XY: i64 = 2;
/// The position tolerance of a point on a curve vertex.
const VERTEX: f64 = 1e-6;
/// The angle agreement tolerance of a stored angular constraint, in radians.
const ANGLE_AGREEMENT: f64 = 1e-6;

/// A sketch frame in model coordinates.
#[derive(Debug, Clone, Copy)]
pub(super) struct Frame {
    pub(super) origin: [f64; 3],
    pub(super) x: [f64; 3],
    pub(super) y: [f64; 3],
}

impl Frame {
    pub(super) fn normal(&self) -> [f64; 3] {
        let (x, y) = (self.x, self.y);
        [
            x[1] * y[2] - x[2] * y[1],
            x[2] * y[0] - x[0] * y[2],
            x[0] * y[1] - x[1] * y[0],
        ]
    }
}

/// A written sketch.
pub(super) struct WrittenSketch {
    pub(super) name: String,
    pub(super) frame: Frame,
    /// The number of written curves that are not construction geometry.
    pub(super) profile_curves: usize,
    /// The construction line entities in geometry order; `Axis<k>` names the
    /// `k`-th.
    pub(super) construction_lines: Vec<SketchEntityId>,
    /// The written points, circles and arcs that are not construction
    /// geometry. A hole can stand at the center of each.
    pub(super) centers: BTreeMap<SketchEntityId, CenterSource>,
}

/// The center that a hole reads from `entity`.
pub(super) fn center_source(entity: &SketchEntity<Planar>) -> Option<CenterSource> {
    match solved(entity)? {
        PlanarCurve::Point(_) => Some(CenterSource::Points),
        PlanarCurve::Circle { .. } => Some(CenterSource::Circles),
        PlanarCurve::Arc { .. } => Some(CenterSource::Arcs),
        _ => None,
    }
}

/// Whether `entity` is construction geometry of its sketch.
pub(super) fn is_construction(entity: &SketchEntity<Planar>) -> bool {
    entity.construction == Some(true) || entity.centerline == Some(true)
}

pub(super) fn principal(entity: PrincipalEntity) -> Option<Frame> {
    let origin = [0.0; 3];
    match entity {
        PrincipalEntity::XyPlane => Some(Frame {
            origin,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        }),
        PrincipalEntity::XzPlane => Some(Frame {
            origin,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 0.0, -1.0],
        }),
        PrincipalEntity::YzPlane => Some(Frame {
            origin,
            x: [0.0, 0.0, -1.0],
            y: [0.0, 1.0, 0.0],
        }),
        _ => None,
    }
}

fn triple(vector: Vector3) -> [f64; 3] {
    [vector.x, vector.y, vector.z]
}

/// The frame of a sketch: its solved frame, else the frame of the principal
/// plane its plane input names.
fn frame(out: &mut Out<'_>, sketch: &Sketch) -> Option<Frame> {
    let SketchPlane::Placed(construction) = &sketch.plane else {
        return None;
    };
    if let Some(resolved) = &construction.resolved {
        let origin = resolved.origin.get();
        return Some(Frame {
            origin: [origin.x, origin.y, origin.z],
            x: triple(Vector3::from(resolved.x_axis)),
            y: triple(Vector3::from(resolved.y_axis)),
        });
    }
    let frame = match principal_pick(construction).and_then(principal) {
        Some(frame) => frame,
        None => plane_frame(picked_plane(out.ir, construction)?)?,
    };
    out.loss(
        FreecadLossCode::WriterDesignReadingAssumed,
        format!(
            "FCStd export places sketch {} in the frame of the plane it picks, because the sketch \
             states no solved frame",
            sketch.id
        ),
    );
    Some(frame)
}

/// The frame of a datum plane: its solved frame, else that of the principal
/// plane it is.
fn plane_frame(plane: &Construction<kinds::Plane>) -> Option<Frame> {
    let Some(resolved) = &plane.resolved else {
        return principal_pick(plane).and_then(principal);
    };
    let origin = resolved.origin.get();
    let (x, z) = (
        Vector3::from(resolved.x_axis),
        Vector3::from(resolved.normal),
    );
    Some(Frame {
        origin: [origin.x, origin.y, origin.z],
        x: triple(x),
        y: triple(z.cross(x)),
    })
}

/// A curve as written: its carrier, solver parameters and XML carrier.
struct Curve {
    carrier: Carrier,
    parameters: Vec<f64>,
    type_name: &'static str,
    tag: &'static str,
    attributes: Vec<(&'static str, String)>,
}

fn center_attributes(center: [f64; 2]) -> Vec<(&'static str, String)> {
    vec![
        ("CenterX", center[0].to_string()),
        ("CenterY", center[1].to_string()),
        ("CenterZ", "0".into()),
        ("NormalX", "0".into()),
        ("NormalY", "0".into()),
        ("NormalZ", "1".into()),
    ]
}

/// The end angle of a counterclockwise arc that starts at `start`.
fn forward(start: f64, end: f64) -> f64 {
    let mut end = end;
    while end <= start {
        end += std::f64::consts::TAU;
    }
    end
}

fn curve(geometry: &PlanarCurve) -> Option<Curve> {
    Some(match geometry {
        PlanarCurve::Point(point) => {
            let p = point.get();
            Curve {
                carrier: Carrier::Point,
                parameters: vec![p.u, p.v],
                type_name: "Part::GeomPoint",
                tag: "GeomPoint",
                attributes: vec![
                    ("X", p.u.to_string()),
                    ("Y", p.v.to_string()),
                    ("Z", "0".into()),
                ],
            }
        }
        PlanarCurve::Line { start, end } => {
            let (a, b) = (start.get(), end.get());
            Curve {
                carrier: Carrier::Line,
                parameters: vec![a.u, a.v, b.u, b.v],
                type_name: "Part::GeomLineSegment",
                tag: "LineSegment",
                attributes: vec![
                    ("StartX", a.u.to_string()),
                    ("StartY", a.v.to_string()),
                    ("StartZ", "0".into()),
                    ("EndX", b.u.to_string()),
                    ("EndY", b.v.to_string()),
                    ("EndZ", "0".into()),
                ],
            }
        }
        PlanarCurve::Circle { center, radius } => {
            let c = center.get();
            let mut attributes = center_attributes([c.u, c.v]);
            attributes.extend([
                ("AngleXU", "0".into()),
                ("Radius", radius.get().to_string()),
            ]);
            Curve {
                carrier: Carrier::Circle,
                parameters: vec![c.u, c.v, radius.get()],
                type_name: "Part::GeomCircle",
                tag: "Circle",
                attributes,
            }
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let c = center.get();
            let (a0, a1) = (start.get(), forward(start.get(), end.get()));
            let mut attributes = center_attributes([c.u, c.v]);
            attributes.extend([
                ("AngleXU", "0".into()),
                ("Radius", radius.get().to_string()),
                ("StartAngle", a0.to_string()),
                ("EndAngle", a1.to_string()),
            ]);
            Curve {
                carrier: Carrier::Arc,
                parameters: vec![c.u, c.v, radius.get(), a0, a1],
                type_name: "Part::GeomArcOfCircle",
                tag: "ArcOfCircle",
                attributes,
            }
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let c = center.get();
            let axis = major.get();
            let axes = EllipseAxes {
                range: range.map(|range| [range[0].get(), range[1].get()]),
                ..EllipseAxes::new(axis[1].atan2(axis[0]), [radii[0].get(), radii[1].get()])
            }
            .major_first();
            let mut attributes = center_attributes([c.u, c.v]);
            attributes.extend([
                ("MajorRadius", axes.radii[0].to_string()),
                ("MinorRadius", axes.radii[1].to_string()),
                ("AngleXU", axes.angle.to_string()),
            ]);
            let mut parameters = vec![c.u, c.v, axes.angle, axes.radii[0], axes.radii[1]];
            let bounded = axes.range.is_some();
            if let Some([a0, a1]) = axes.range {
                let a1 = forward(a0, a1);
                attributes.extend([("StartAngle", a0.to_string()), ("EndAngle", a1.to_string())]);
                parameters.extend([a0, a1]);
            }
            Curve {
                carrier: Carrier::Ellipse { bounded },
                parameters,
                type_name: if bounded {
                    "Part::GeomArcOfEllipse"
                } else {
                    "Part::GeomEllipse"
                },
                tag: if bounded { "ArcOfEllipse" } else { "Ellipse" },
                attributes,
            }
        }
        PlanarCurve::Parabola {
            vertex,
            axis,
            focal,
            range: Some(range),
        } => {
            let v = vertex.get();
            let axis = axis.get();
            let mut attributes = center_attributes([v.u, v.v]);
            attributes.extend([
                ("Focal", focal.get().to_string()),
                ("AngleXU", axis[1].atan2(axis[0]).to_string()),
                ("StartAngle", range[0].get().to_string()),
                ("EndAngle", range[1].get().to_string()),
            ]);
            Curve {
                carrier: Carrier::Other,
                parameters: vec![],
                type_name: "Part::GeomArcOfParabola",
                tag: "ArcOfParabola",
                attributes,
            }
        }
        _ => return None,
    })
}

fn geometry_row(index: usize, curve: &Curve, construction: bool) -> FcstdPropertyValue {
    let flags = format!("{:032b}", if construction { 2 } else { 0 });
    element(
        "Geometry",
        &[
            ("type", curve.type_name.to_owned()),
            ("id", (index + 1).to_string()),
            ("migrated", "1".into()),
        ],
        vec![
            element(
                "GeoExtensions",
                &[("count", "1".into())],
                vec![element(
                    "GeoExtension",
                    &[
                        ("type", "Sketcher::SketchGeometryExtension".into()),
                        ("id", (index + 1).to_string()),
                        ("internalGeometryType", "0".into()),
                        ("geometryModeFlags", flags),
                        ("geometryLayer", "0".into()),
                    ],
                    vec![],
                )],
            ),
            element(
                curve.tag,
                &curve
                    .attributes
                    .iter()
                    .map(|(key, value)| (*key, value.clone()))
                    .collect::<Vec<_>>(),
                vec![],
            ),
            element(
                "Construction",
                &[("value", u8::from(construction).to_string())],
                vec![],
            ),
        ],
    )
}

fn solved(entity: &SketchEntity<Planar>) -> Option<&PlanarCurve> {
    match &entity.definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { solved, .. } => solved.as_ref(),
    }
}

/// An operand as the written sketch states it.
#[derive(Debug, Clone, Copy)]
enum Reference {
    Point(Locus),
    Curve(usize, Carrier),
    Axis(Straight),
}

impl Reference {
    fn locus(self) -> Option<Locus> {
        match self {
            Self::Point(locus) => Some(locus),
            Self::Curve(geometry, Carrier::Circle | Carrier::Arc | Carrier::Ellipse { .. }) => {
                Some(Locus::At(geometry, 3))
            }
            _ => None,
        }
    }

    fn straight(self) -> Option<Straight> {
        match self {
            Self::Curve(geometry, Carrier::Line) => Some(Straight::Line(geometry)),
            Self::Axis(axis) => Some(axis),
            _ => None,
        }
    }

    fn circular(self) -> Option<usize> {
        match self {
            Self::Curve(geometry, Carrier::Circle | Carrier::Arc) => Some(geometry),
            _ => None,
        }
    }
}

fn locus_ref(locus: Locus) -> (Geometry, i64) {
    match locus {
        Locus::At(geometry, position) => (Geometry::Element(geometry), i64::from(position)),
        Locus::Root => (Geometry::Reserved(-1), 1),
    }
}

fn straight_ref(line: Straight) -> (Geometry, i64) {
    match line {
        Straight::Line(geometry) => (Geometry::Element(geometry), 0),
        Straight::Horizontal => (Geometry::Reserved(-1), 0),
        Straight::Vertical => (Geometry::Reserved(-2), 0),
    }
}

/// A geometry reference of a constraint: a sketch element or a reserved number.
#[derive(Clone, Copy)]
enum Geometry {
    Element(usize),
    Reserved(i64),
}

impl std::fmt::Display for Geometry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Element(index) => index.fmt(formatter),
            Self::Reserved(number) => number.fmt(formatter),
        }
    }
}

/// One `Sketcher::Constraint` row.
struct Row {
    kind: u8,
    refs: Vec<(Geometry, i64)>,
    value: f64,
    driving: bool,
    expression: Option<String>,
    equation: Option<Equation>,
    /// The other row that the relation needs to hold for the whole line.
    companion: Option<Box<Row>>,
}

impl Row {
    fn new(kind: u8, refs: Vec<(Geometry, i64)>, equation: Equation) -> Self {
        Self {
            kind,
            refs,
            value: 0.0,
            driving: true,
            expression: None,
            equation: Some(equation),
            companion: None,
        }
    }

    fn beside(mut self, companion: Self) -> Self {
        self.companion = Some(Box::new(companion));
        self
    }

    fn xml(&self) -> FcstdPropertyValue {
        let at = |slot: usize| self.refs.get(slot).copied().unwrap_or((UNDEFINED, 0));
        let (first, second, third) = (at(0), at(1), at(2));
        element(
            "Constrain",
            &[
                ("Name", String::new()),
                ("Type", self.kind.to_string()),
                ("Value", self.value.to_string()),
                ("First", first.0.to_string()),
                ("FirstPos", first.1.to_string()),
                ("Second", second.0.to_string()),
                ("SecondPos", second.1.to_string()),
                ("Third", third.0.to_string()),
                ("ThirdPos", third.1.to_string()),
                ("IsDriving", u8::from(self.driving).to_string()),
                ("Orientation", "0".into()),
                ("LabelDistance", "10".into()),
                ("LabelPosition", "0".into()),
                ("IsInVirtualSpace", "0".into()),
                ("IsVisible", "1".into()),
                ("IsActive", "1".into()),
                ("MetaData", String::new()),
                (
                    "ElementIds",
                    format!("{} {} {}", first.0, second.0, third.0),
                ),
                (
                    "ElementPositions",
                    format!("{} {} {}", first.1, second.1, third.1),
                ),
            ],
            vec![],
        )
    }
}

/// The sketch state that constraint mapping reads.
struct Layout {
    system: System,
    references: BTreeMap<SketchEntityId, Reference>,
}

impl Layout {
    fn operand(&self, operand: &Operand<Planar>) -> Option<Reference> {
        match operand {
            Operand::Entity(id) => self.references.get(id).copied(),
            Operand::Frame(PrincipalEntity::Origin) => Some(Reference::Point(Locus::Root)),
            Operand::Frame(PrincipalEntity::XAxis) => Some(Reference::Axis(Straight::Horizontal)),
            Operand::Frame(PrincipalEntity::YAxis) => Some(Reference::Axis(Straight::Vertical)),
            Operand::Frame(_) | Operand::Model(_) => None,
        }
    }

    fn entity(&self, id: &SketchEntityId) -> Option<Reference> {
        self.references.get(id).copied()
    }
}

/// A measured value for a row: bound to its cell, or a reference value.
fn measure<T: Copy + Into<f64>>(
    out: &mut Out<'_>,
    dimension: &Dimension<T>,
) -> Option<super::parameters::Bound> {
    out.sheet.bind(out.ir, dimension, out.losses)
}

fn with_value(mut row: Row, bound: super::parameters::Bound, value: f64) -> Row {
    row.value = value;
    row.driving = !bound.driven;
    row.expression = bound.expression;
    if !row.driving {
        row.equation = None;
        row.companion = None;
    }
    row
}

fn relation(
    out: &mut Out<'_>,
    layout: &Layout,
    relation: &SketchRelation<Planar>,
) -> Result<Row, &'static str> {
    const UNREAD: &str = "an operand has no written sketch geometry";
    match relation {
        SketchRelation::Coincident { a, b } => {
            let (a, b) = (
                layout.operand(a).ok_or(UNREAD)?,
                layout.operand(b).ok_or(UNREAD)?,
            );
            let (point, other) = match (a, b) {
                (Reference::Point(_), _) => (a, b),
                _ => (b, a),
            };
            let Reference::Point(point) = point else {
                return Err("neither operand is a point");
            };
            match other {
                Reference::Point(other) => Ok(Row::new(
                    1,
                    vec![locus_ref(point), locus_ref(other)],
                    Equation::Coincident(point, other),
                )),
                Reference::Axis(axis) => Ok(Row::new(
                    13,
                    vec![locus_ref(point), straight_ref(axis)],
                    Equation::OnLine(point, axis),
                )),
                Reference::Curve(geometry, Carrier::Line) => Ok(Row::new(
                    13,
                    vec![locus_ref(point), (Geometry::Element(geometry), 0)],
                    Equation::OnLine(point, Straight::Line(geometry)),
                )),
                Reference::Curve(geometry, Carrier::Circle | Carrier::Arc) => Ok(Row::new(
                    13,
                    vec![locus_ref(point), (Geometry::Element(geometry), 0)],
                    Equation::OnCircle(point, geometry),
                )),
                Reference::Curve(..) => Err("the curve family takes no point-on-curve constraint"),
            }
        }
        SketchRelation::Concentric { a, b } => {
            let a = layout.operand(a).and_then(Reference::locus).ok_or(UNREAD)?;
            let b = layout.operand(b).and_then(Reference::locus).ok_or(UNREAD)?;
            Ok(Row::new(
                1,
                vec![locus_ref(a), locus_ref(b)],
                Equation::Coincident(a, b),
            ))
        }
        SketchRelation::Collinear { a, b } => {
            let a = layout
                .operand(a)
                .and_then(Reference::straight)
                .ok_or(UNREAD)?;
            let b = layout
                .operand(b)
                .and_then(Reference::straight)
                .ok_or(UNREAD)?;
            match (a, b) {
                (Straight::Line(x), Straight::Line(y)) => Ok(Row::new(
                    5,
                    vec![(Geometry::Element(x), 0), (Geometry::Element(y), 0)],
                    Equation::Collinear(x, y),
                )),
                (Straight::Line(x), axis) | (axis, Straight::Line(x)) => Ok(Row::new(
                    13,
                    vec![(Geometry::Element(x), 1), straight_ref(axis)],
                    Equation::OnLine(Locus::At(x, 1), axis),
                )
                .beside(Row::new(
                    13,
                    vec![(Geometry::Element(x), 2), straight_ref(axis)],
                    Equation::OnLine(Locus::At(x, 2), axis),
                ))),
                _ => Err("both operands are sketch axes"),
            }
        }
        SketchRelation::Parallel { a, b } | SketchRelation::Perpendicular { a, b } => {
            let a = layout
                .operand(a)
                .and_then(Reference::straight)
                .ok_or(UNREAD)?;
            let b = layout
                .operand(b)
                .and_then(Reference::straight)
                .ok_or(UNREAD)?;
            Ok(if matches!(relation, SketchRelation::Parallel { .. }) {
                Row::new(
                    4,
                    vec![straight_ref(a), straight_ref(b)],
                    Equation::Parallel(a, b),
                )
            } else {
                Row::new(
                    10,
                    vec![straight_ref(a), straight_ref(b)],
                    Equation::Perpendicular(a, b),
                )
            })
        }
        SketchRelation::Tangent { a, b, .. } => {
            let (a, b) = (
                layout.operand(a).ok_or(UNREAD)?,
                layout.operand(b).ok_or(UNREAD)?,
            );
            match (a.straight(), b.straight(), a.circular(), b.circular()) {
                (Some(Straight::Line(line)), _, _, Some(circle))
                | (_, Some(Straight::Line(line)), Some(circle), _) => Ok(Row::new(
                    5,
                    vec![(Geometry::Element(line), 0), (Geometry::Element(circle), 0)],
                    Equation::TangentLine(line, circle),
                )),
                (Some(Straight::Line(x)), Some(Straight::Line(y)), _, _) => Ok(Row::new(
                    5,
                    vec![(Geometry::Element(x), 0), (Geometry::Element(y), 0)],
                    Equation::Collinear(x, y),
                )),
                (_, _, Some(x), Some(y)) => {
                    let internal = layout.system.internal_tangency(x, y);
                    Ok(Row::new(
                        5,
                        vec![(Geometry::Element(x), 0), (Geometry::Element(y), 0)],
                        Equation::TangentCircles {
                            a: x,
                            b: y,
                            internal,
                        },
                    ))
                }
                _ => Err("the operand families take no tangency constraint"),
            }
        }
        SketchRelation::Horizontal { a, b } | SketchRelation::Vertical { a, b } => {
            let horizontal = matches!(relation, SketchRelation::Horizontal { .. });
            let kind = if horizontal { 2 } else { 3 };
            let a = layout.operand(a).ok_or(UNREAD)?;
            match (a, b) {
                (Reference::Curve(line, Carrier::Line), None) => Ok(Row::new(
                    kind,
                    vec![(Geometry::Element(line), 0)],
                    if horizontal {
                        Equation::Horizontal(line)
                    } else {
                        Equation::Vertical(line)
                    },
                )),
                (_, Some(b)) => {
                    let a = a.locus().ok_or(UNREAD)?;
                    let b = layout.operand(b).and_then(Reference::locus).ok_or(UNREAD)?;
                    Ok(Row::new(
                        kind,
                        vec![locus_ref(a), locus_ref(b)],
                        if horizontal {
                            Equation::HorizontalPoints(a, b)
                        } else {
                            Equation::VerticalPoints(a, b)
                        },
                    ))
                }
                _ => Err("the operand is not a line"),
            }
        }
        SketchRelation::Midpoint { point, of } => {
            let point = layout
                .entity(point)
                .and_then(Reference::locus)
                .ok_or(UNREAD)?;
            let Some(Straight::Line(line)) = layout.operand(of).and_then(Reference::straight)
            else {
                return Err("the midpoint is not of a line");
            };
            Ok(Row::new(
                14,
                vec![
                    (Geometry::Element(line), 1),
                    (Geometry::Element(line), 2),
                    locus_ref(point),
                ],
                Equation::Midpoint(Locus::At(line, 1), Locus::At(line, 2), point),
            ))
        }
        SketchRelation::Symmetric { a, b, about } => {
            let a = layout.operand(a).and_then(Reference::locus).ok_or(UNREAD)?;
            let b = layout.operand(b).and_then(Reference::locus).ok_or(UNREAD)?;
            let about = layout
                .operand(about)
                .and_then(Reference::straight)
                .ok_or(UNREAD)?;
            Ok(Row::new(
                14,
                vec![locus_ref(a), locus_ref(b), straight_ref(about)],
                Equation::SymmetricAbout(a, b, about),
            ))
        }
        SketchRelation::Equal { members } => {
            let [a, b] = members.as_slice() else {
                return Err("the relation does not have two members");
            };
            let (a, b) = (
                layout.operand(a).ok_or(UNREAD)?,
                layout.operand(b).ok_or(UNREAD)?,
            );
            match (a, b) {
                (Reference::Curve(x, Carrier::Line), Reference::Curve(y, Carrier::Line)) => {
                    Ok(Row::new(
                        12,
                        vec![(Geometry::Element(x), 0), (Geometry::Element(y), 0)],
                        Equation::EqualLength(x, y),
                    ))
                }
                _ => match (a.circular(), b.circular()) {
                    (Some(x), Some(y)) => Ok(Row::new(
                        12,
                        vec![(Geometry::Element(x), 0), (Geometry::Element(y), 0)],
                        Equation::EqualRadius(x, y),
                    )),
                    _ => Err("the members are neither two lines nor two circular curves"),
                },
            }
        }
        SketchRelation::Distance {
            a,
            b,
            along,
            doubled,
            sides,
            value,
        } => {
            if sides.is_some() {
                return Err("a distance to a stated side of a circle has no constraint");
            }
            if *doubled == Some(true) {
                return Err("a doubled distance has no constraint");
            }
            // A distance constraint has no sign, so a negative value turns the
            // expression that drives it.
            let mut bound = measure(out, value).ok_or("the distance value is not read")?;
            if bound.value < 0.0 {
                bound = bound.negated();
            }
            let (ra, rb) = (
                layout.operand(a).ok_or(UNREAD)?,
                layout.operand(b).ok_or(UNREAD)?,
            );
            let magnitude = bound.value;
            match along {
                Some(DistanceAxis::Horizontal | DistanceAxis::Vertical) => {
                    let horizontal = matches!(along, Some(DistanceAxis::Horizontal));
                    let (mut pa, mut pb) = (ra.locus().ok_or(UNREAD)?, rb.locus().ok_or(UNREAD)?);
                    let signed = layout.system.offset(pa, pb, horizontal).ok_or(UNREAD)?;
                    if signed < 0.0 {
                        std::mem::swap(&mut pa, &mut pb);
                    }
                    let row = if horizontal {
                        Row::new(
                            7,
                            vec![locus_ref(pa), locus_ref(pb)],
                            Equation::DistanceX(pa, pb, magnitude),
                        )
                    } else {
                        Row::new(
                            8,
                            vec![locus_ref(pa), locus_ref(pb)],
                            Equation::DistanceY(pa, pb, magnitude),
                        )
                    };
                    Ok(with_value(row, bound, magnitude))
                }
                None | Some(DistanceAxis::Aligned) => {
                    let row = match (ra.locus(), rb.locus(), ra.straight(), rb.straight()) {
                        (Some(pa), Some(pb), _, _) => Row::new(
                            6,
                            vec![locus_ref(pa), locus_ref(pb)],
                            Equation::Distance(pa, pb, magnitude),
                        ),
                        (Some(point), None, _, Some(line)) | (None, Some(point), Some(line), _) => {
                            Row::new(
                                6,
                                vec![locus_ref(point), straight_ref(line)],
                                Equation::DistanceToLine(point, line, magnitude),
                            )
                        }
                        (None, None, Some(Straight::Line(first)), Some(line)) => {
                            let point = Locus::At(first, 1);
                            Row::new(
                                6,
                                vec![locus_ref(point), straight_ref(line)],
                                Equation::DistanceToLine(point, line, magnitude),
                            )
                            .beside(Row::new(
                                4,
                                vec![(Geometry::Element(first), 0), straight_ref(line)],
                                Equation::Parallel(Straight::Line(first), line),
                            ))
                        }
                        _ => return Err("the operand families take no distance constraint"),
                    };
                    Ok(with_value(row, bound, magnitude))
                }
                Some(DistanceAxis::Along(_)) => {
                    Err("a distance along a direction has no constraint")
                }
            }
        }
        SketchRelation::Length { of, value } => {
            let [line] = of.as_slice() else {
                return Err("the length is not of one line");
            };
            let Some(Reference::Curve(line, Carrier::Line)) = layout.entity(line) else {
                return Err("the length is not of a line");
            };
            let bound = measure(out, value).ok_or("the length value is not read")?;
            let length = bound.value;
            Ok(with_value(
                Row::new(
                    6,
                    vec![(Geometry::Element(line), 0)],
                    Equation::Length(line, length),
                ),
                bound,
                length,
            ))
        }
        SketchRelation::Radial {
            of,
            measure: kind,
            value,
        } => {
            let geometry = layout
                .entity(of)
                .and_then(Reference::circular)
                .ok_or(UNREAD)?;
            let bound = measure(out, value).ok_or("the radial value is not read")?;
            match kind {
                RadialMeasure::Radius => {
                    let radius = bound.value;
                    Ok(with_value(
                        Row::new(
                            11,
                            vec![(Geometry::Element(geometry), 0)],
                            Equation::Radius(geometry, radius),
                        ),
                        bound,
                        radius,
                    ))
                }
                RadialMeasure::Diameter => {
                    let diameter = bound.value;
                    Ok(with_value(
                        Row::new(
                            18,
                            vec![(Geometry::Element(geometry), 0)],
                            Equation::Radius(geometry, diameter / 2.0),
                        ),
                        bound,
                        diameter,
                    ))
                }
                RadialMeasure::MajorRadius | RadialMeasure::MinorRadius => {
                    Err("an ellipse radius has no constraint")
                }
            }
        }
        SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            value,
            ..
        } => {
            let Some(Straight::Line(x)) = layout.operand(a).and_then(Reference::straight) else {
                return Err("the angle operand is not a line");
            };
            let Some(Straight::Line(y)) = layout.operand(b).and_then(Reference::straight) else {
                return Err("the angle operand is not a line");
            };
            let mut bound = measure(out, value).ok_or("the angle value is not read")?;
            let current = layout.system.angle(x, y).ok_or(UNREAD)?;
            if (current.abs() - bound.value.abs()).abs() > ANGLE_AGREEMENT {
                return Err("the angle is the supplement of the angle between the line directions");
            }
            if current * bound.value < 0.0 {
                bound = bound.negated();
            }
            Ok(with_value(
                Row::new(
                    9,
                    vec![(Geometry::Element(x), 0), (Geometry::Element(y), 0)],
                    Equation::Angle(x, y, current),
                ),
                bound,
                current,
            ))
        }
        SketchRelation::Native { .. } => Err("the native relation has no specified meaning"),
        _ => Err("the relation family has no constraint encoding"),
    }
}

/// Write `sketch` into the body at `body` and return its object.
///
/// `positions` names point entities that a hole reads as positions; the
/// writer writes them as normal points. Other points that a constraint
/// reads are construction points.
pub(super) fn write(
    out: &mut Out<'_>,
    sketch: &Sketch,
    body: usize,
    label: &str,
    positions: &BTreeSet<SketchEntityId>,
) -> Result<Option<WrittenSketch>, CodecError> {
    let Some(frame) = frame(out, sketch) else {
        out.loss(
            FreecadLossCode::WriterFeatureNotTransferred,
            format!(
                "FCStd export omits sketch {}: its plane has no frame",
                sketch.id
            ),
        );
        return Ok(None);
    };
    let entities = out
        .ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == sketch.id)
        .collect::<Vec<_>>();
    let constraints = out
        .ir
        .design
        .sketch_constraints
        .iter()
        .filter(|constraint| constraint.sketch == sketch.id)
        .collect::<Vec<_>>();
    let mut layout = Layout {
        system: System::default(),
        references: BTreeMap::new(),
    };
    let mut rows = Vec::new();
    let mut geometry_rows = Vec::new();
    let mut geometry = BTreeMap::new();
    let mut construction_lines = Vec::new();
    let mut centers = BTreeMap::new();
    let mut profile_curves = 0;
    for entity in &entities {
        let Some(shape) = solved(entity) else {
            out.loss(
                FreecadLossCode::WriterSketchEntityNotTransferred,
                format!(
                    "FCStd export omits sketch entity {}: it has no solved curve",
                    entity.id
                ),
            );
            continue;
        };
        if matches!(shape, PlanarCurve::Point(_)) {
            continue;
        }
        let Some(written) = curve(shape) else {
            out.loss(
                FreecadLossCode::WriterSketchEntityNotTransferred,
                format!("FCStd export omits sketch entity {}: the curve family has no Sketcher geometry", entity.id),
            );
            continue;
        };
        let construction = is_construction(entity);
        let index = layout.system.add(written.carrier, &written.parameters);
        if !construction {
            if let Some(source) = center_source(entity) {
                centers.insert(entity.id.clone(), source);
            }
            profile_curves += 1;
        }
        if construction && written.carrier == Carrier::Line {
            construction_lines.push(entity.id.clone());
        }
        geometry_rows.push(geometry_row(index, &written, construction));
        geometry.insert(entity.id.clone(), index);
        layout
            .references
            .insert(entity.id.clone(), Reference::Curve(index, written.carrier));
        out.held.insert(entity.id.as_str().to_owned());
    }
    let mut referenced = BTreeSet::new();
    for constraint in &constraints {
        let mut note = |operand: &Operand<Planar>| {
            if let Operand::Entity(id) = operand {
                referenced.insert(id.clone());
            }
        };
        match &constraint.relation {
            SketchRelation::Coincident { a, b }
            | SketchRelation::Concentric { a, b }
            | SketchRelation::Distance { a, b, .. } => {
                note(a);
                note(b);
            }
            SketchRelation::Horizontal { a, b } | SketchRelation::Vertical { a, b } => {
                note(a);
                if let Some(b) = b {
                    note(b);
                }
            }
            SketchRelation::Symmetric { a, b, .. } => {
                note(a);
                note(b);
            }
            SketchRelation::Midpoint { point, .. } => note(&Operand::Entity(point.clone())),
            _ => {}
        }
    }
    for entity in &entities {
        let Some(PlanarCurve::Point(point)) = solved(entity) else {
            continue;
        };
        let p = point.get();
        let mut loci = Vec::new();
        for role in &entity.roles {
            let Some(&of) = geometry.get(&role.of) else {
                continue;
            };
            let candidates: &[u8] = match role.role {
                DefiningRole::Start | DefiningRole::End => &[1, 2],
                DefiningRole::Center => &[3],
                _ => &[],
            };
            if let Some(position) = candidates.iter().copied().find(|position| {
                layout
                    .system
                    .at(Locus::At(of, *position))
                    .is_some_and(|q| (q[0] - p.u).hypot(q[1] - p.v) <= VERTEX)
            }) {
                loci.push(Locus::At(of, position));
            }
        }
        let is_position = positions.contains(&entity.id);
        // `FreeCAD` drills at a point of its own, and not at the end of a curve.
        if is_position || loci.is_empty() && referenced.contains(&entity.id) {
            let written = curve(&PlanarCurve::Point(*point))
                .ok_or_else(|| CodecError::malformed("point carrier"))?;
            let index = layout.system.add(Carrier::Point, &written.parameters);
            geometry_rows.push(geometry_row(index, &written, !is_position));
            loci.insert(0, Locus::At(index, 1));
            if is_position {
                centers.insert(entity.id.clone(), CenterSource::Points);
            }
        }
        let Some(&anchor) = loci.first() else {
            continue;
        };
        out.held.insert(entity.id.as_str().to_owned());
        layout
            .references
            .insert(entity.id.clone(), Reference::Point(anchor));
        for &other in &loci[1..] {
            let equation = Equation::Coincident(anchor, other);
            if layout.system.admit(&equation).is_ok() {
                rows.push(Row::new(
                    1,
                    vec![locus_ref(anchor), locus_ref(other)],
                    equation,
                ));
            }
        }
    }
    for constraint in constraints {
        let id = &constraint.id;
        match relation(out, &layout, &constraint.relation) {
            Ok(mut row) => {
                let companion = row.companion.take();
                let equations = row
                    .equation
                    .iter()
                    .chain(companion.iter().filter_map(|row| row.equation.as_ref()))
                    .collect::<Vec<_>>();
                let admitted = if equations.is_empty() {
                    Ok(vec![true])
                } else {
                    layout.system.admit_all(&equations)
                };
                let admitted = match admitted {
                    Ok(admitted) => admitted,
                    Err(refusal) => {
                        let reason = match refusal {
                            Refusal::Unsatisfied => "the stored geometry does not satisfy it",
                            Refusal::Redundant => "the written constraints already imply it",
                            Refusal::Unread => "an operand has no solver parameters",
                        };
                        out.loss(
                            FreecadLossCode::WriterSketchConstraintNotTransferred,
                            format!("FCStd export omits sketch constraint {id}: {reason}"),
                        );
                        continue;
                    }
                };
                out.held.insert(id.as_str().to_owned());
                rows.extend(
                    std::iter::once(row)
                        .chain(companion.map(|row| *row))
                        .zip(admitted)
                        .filter_map(|(row, admitted)| admitted.then_some(row)),
                );
            }
            Err(reason) => out.loss(
                FreecadLossCode::WriterSketchConstraintNotTransferred,
                format!("FCStd export omits sketch constraint {id}: {reason}"),
            ),
        }
    }
    let name = out.object("Sketch", "Sketcher::SketchObject", label)?;
    out.held.insert(sketch.id.as_str().to_owned());
    let placement = frame_placement(frame.origin, frame.x, frame.y)?;
    out.attach(&name, body, OBJECT_XY, placement.clone())?;
    out.property(&name, "Placement", "App::PropertyPlacement", placement)?;
    out.property(
        &name,
        "Geometry",
        "Part::PropertyGeometryList",
        element(
            GEOMETRY_LIST_TAG,
            &[("count", geometry_rows.len().to_string())],
            geometry_rows,
        ),
    )?;
    for (position, row) in rows.iter().enumerate() {
        if let Some(expression) = &row.expression {
            out.expression(
                &name,
                &format!("Constraints[{position}]"),
                expression.clone(),
            );
        }
    }
    out.property(
        &name,
        "Constraints",
        "Sketcher::PropertyConstraintList",
        element(
            CONSTRAINT_LIST_TAG,
            &[("count", rows.len().to_string())],
            rows.iter().map(Row::xml).collect(),
        ),
    )?;
    out.bodies[body].group.push(name.clone());
    Ok(Some(WrittenSketch {
        name,
        frame,
        profile_curves,
        construction_lines,
        centers,
    }))
}
