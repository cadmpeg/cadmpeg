// SPDX-License-Identifier: Apache-2.0
//! The source's one sketch-driven revolve as a Fusion `Revolve` item in
//! place of the Base Feature (cadir-v11.md §3.4, Geometry-true; f3d.md §3.1,
//! "Records of a sketch-driven Revolve"): the rows of a one-sided full turn
//! about a line of its profile sketch after the shared rows of
//! [`super::item`], and the names of its result.

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, InputRole, PostStep, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::selection::{Ordered, PickTarget, Picks};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{is_full_turn, FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::BodyKind;

use super::extrude::profile::{ProfileLoop, ProfileRegion};
use super::extrude::{self, add, distance_to_axis, dot, point, scale, sub, unique, vector};
use super::item::body_faces::BodyFaces;
use super::item::{new_solid, Profiled, Rows};
use super::parameters::{OwnedParameter, ParameterPlan};
use super::sketch::{CurveGeometry, Entity, PlannedSketch};

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;
use crate::loss::F3dLossCode;

/// The expression of the `AlongAngle` parameter of a full turn (f3d.md
/// §3.1, "Angle owners").
const FULL_TURN: &str = "360.0 deg";

const NOT_PICKED_LINE: &str =
    "its axis input is not a coincident pick of one whole line of its profile sketch";
const UNHELD: &str = "its profile names a curve or point its sketch does not hold";
const NOT_FULL_TURN: &str = "its extent is not one-sided full turn";

#[derive(Debug)]
pub(super) struct RevolvePlan<'a> {
    pub(super) feature: &'a FeatureId,
    pub(super) sketch: usize,
    pub(super) after: usize,
    pub(super) preceding: usize,
    pub(super) profile: Vec<ProfileLoop>,
    pub(super) open_curve: bool,
    pub(super) axis: usize,
    /// The elements that the axis names in the source, where a line of the
    /// profile sketch on its value stands in for them.
    severed_axis: Vec<String>,
    on_axis: BTreeSet<usize>,
    pub(super) angle: OwnedParameter,
    pub(super) result: Option<RevolveResult<'a>>,
}

#[derive(Debug)]
pub(super) struct RevolveResult<'a> {
    pub(super) body: &'a BodyId,
    pub(super) sides: Vec<&'a FaceId>,
}

impl RevolvePlan<'_> {
    pub(super) fn entries(&self) -> impl Iterator<Item = (&ProfileLoop, usize)> {
        off_axis(&self.profile, &self.on_axis)
    }

    pub(super) fn axis_loss(&self) -> Option<LossNote> {
        (!self.severed_axis.is_empty()).then(|| {
            F3dLossCode::WriterRevolveAxisSubstituted.note(format!(
                "F3D turns {} about the line of its profile sketch on its stored axis; the link to the {} is not written",
                self.feature,
                self.severed_axis.join(", the ")
            ))
        })
    }
}

fn off_axis<'p>(
    profile: &'p [ProfileLoop],
    on_axis: &'p BTreeSet<usize>,
) -> impl Iterator<Item = (&'p ProfileLoop, usize)> {
    extrude::entries(profile, false)
        .filter(move |(profile_loop, at)| !on_axis.contains(&profile_loop.entries[*at].curve))
}

pub(super) fn add_missing_axes(
    sketches: &mut super::sketch::SketchPlan<'_>,
    target: &CadIr,
    features: &[&FeatureId],
) {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let linear = target
        .tolerances
        .linear
        .get()
        .max(super::MIN_LINEAR_TOLERANCE);
    let angular = target.tolerances.angular.get();
    let by_id = target
        .design
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<BTreeMap<_, _>>();
    for &feature_id in features {
        let Some(&feature) = by_id.get(feature_id) else {
            continue;
        };
        let FeatureOperation::Revolve(revolve) = &feature.definition.operation else {
            continue;
        };
        let Some(construction) = revolve.axis.as_ref() else {
            continue;
        };
        if !established(construction) {
            continue;
        }
        let Some(value) = construction.resolved.as_ref() else {
            continue;
        };
        let Some(sketch) = (match &revolve.profile.picks {
            Picks::Named(members) => {
                members
                    .as_slice()
                    .first()
                    .and_then(|pick| match &pick.target {
                        PickTarget::Sketch(id) => {
                            sketches.items.iter_mut().find(|item| item.sketch == id)
                        }
                        PickTarget::SketchEntity(entity) => sketches
                            .items
                            .iter_mut()
                            .find(|item| item.entities.contains_key(entity)),
                        _ => None,
                    })
            }
            _ => None,
        }) else {
            continue;
        };
        let picks_line = matches!(
            construction.inputs.as_slice(),
            [input] if construction.built_from_value().is_none() && picked_line(input, sketch).is_ok()
        );
        if picks_line {
            continue;
        }
        let Some([u, v, n]) = sketch.origin_plane().map(super::sketch::OriginPlane::axes) else {
            continue;
        };
        let origin = point(value.origin.get());
        let direction = vector(value.direction.as_raw());
        if dot(origin, n).abs() > linear || dot(direction, n).abs() > angular {
            continue;
        }
        let frame = Frame { u, v };
        let already = (0..sketch.curves.len()).any(|curve| {
            SketchLine::of(sketch, curve).is_some_and(|line| {
                [line.start, line.end]
                    .into_iter()
                    .all(|at| distance_to_axis(frame.model(at), origin, direction) <= linear)
            })
        });
        if already {
            continue;
        }
        let o2 = [dot(origin, u) / MM_PER_CM, dot(origin, v) / MM_PER_CM];
        let d2 = [dot(direction, u), dot(direction, v)];
        let dlen = d2[0].portable_hypot(d2[1]);
        if dlen <= angular {
            continue;
        }
        let d2 = [d2[0] / dlen, d2[1] / dlen];
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &[pu, pv] in &sketch.points {
            let t = (pu - o2[0]) * d2[0] + (pv - o2[1]) * d2[1];
            lo = lo.min(t);
            hi = hi.max(t);
        }
        let (lo, hi) = if lo.is_finite() && hi.is_finite() && hi > lo {
            (lo - 0.5, hi + 0.5)
        } else {
            (-1.0, 1.0)
        };
        let start = sketch.points.len();
        sketch.points.push([o2[0] + d2[0] * lo, o2[1] + d2[1] * lo]);
        let end = sketch.points.len();
        sketch.points.push([o2[0] + d2[0] * hi, o2[1] + d2[1] * hi]);
        sketch.curves.push(super::sketch::PlannedCurve {
            geometry: CurveGeometry::Line { start, end },
            construction: true,
        });
    }
}

pub(super) fn plan<'a>(
    rows: &Rows<'a, '_>,
    revolve: &'a Revolve,
    parameters: &mut ParameterPlan,
    ordinal: u32,
) -> Result<RevolvePlan<'a>, &'static str> {
    let target = rows.target;
    let Profiled {
        body,
        sketch,
        planned,
        after,
        preceding,
        region: ProfileRegion { loops, open_curve },
        linear,
    } = rows.profiled(&revolve.profile, revolve.loops)?;
    if revolve.fit.is_some() {
        return Err("its profile states a fit, which the writer does not write");
    }
    let construction = revolve.axis.as_ref().ok_or("its axis is not established")?;
    let frame = Frame::of(planned).ok_or("its sketch lies on a construction plane")?;
    let (axis, severed_axis) = axis(construction, planned, &frame, linear)?;
    let line = SketchLine::of(planned, axis).ok_or("its axis line has no length")?;
    let tolerance = linear / MM_PER_CM;
    let on_axis = beside(planned, &loops, &line, tolerance)?;
    let angular = target.tolerances.angular.get();
    let turn = turn(revolve, parameters, angular)?;
    new_solid(&revolve.output)?;
    let result = body
        .map(|body| {
            let kind = target
                .geometry
                .bodies
                .iter()
                .find(|candidate| &candidate.id == body)
                .map(|candidate| candidate.kind);
            if kind != Some(BodyKind::Solid) {
                return Err("its body is not a solid");
            }
            let entries = off_axis(&loops, &on_axis)
                .map(|(profile_loop, at)| profile_loop.entries[at].curve)
                .collect::<Vec<_>>();
            let sides = Faces::new(rows.body_faces(), body, linear, angular)
                .matched(planned, &frame, &entries, &line.model(&frame))
                .ok_or("its faces do not match its profile")?;
            Ok(RevolveResult { body, sides })
        })
        .transpose()?;
    Ok(RevolvePlan {
        feature: rows.feature,
        sketch,
        after,
        preceding,
        profile: loops,
        open_curve,
        axis,
        severed_axis,
        on_axis,
        angle: turn.own(parameters, ordinal),
        result,
    })
}

struct Frame {
    u: [f64; 3],
    v: [f64; 3],
}

impl Frame {
    fn of(sketch: &PlannedSketch<'_>) -> Option<Self> {
        let [u, v, _] = sketch.origin_plane()?.axes();
        Some(Self { u, v })
    }

    fn model(&self, [u, v]: [f64; 2]) -> [f64; 3] {
        add(scale(self.u, u * MM_PER_CM), scale(self.v, v * MM_PER_CM))
    }
}

struct SketchLine {
    start: [f64; 2],
    end: [f64; 2],
    direction: [f64; 2],
}

impl SketchLine {
    fn of(sketch: &PlannedSketch<'_>, curve: usize) -> Option<SketchLine> {
        let CurveGeometry::Line { start, end } = sketch.curves.get(curve)?.geometry else {
            return None;
        };
        let (start, end) = (*sketch.points.get(start)?, *sketch.points.get(end)?);
        let run = [end[0] - start[0], end[1] - start[1]];
        let length = run[0].portable_hypot(run[1]);
        (length > 0.0).then_some(SketchLine {
            start,
            end,
            direction: [run[0] / length, run[1] / length],
        })
    }

    fn model(&self, frame: &Frame) -> ModelLine {
        let origin = frame.model(self.start);
        let end = frame.model(self.end);
        let run = sub(end, origin);
        ModelLine {
            origin,
            direction: scale(run, 1.0 / dot(run, run).sqrt()),
        }
    }
}

struct ModelLine {
    origin: [f64; 3],
    direction: [f64; 3],
}

fn axis(
    construction: &Construction<kinds::Axis>,
    sketch: &PlannedSketch<'_>,
    frame: &Frame,
    linear: f64,
) -> Result<(usize, Vec<String>), &'static str> {
    if !established(construction) {
        return Err(
            "its axis construction states a method, solution, step or configuration value the writer does not write",
        );
    }
    let picked = match construction.inputs.as_slice() {
        [] => None,
        [_] if construction.built_from_value().is_some() => None,
        [input] => Some(picked_line(input, sketch)),
        _ => Some(Err("its axis has more than one input")),
    };
    let lies_on = |curve: usize, value: &cadmpeg_ir::design::construction::AxisValue| {
        let origin = point(value.origin.get());
        let direction = vector(value.direction.as_raw());
        SketchLine::of(sketch, curve).is_some_and(|line| {
            [line.start, line.end]
                .into_iter()
                .all(|at| distance_to_axis(frame.model(at), origin, direction) <= linear)
        })
    };
    let line_on = |value| {
        let mut lines = (0..sketch.curves.len())
            .filter(|curve| lies_on(*curve, value))
            .collect::<Vec<_>>();
        lines.sort_by_key(|curve| !sketch.curves[*curve].construction);
        lines.first().copied()
    };
    match (picked, &construction.resolved) {
        (Some(Ok(curve)), Some(value)) if !lies_on(curve, value) => {
            Err("its axis value does not lie on its picked line")
        }
        (Some(Ok(curve)), _) => Ok((curve, Vec::new())),
        (Some(Err(reason)), Some(value)) => line_on(value)
            .map(|curve| (curve, construction.link_names()))
            .ok_or(reason),
        (Some(Err(reason)), None) => Err(reason),
        (None, Some(value)) => line_on(value)
            .map(|curve| (curve, unread_links(construction, sketch, curve)))
            .ok_or("its axis is not a line of its profile sketch"),
        (None, None) => Err("its axis is not established"),
    }
}

/// Whether the resolved value of `construction` is its axis in every
/// configuration, and no part of it asks for a form that the writer lacks.
fn established(construction: &Construction<kinds::Axis>) -> bool {
    construction.solution.is_none()
        && construction.mode.is_none()
        && construction.resolved_in.is_empty()
        && construction
            .after
            .iter()
            .all(|step| matches!(step, PostStep::Flip(Dimension::Literal(_))))
}

/// The elements that the inputs of a construction built from its value name,
/// where `curve` is not the one element that they pick.
fn unread_links(
    construction: &Construction<kinds::Axis>,
    sketch: &PlannedSketch<'_>,
    curve: usize,
) -> Vec<String> {
    match construction.inputs.as_slice() {
        [ConstructionInput {
            reference: Some(InputReference::Picks(selection)),
            value: None,
            ..
        }] if picked_curve(&selection.picks, sketch) == Some(curve) => Vec::new(),
        _ => construction.link_names(),
    }
}

/// The line of `sketch` that is the one pick of `picks`.
fn picked_curve(picks: &Picks<Ordered>, sketch: &PlannedSketch<'_>) -> Option<usize> {
    let Picks::Named(members) = picks else {
        return None;
    };
    let [picked] = members.as_slice() else {
        return None;
    };
    let PickTarget::SketchEntity(entity) = &picked.target else {
        return None;
    };
    let Some(Entity::Curve(curve)) = sketch.entities.get(entity) else {
        return None;
    };
    let planned = sketch.curves.get(*curve)?;
    matches!(planned.geometry, CurveGeometry::Line { .. }).then_some(*curve)
}

fn picked_line(
    input: &ConstructionInput,
    sketch: &PlannedSketch<'_>,
) -> Result<usize, &'static str> {
    let unread = match &input.reference {
        Some(InputReference::Picks(selection)) => matches!(selection.picks, Picks::Unread),
        Some(InputReference::Built(_)) | None => false,
    };
    if input.role.is_none() || unread {
        return Err("its axis input is not read");
    }
    let ConstructionInput {
        role:
            Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
        reference: Some(InputReference::Picks(selection)),
        value: None,
        reversed: _,
    } = input
    else {
        return Err(NOT_PICKED_LINE);
    };
    picked_curve(&selection.picks, sketch).ok_or(NOT_PICKED_LINE)
}

fn beside(
    sketch: &PlannedSketch<'_>,
    profile: &[ProfileLoop],
    line: &SketchLine,
    tolerance: f64,
) -> Result<BTreeSet<usize>, &'static str> {
    let left = LinearForm::left_of(Point2::new(line.start[0], line.start[1]), line.direction);
    let mut on_axis = BTreeSet::new();
    let curves = profile
        .iter()
        .flat_map(|profile_loop| &profile_loop.entries)
        .map(|entry| {
            let curve = sketch.planar_curve(entry.curve).ok_or(UNHELD)?;
            if matches!(curve, PlanarCurve::Line { .. })
                && left.side(&curve, tolerance) == Some(Side::On)
            {
                on_axis.insert(entry.curve);
            }
            Ok(curve)
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    if left.side_over(&curves, tolerance).ok_or(UNHELD)? == Side::Both {
        return Err("its profile crosses its axis");
    }
    Ok(on_axis)
}

enum Turn<'a> {
    Literal,
    Parameter(&'a ParameterId, String),
}

impl Turn<'_> {
    fn own(self, parameters: &mut ParameterPlan, ordinal: u32) -> OwnedParameter {
        match self {
            Self::Literal => {
                parameters.owned(ordinal, FULL_TURN.to_owned(), UnitSymbol::Deg, TAU, false)
            }
            Self::Parameter(parameter, named) => {
                match parameters.claim(parameter, Quantity::ANGLE, ordinal) {
                    Some(claimed) => claimed,
                    None => parameters.owned(ordinal, named, UnitSymbol::Deg, TAU, true),
                }
            }
        }
    }
}

fn turn<'a>(
    revolve: &'a Revolve,
    parameters: &ParameterPlan,
    angular: f64,
) -> Result<Turn<'a>, &'static str> {
    const NOT_AN_ANGLE: &str = "its angle parameter is not written as an angle";
    let Some(Span::Between { start, end }) = &revolve.span else {
        return Err(NOT_FULL_TURN);
    };
    if !matches!(start.as_ref(), Limit::AtOrigin) {
        return Err(NOT_FULL_TURN);
    }
    match end.as_ref() {
        Limit::ThroughAll => Ok(Turn::Literal),
        Limit::Amount(Dimension::Literal(angle)) if is_full_turn(angle.get(), angular) => {
            Ok(Turn::Literal)
        }
        Limit::Amount(Dimension::Parameter(parameter)) => {
            let value = parameters
                .value(parameter, Quantity::ANGLE)
                .ok_or(NOT_AN_ANGLE)?;
            if !is_full_turn(value, angular) {
                return Err(NOT_FULL_TURN);
            }
            let named = parameters.name(parameter).ok_or(NOT_AN_ANGLE)?;
            Ok(Turn::Parameter(parameter, named.to_owned()))
        }
        _ => Err(NOT_FULL_TURN),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
}

struct Faces<'a, 'p> {
    bodies: &'p BodyFaces<'a>,
    surfaces: Vec<(&'a FaceId, Option<&'a SolvedSurfaceGeometry>)>,
    linear: f64,
    angular: f64,
}

impl<'a, 'p> Faces<'a, 'p> {
    fn new(bodies: &'p BodyFaces<'a>, body: &BodyId, linear: f64, angular: f64) -> Self {
        let surfaces = bodies
            .of(body)
            .into_iter()
            .map(|(face, surface)| (&face.id, surface))
            .collect();
        Self {
            bodies,
            surfaces,
            linear,
            angular,
        }
    }

    fn matches_boundary(&self, face: &FaceId, endpoints: [[f64; 3]; 2], axis: &ModelLine) -> bool {
        let coords = |p: [f64; 3]| {
            (
                distance_to_axis(p, axis.origin, axis.direction),
                dot(sub(p, axis.origin), axis.direction),
            )
        };
        let boundary = self
            .bodies
            .edges_of(face)
            .iter()
            .filter_map(|edge| self.bodies.ends.get(edge))
            .flat_map(|ends| ends.iter().copied())
            .map(coords)
            .collect::<Vec<_>>();
        endpoints.into_iter().all(|end| {
            let (er, ez) = coords(end);
            er <= self.linear
                || boundary.iter().any(|&(vr, vz)| {
                    (vr - er).abs() <= self.linear && (vz - ez).abs() <= self.linear
                })
        })
    }

    fn matched(
        &self,
        sketch: &PlannedSketch<'_>,
        frame: &Frame,
        curves: &[usize],
        axis: &ModelLine,
    ) -> Option<Vec<&'a FaceId>> {
        let mut sides = Vec::with_capacity(curves.len());
        for &curve in curves {
            let (kind, samples) = self.sweep(sketch, frame, curve, axis)?;
            let candidates = self
                .surfaces
                .iter()
                .filter(|(_, surface)| {
                    surface.is_some_and(|surface| {
                        self.about(surface, kind, axis)
                            && samples.iter().all(|at| self.holds(surface, *at))
                    })
                })
                .map(|(face, _)| *face)
                .collect::<Vec<_>>();
            let side =
                if let [only] = candidates[..] {
                    only
                } else {
                    unique(candidates.into_iter().filter(|face| {
                        self.matches_boundary(face, [samples[0], samples[2]], axis)
                    }))?
                };
            sides.push(side);
        }
        extrude::one_face_each(&sides, self.surfaces.len()).then_some(sides)
    }

    fn sweep(
        &self,
        sketch: &PlannedSketch<'_>,
        frame: &Frame,
        curve: usize,
        axis: &ModelLine,
    ) -> Option<(Kind, [[f64; 3]; 3])> {
        let at = |index: usize| sketch.points.get(index).map(|point| frame.model(*point));
        let on_sketch_circle = |center: [f64; 2], radius: f64, angle: f64| {
            let point = on_circle(Point2::new(center[0], center[1]), radius, angle);
            frame.model([point.u, point.v])
        };
        let radial = |p: [f64; 3]| distance_to_axis(p, axis.origin, axis.direction);
        let axial = |p: [f64; 3]| dot(sub(p, axis.origin), axis.direction);
        match sketch.curves.get(curve)?.geometry {
            CurveGeometry::Line { start, end } => {
                let (a, b) = (at(start)?, at(end)?);
                let middle = scale(add(a, b), 0.5);
                let kind = if (axial(a) - axial(b)).abs() <= self.linear {
                    Kind::Plane
                } else if (radial(a) - radial(b)).abs() <= self.linear {
                    Kind::Cylinder
                } else {
                    Kind::Cone
                };
                Some((kind, [a, middle, b]))
            }
            CurveGeometry::Arc {
                center,
                start,
                end,
                radius,
                angles,
            } => {
                let middle = on_sketch_circle(
                    *sketch.points.get(center)?,
                    radius,
                    f64::midpoint(angles[0], angles[1]),
                );
                Some((
                    self.round(radial(at(center)?)),
                    [at(start)?, middle, at(end)?],
                ))
            }
            CurveGeometry::Circle { center, radius } => {
                let middle = *sketch.points.get(center)?;
                let point = |turn: f64| on_sketch_circle(middle, radius, turn * TAU);
                Some((
                    self.round(radial(at(center)?)),
                    [point(0.0), point(1.0 / 3.0), point(2.0 / 3.0)],
                ))
            }
        }
    }

    fn round(&self, offset: f64) -> Kind {
        if offset <= self.linear {
            Kind::Sphere
        } else {
            Kind::Torus
        }
    }

    fn about(&self, surface: &SolvedSurfaceGeometry, kind: Kind, line: &ModelLine) -> bool {
        let along = |direction: &UnitVector3| {
            extrude::parallel(vector(direction.as_raw()), line.direction, self.angular).is_some()
        };
        let on = |at: FinitePoint3| {
            distance_to_axis(point(at.get()), line.origin, line.direction) <= self.linear
        };
        match (surface, kind) {
            (SolvedSurfaceGeometry::Plane(plane), Kind::Plane) => along(plane.frame().axis()),
            (SolvedSurfaceGeometry::Cylinder(cylinder), Kind::Cylinder) => {
                along(cylinder.frame().axis()) && on(cylinder.origin())
            }
            (SolvedSurfaceGeometry::Cone(cone), Kind::Cone) => {
                (cone.ratio().get() - 1.0).abs() <= self.angular
                    && along(cone.frame().axis())
                    && on(cone.origin())
            }
            (SolvedSurfaceGeometry::Torus(torus), Kind::Torus) => {
                along(torus.frame().axis()) && on(torus.center())
            }
            (SolvedSurfaceGeometry::Sphere(sphere), Kind::Sphere) => on(sphere.center()),
            _ => false,
        }
    }

    fn holds(&self, surface: &SolvedSurfaceGeometry, at: [f64; 3]) -> bool {
        surface
            .signed_distance(Point3::from(at))
            .is_some_and(|distance| distance.abs() <= self.linear)
    }
}

/// The token of the first side face (f3d.md §3.1, "Revolve face names").
const FIRST_SIDE_TOKEN: u64 = 3;

/// Name the result body and its faces in `native` (f3d.md §3.1, "Revolve
/// face names"): the body group `(3, "E", 1, 0, 0)` and side token `t`
/// `(digits(t), t, [E])` in entry order from `3`. A full turn has no cap.
pub(super) fn stamp(
    plan: &RevolvePlan<'_>,
    native: &mut cadmpeg_f3d_native::native::F3dNative,
) -> Result<(), cadmpeg_core::CodecError> {
    let result = plan.result.as_ref().ok_or_else(|| {
        cadmpeg_core::CodecError::Malformed("a rolled-back Revolve has no result".into())
    })?;
    extrude::name_result(
        "revolve",
        plan.preceding,
        result.body,
        (FIRST_SIDE_TOKEN..).zip(result.sides.iter().copied()),
        native,
    )
}
