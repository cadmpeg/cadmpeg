// SPDX-License-Identifier: Apache-2.0
//! The exact conic and quadric carriers of `CadmpegBrepExactCarrierAPI`
//! (spec §17.7). The arrays of the prim hold the NURBS form of each carrier.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::portable::Portable;

use crate::brep::convert::{evaluate, surface_domain, surface_point};
use crate::brep::{
    AnalyticCurve, AnalyticSurface, Brep, Catalog, CurveKind, EdgeRecord, Frame, NurbsCurveRecord,
    NurbsSurfaceRecord, SurfaceKind,
};
use crate::schema::{index, integers, reals, token, vectors3, Issues};
use crate::stage::Prim;

pub(crate) const API_PREFIX: &str = "CadmpegBrepExactCarrierAPI:";
const NAMESPACE: &str = "cadmpeg:brepExactCarrier";
const FACE: &str = "face";
const EDGE: &str = "edge";

const SURFACES: [(SurfaceKind, &str); 5] = [
    (SurfaceKind::Plane, "planes"),
    (SurfaceKind::Cylinder, "cylinders"),
    (SurfaceKind::Cone, "cones"),
    (SurfaceKind::Sphere, "spheres"),
    (SurfaceKind::Torus, "tori"),
];
const CURVES: [(CurveKind, &str); 5] = [
    (CurveKind::Line, "lines"),
    (CurveKind::Circle, "circles"),
    (CurveKind::Ellipse, "ellipses"),
    (CurveKind::Parabola, "parabolas"),
    (CurveKind::Hyperbola, "hyperbolas"),
];

/// Samples in each knot span.
const SPAN_SAMPLES: u32 = 4;
/// Least cosine between the normals of two forms of one surface.
const SAME_SIDE: f64 = 0.5;
/// Step of a difference quotient, as a part of the parameter domain.
const NORMAL_STEP: f64 = 1e-3;
/// Largest relative rounding of a coordinate.
const ROUNDING: f64 = 1e-12;
/// Largest relative difference between two values of one parameter.
const SAME_PARAMETER: f64 = 1e-9;
/// The share of the range of an edge by which the travel of its pcurve can
/// differ. A pcurve that goes around once more, or not at all, differs by more.
const PATH_SLACK: f64 = 0.25;

type V3 = [f64; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn along(a: V3, direction: V3, by: f64) -> V3 {
    std::array::from_fn(|axis| a[axis] + direction[axis] * by)
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let size = length(a);
    (size.is_finite() && size > 0.0).then(|| a.map(|value| value / size))
}

/// The arrays of one instance of the schema.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Instance {
    pub(crate) name: &'static str,
    pub(crate) element: &'static str,
    pub(crate) carrier: &'static str,
    pub(crate) elements: Vec<u32>,
    pub(crate) origin: Vec<V3>,
    pub(crate) axis: Vec<V3>,
    pub(crate) reference: Vec<V3>,
    pub(crate) radius: Vec<f64>,
    pub(crate) second_radius: Vec<f64>,
    pub(crate) semi_angle: Vec<f64>,
}

impl Instance {
    pub(crate) fn property(&self, name: &str) -> String {
        format!("{NAMESPACE}:{}:{name}", self.name)
    }

    fn push(&mut self, element: usize, frame: &Frame, params: &[f64]) {
        // A B-rep with more elements has no arrays.
        let Ok(element) = u32::try_from(element) else {
            return;
        };
        self.elements.push(element);
        self.origin.push(frame.position);
        self.axis.push(frame.axis);
        if self.carrier != CurveKind::Line.token() {
            self.reference.push(frame.ref_direction);
        }
        let cone = self.carrier == SurfaceKind::Cone.token();
        self.radius.extend(params.first());
        let second = if cone {
            &mut self.semi_angle
        } else {
            &mut self.second_radius
        };
        second.extend(params.get(1));
    }
}

/// The instances for the analytic carriers of `brep`, whose NURBS form is
/// `converted`. The form has the faces and edges of `brep` first, and then the
/// edges that bound the parameter domain of a face with no loop. Each edge of
/// the form runs from its first vertex to its second.
pub(crate) fn instances(brep: &Brep, converted: &Brep) -> Vec<Instance> {
    let mut out: BTreeMap<(&str, usize), Instance> = BTreeMap::new();
    for (face, record) in brep.faces.iter().enumerate() {
        let (Catalog::Analytic, surface) = record.surface else {
            continue;
        };
        let Some(surface) = brep.analytic_surfaces.get(surface) else {
            continue;
        };
        let place = SURFACES.iter().position(|(kind, _)| *kind == surface.kind);
        if let Some(place) = place {
            let instance = out.entry((FACE, place)).or_insert_with(|| Instance {
                name: SURFACES[place].1,
                element: FACE,
                carrier: surface.kind.token(),
                ..Instance::default()
            });
            instance.push(face, &surface.frame, &surface.params);
        }
    }
    let mut curve = |edge: usize, curve: &AnalyticCurve, forward: bool| {
        let place = CURVES.iter().position(|(kind, _)| *kind == curve.kind);
        if let Some(place) = place {
            let mut frame = curve.frame.clone();
            if !forward {
                frame.axis = frame.axis.map(|value| -value);
            }
            let instance = out.entry((EDGE, place)).or_insert_with(|| Instance {
                name: CURVES[place].1,
                element: EDGE,
                carrier: curve.kind.token(),
                ..Instance::default()
            });
            instance.push(edge, &frame, &curve.params);
        }
    };
    for (edge, record) in brep.edges.iter().enumerate() {
        if let Some((Catalog::Analytic, index)) = record.curve {
            if let Some(exact) = brep.analytic_curves.get(index) {
                curve(edge, exact, record.same_sense);
            }
        }
    }
    for (edge, (exact, forward)) in domain_edges(brep, converted) {
        curve(edge, &exact, forward);
    }
    out.into_values().collect()
}

/// The exact carrier of each edge of `converted` that `brep` does not have,
/// and whether the edge runs with it.
fn domain_edges(brep: &Brep, converted: &Brep) -> BTreeMap<usize, (AnalyticCurve, bool)> {
    let mut out = BTreeMap::new();
    if converted.edges.len() == brep.edges.len() {
        return out;
    }
    for (face, record) in brep.faces.iter().enumerate() {
        let (Catalog::Analytic, surface) = record.surface else {
            continue;
        };
        let (Some(surface), Some(face)) = (
            brep.analytic_surfaces.get(surface),
            converted.faces.get(face),
        ) else {
            continue;
        };
        let uses = face
            .loops
            .iter()
            .filter_map(|loop_| converted.loops.get(*loop_))
            .flat_map(|loop_| &loop_.oriented_edges)
            .filter_map(|use_| converted.oriented_edges.get(*use_))
            .filter(|use_| use_.edge >= brep.edges.len());
        for use_ in uses {
            let pcurve = use_
                .pcurve
                .and_then(|(_, pcurve)| converted.nurbs_pcurves.get(pcurve));
            let ends =
                pcurve.and_then(|pcurve| Some([*pcurve.points.first()?, *pcurve.points.last()?]));
            let exact = ends.and_then(|ends| parameter_curve(surface, ends, converted.tolerance));
            if let Some((exact, forward)) = exact {
                out.entry(use_.edge)
                    .or_insert((exact, forward == use_.orientation));
            }
        }
    }
    out
}

/// The curve of `surface` along which one parameter is constant between two
/// parameter points, and whether the other parameter increases.
fn parameter_curve(
    surface: &AnalyticSurface,
    [start, end]: [[f64; 2]; 2],
    tolerance: f64,
) -> Option<(AnalyticCurve, bool)> {
    let frame = &surface.frame;
    let line = |from: V3, to: V3| {
        Some(AnalyticCurve {
            kind: CurveKind::Line,
            frame: Frame {
                position: from,
                axis: unit(sub(to, from))?,
                ref_direction: frame.ref_direction,
            },
            params: Vec::new(),
        })
    };
    let circle = |position: V3, axis: V3, ref_direction: V3, radius: f64| {
        (radius > tolerance).then_some(AnalyticCurve {
            kind: CurveKind::Circle,
            frame: Frame {
                position,
                axis,
                ref_direction,
            },
            params: vec![radius],
        })
    };
    let axis = if start[0] == end[0] {
        1
    } else if start[1] == end[1] {
        0
    } else {
        return None;
    };
    let forward = start[axis] < end[axis];
    let (sin, cos) = start[0].portable_sin_cos();
    let y_axis = cross(frame.axis, frame.ref_direction);
    let out = along(frame.ref_direction.map(|value| value * cos), y_axis, sin);
    let curve = match (surface.kind, axis) {
        (SurfaceKind::Plane, _) | (SurfaceKind::Cylinder | SurfaceKind::Cone, 1) => {
            let ends = if forward { [start, end] } else { [end, start] };
            line(point_on(surface, ends[0])?, point_on(surface, ends[1])?)?
        }
        (SurfaceKind::Sphere, 1) => circle(
            frame.position,
            cross(out, frame.axis),
            out,
            *surface.params.first()?,
        )?,
        (SurfaceKind::Torus, 1) => circle(
            along(frame.position, out, *surface.params.first()?),
            cross(out, frame.axis),
            out,
            *surface.params.get(1)?,
        )?,
        (SurfaceKind::Extrusion | SurfaceKind::Revolution, _) => return None,
        _ => {
            let point = sub(point_on(surface, [0.0, start[1]])?, frame.position);
            let height = dot(point, frame.axis);
            circle(
                along(frame.position, frame.axis, height),
                frame.axis,
                frame.ref_direction,
                dot(point, frame.ref_direction),
            )?
        }
    };
    Some((curve, forward))
}

/// The exact carriers that a prim states for its faces and edges, and the
/// number of the stated carriers that are not in these maps.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Carriers {
    pub(crate) faces: BTreeMap<usize, AnalyticSurface>,
    pub(crate) edges: BTreeMap<usize, AnalyticCurve>,
    pub(crate) unread: usize,
}

pub(crate) fn read(prim: &Prim<'_>, issues: &mut Issues) -> Carriers {
    let mut out = Carriers::default();
    for schema in prim.api_schemas() {
        if let Some(name) = schema.strip_prefix(API_PREFIX) {
            out.instance(prim, name, issues);
        }
    }
    out
}

impl Carriers {
    fn instance(&mut self, prim: &Prim<'_>, name: &str, issues: &mut Issues) {
        let property = |field: &str| format!("{NAMESPACE}:{name}:{field}");
        let element = token(prim, &property("elementType"), issues);
        let carrier = token(prim, &property("carrierType"), issues).unwrap_or_default();
        let elements = integers(prim, &property("elementIndices"), issues).unwrap_or_default();
        let mut vectors =
            |field: &str| vectors3(prim, &property(field), issues).unwrap_or_default();
        let (origin, axis) = (vectors("origin"), vectors("axis"));
        let reference = vectors("refDirection");
        let mut numbers =
            |field: &str| reals(prim, &property(field), 1, issues).unwrap_or_default();
        let (radius, second) = (numbers("radius"), numbers("secondaryRadius"));
        let semi_angle = numbers("semiAngle");
        let surface = SURFACES
            .iter()
            .map(|(kind, _)| *kind)
            .find(|kind| kind.token() == carrier);
        let curve = CURVES
            .iter()
            .map(|(kind, _)| *kind)
            .find(|kind| kind.token() == carrier);
        for (at, element_index) in elements.iter().enumerate() {
            let mut read = || {
                let element_index = index(*element_index)?;
                let frame = |line: bool| {
                    let axis = unit(*axis.get(at)?)?;
                    let ref_direction = if line {
                        axis
                    } else {
                        let stated = *reference.get(at)?;
                        unit(along(stated, axis, -dot(stated, axis)))?
                    };
                    let position = *origin.get(at)?;
                    position
                        .iter()
                        .all(|value| value.is_finite())
                        .then_some(Frame {
                            position,
                            axis,
                            ref_direction,
                        })
                };
                let size = |values: &[f64]| {
                    values
                        .get(at)
                        .copied()
                        .filter(|value| value.is_finite() && *value > 0.0)
                };
                match (element.as_deref()?, surface, curve) {
                    (FACE, Some(kind), _) => {
                        let params = match kind {
                            SurfaceKind::Plane => Vec::new(),
                            SurfaceKind::Cylinder | SurfaceKind::Sphere => vec![size(&radius)?],
                            SurfaceKind::Torus => vec![size(&radius)?, size(&second)?],
                            SurfaceKind::Cone => {
                                let angle = *semi_angle.get(at)?;
                                let radius = *radius.get(at)?;
                                if !(radius.is_finite()
                                    && radius >= 0.0
                                    && angle != 0.0
                                    && angle.abs() < FRAC_PI_2)
                                {
                                    return None;
                                }
                                vec![radius, angle]
                            }
                            SurfaceKind::Extrusion | SurfaceKind::Revolution => return None,
                        };
                        let surface = AnalyticSurface {
                            kind,
                            frame: frame(false)?,
                            params,
                            profile: None,
                        };
                        Some(self.faces.insert(element_index, surface).is_none())
                    }
                    (EDGE, _, Some(kind)) => {
                        let mut frame = frame(kind == CurveKind::Line)?;
                        let params = match kind {
                            CurveKind::Line => Vec::new(),
                            CurveKind::Circle | CurveKind::Parabola => vec![size(&radius)?],
                            CurveKind::Hyperbola => vec![size(&radius)?, size(&second)?],
                            CurveKind::Ellipse => {
                                let radii = [size(&radius)?, size(&second)?];
                                if radii[0] < radii[1] {
                                    frame.ref_direction = cross(frame.axis, frame.ref_direction);
                                    vec![radii[1], radii[0]]
                                } else {
                                    radii.to_vec()
                                }
                            }
                        };
                        let curve = AnalyticCurve {
                            kind,
                            frame,
                            params,
                        };
                        Some(self.edges.insert(element_index, curve).is_none())
                    }
                    _ => None,
                }
            };
            if read() != Some(true) {
                if let Some(next) = self.unread.checked_add(1) {
                    self.unread = next;
                }
            }
        }
    }

    /// Gives each face and edge of `brep` its exact carrier when the carrier
    /// agrees with the NURBS form, and returns the number that do not agree
    /// and the oriented edges whose pcurve has other parameters than the exact
    /// surface and was taken out. `faces` and `edges` are the array elements of
    /// the records of `brep`.
    pub(crate) fn apply(
        &self,
        brep: &mut Brep,
        faces: &[usize],
        edges: &[usize],
    ) -> (usize, Vec<usize>) {
        let mut refused = 0_usize;
        let mut untrimmed = Vec::new();
        let edge_set: std::collections::BTreeSet<usize> = edges.iter().copied().collect();
        let face_set: std::collections::BTreeSet<usize> = faces.iter().copied().collect();
        let missing_edges = self.edges.keys().filter(|k| !edge_set.contains(k)).count();
        let missing_faces = self.faces.keys().filter(|k| !face_set.contains(k)).count();
        if let Some(next) = refused.checked_add(missing_edges) {
            refused = next;
        }
        if let Some(next) = refused.checked_add(missing_faces) {
            refused = next;
        }
        for (record, element) in edges.iter().enumerate() {
            let Some(exact) = self.edges.get(element) else {
                continue;
            };
            let Some(edge) = brep.edges.get(record) else {
                continue;
            };
            let Some((Catalog::Nurbs, curve)) = edge.curve else {
                continue;
            };
            let Some(nurbs) = brep.nurbs_curves.get(curve) else {
                continue;
            };
            let Some(range) = exact_range(exact, nurbs, edge, brep.tolerance) else {
                if let Some(next) = refused.checked_add(1) {
                    refused = next;
                }
                continue;
            };
            let curve_id = brep.analytic_curves.len();
            brep.analytic_curves.push(exact.clone());
            let edge = &mut brep.edges[record];
            edge.curve = Some((Catalog::Analytic, curve_id));
            edge.range = range;
        }
        for (record, element) in faces.iter().enumerate() {
            let Some(exact) = self.faces.get(element) else {
                continue;
            };
            let Some((Catalog::Nurbs, surface)) = brep.faces.get(record).map(|face| face.surface)
            else {
                continue;
            };
            let Some(nurbs) = brep.nurbs_surfaces.get(surface) else {
                continue;
            };
            if same_surface(exact, nurbs, brep.tolerance) != Some(true) {
                if let Some(next) = refused.checked_add(1) {
                    refused = next;
                }
                continue;
            }
            let uses: Vec<usize> = brep.faces[record]
                .loops
                .iter()
                .filter_map(|loop_| brep.loops.get(*loop_))
                .flat_map(|loop_| loop_.oriented_edges.iter().copied())
                .collect();
            if !uses
                .iter()
                .all(|use_| traces(brep, exact, *use_) == Some(true))
            {
                for use_ in uses {
                    let oriented = brep.oriented_edges.get_mut(use_);
                    if oriented.is_some_and(|oriented| oriented.pcurve.take().is_some()) {
                        untrimmed.push(use_);
                    }
                }
            }
            let surface_id = brep.analytic_surfaces.len();
            brep.analytic_surfaces.push(exact.clone());
            brep.faces[record].surface = (Catalog::Analytic, surface_id);
        }
        (refused, untrimmed)
    }
}

/// `SPAN_SAMPLES` values in each knot span of `range`, and the end of the
/// range.
fn samples(knots: &[f64], range: [f64; 2]) -> Vec<f64> {
    let mut joints = vec![range[0]];
    joints.extend(
        knots
            .iter()
            .copied()
            .filter(|knot| range[0] < *knot && *knot < range[1]),
    );
    joints.push(range[1]);
    joints.dedup();
    let mut out = Vec::new();
    for pair in joints.windows(2) {
        for step in 0..SPAN_SAMPLES {
            out.push(pair[0] + (pair[1] - pair[0]) * f64::from(step) / f64::from(SPAN_SAMPLES));
        }
    }
    out.push(range[1]);
    out
}

/// Whether `gap` is within the tolerance and the rounding of `point`.
fn within(gap: f64, point: V3, tolerance: f64) -> bool {
    let size = point
        .iter()
        .fold(0.0_f64, |size, value| size.max(value.abs()));
    gap <= tolerance.max(ROUNDING * size)
}

/// The distance of `point` from `surface`, and the normal of the surface at
/// the nearest point, where it has one.
fn distance(surface: &AnalyticSurface, point: V3) -> Option<(f64, Option<V3>)> {
    let axis = surface.frame.axis;
    let from_origin = sub(point, surface.frame.position);
    let height = dot(from_origin, axis);
    let radial = along(from_origin, axis, -height);
    let out = length(radial);
    let param = |at: usize| surface.params.get(at).copied();
    Some(match surface.kind {
        SurfaceKind::Plane => (height.abs(), Some(axis)),
        SurfaceKind::Cylinder => ((out - param(0)?).abs(), unit(radial)),
        SurfaceKind::Sphere => ((length(from_origin) - param(0)?).abs(), unit(from_origin)),
        SurfaceKind::Cone => {
            let (sin, cos) = param(1)?.portable_sin_cos();
            let ring = param(0)? + height * sin / cos;
            let normal = unit(radial).map(|radial| {
                let side = if ring < 0.0 { -sin } else { sin };
                along(radial.map(|value| value * cos), axis, -side)
            });
            ((out - ring.abs()).abs() * cos, normal)
        }
        SurfaceKind::Torus => {
            let (major, minor) = (param(0)?, param(1)?);
            let radial = unit(radial).unwrap_or(surface.frame.ref_direction);
            let side = |side: f64| {
                let tube = sub(from_origin, radial.map(|value| value * major * side));
                let normal = unit(tube).map(|tube| tube.map(|value| value * side));
                ((length(tube) - minor).abs(), normal)
            };
            let (near, far) = (side(1.0), side(-1.0));
            if far.0 < near.0 {
                far
            } else {
                near
            }
        }
        SurfaceKind::Extrusion | SurfaceKind::Revolution => return None,
    })
}

/// Whether `nurbs` lies on `exact` with the same side as its normal side.
fn same_surface(
    exact: &AnalyticSurface,
    nurbs: &NurbsSurfaceRecord,
    tolerance: f64,
) -> Option<bool> {
    let [u, v] = surface_domain(nurbs)?;
    let mut sided = false;
    for u_at in samples(&nurbs.u_knots, u) {
        for v_at in samples(&nurbs.v_knots, v) {
            let point = surface_point(nurbs, [u_at, v_at])?;
            let (gap, normal) = distance(exact, point)?;
            if !within(gap, point, tolerance) {
                return Some(false);
            }
            let inside = |at: f64, range: [f64; 2]| range[0] < at && at < range[1];
            if !(inside(u_at, u) && inside(v_at, v)) {
                continue;
            }
            let step = |at: f64, range: [f64; 2]| {
                ((range[1] - range[0]) * NORMAL_STEP)
                    .min((at - range[0]) / 2.0)
                    .min((range[1] - at) / 2.0)
            };
            let (du, dv) = (step(u_at, u), step(v_at, v));
            let slope = |a: V3, b: V3| unit(sub(a, b));
            let across = slope(
                surface_point(nurbs, [u_at + du, v_at])?,
                surface_point(nurbs, [u_at - du, v_at])?,
            );
            let up = slope(
                surface_point(nurbs, [u_at, v_at + dv])?,
                surface_point(nurbs, [u_at, v_at - dv])?,
            );
            let stated = across
                .zip(up)
                .and_then(|(across, up)| unit(cross(across, up)));
            if let (Some(stated), Some(normal)) = (stated, normal) {
                if dot(stated, normal) < SAME_SIDE {
                    return Some(false);
                }
                sided = true;
            }
        }
    }
    Some(sided)
}

/// The point of `surface` at `(u, v)`.
fn point_on(surface: &AnalyticSurface, [u, v]: [f64; 2]) -> Option<V3> {
    let frame = &surface.frame;
    let y_axis = cross(frame.axis, frame.ref_direction);
    let place = |x: f64, y: f64, z: f64| {
        let base = along(frame.position, frame.ref_direction, x);
        along(along(base, y_axis, y), frame.axis, z)
    };
    let ring = |radius: f64, height: f64| {
        let (sin, cos) = u.portable_sin_cos();
        place(radius * cos, radius * sin, height)
    };
    let param = |at: usize| surface.params.get(at).copied();
    let (sin, cos) = v.portable_sin_cos();
    Some(match surface.kind {
        SurfaceKind::Plane => place(u, v, 0.0),
        SurfaceKind::Cylinder => ring(param(0)?, v),
        SurfaceKind::Cone => ring(param(0)? + v * param(1)?.portable_tan(), v),
        SurfaceKind::Sphere => ring(param(0)? * cos, param(0)? * sin),
        SurfaceKind::Torus => ring(param(0)? + param(1)? * cos, param(1)? * sin),
        SurfaceKind::Extrusion | SurfaceKind::Revolution => return None,
    })
}

/// The point of `curve` at `t`.
fn point_along(curve: &AnalyticCurve, t: f64) -> Option<V3> {
    let frame = &curve.frame;
    if curve.kind == CurveKind::Line {
        return Some(along(frame.position, frame.axis, t));
    }
    let first = *curve.params.first()?;
    let second = curve.params.get(1).copied().unwrap_or(first);
    let (x, y) = match curve.kind {
        CurveKind::Circle | CurveKind::Ellipse => {
            let (sin, cos) = t.portable_sin_cos();
            (first * cos, second * sin)
        }
        CurveKind::Parabola => (first * t * t, 2.0 * first * t),
        CurveKind::Hyperbola => (first * t.portable_cosh(), second * t.portable_sinh()),
        CurveKind::Line => return None,
    };
    let base = along(frame.position, frame.ref_direction, x);
    Some(along(base, cross(frame.axis, frame.ref_direction), y))
}

/// Whether the pcurve of oriented edge `oriented`, which is one on the NURBS
/// form of `surface`, runs along its edge on `surface` too. A pcurve does not
/// have the parameters of an exact edge.
fn traces(brep: &Brep, surface: &AnalyticSurface, oriented: usize) -> Option<bool> {
    let oriented = brep.oriented_edges.get(oriented)?;
    let edge = brep.edges.get(oriented.edge)?;
    let (Catalog::Nurbs, pcurve) = oriented.pcurve? else {
        return None;
    };
    let pcurve = brep.nurbs_pcurves.get(pcurve)?;
    let domain = [
        *pcurve.knots.get(pcurve.order.checked_sub(1)?)?,
        *pcurve.knots.get(pcurve.points.len())?,
    ];
    let mut ends = edge.range;
    if oriented.orientation != edge.same_sense {
        ends.reverse();
    }
    let on_surface = |t: f64| point_on(surface, evaluate(pcurve, t)?);
    let meets = |point: V3, place: V3| within(length(sub(point, place)), place, brep.tolerance);
    let curve = match edge.curve? {
        (Catalog::Analytic, curve) => brep.analytic_curves.get(curve)?,
        (Catalog::Nurbs, curve) => {
            let curve = brep.nurbs_curves.get(curve)?;
            for t in samples(&pcurve.knots, domain) {
                let part = (t - domain[0]) / (domain[1] - domain[0]);
                let place = evaluate(curve, ends[0] + (ends[1] - ends[0]) * part)?;
                if !meets(on_surface(t)?, place) {
                    return Some(false);
                }
            }
            return Some(true);
        }
    };
    for (t, end) in domain.into_iter().zip(ends) {
        if !meets(on_surface(t)?, point_along(curve, end)?) {
            return Some(false);
        }
    }
    let turns = matches!(curve.kind, CurveKind::Circle | CurveKind::Ellipse);
    let travel = ends[1] - ends[0];
    let mut last = ends[0];
    let mut done = 0.0;
    for t in samples(&pcurve.knots, domain) {
        let point = on_surface(t)?;
        let (parameter, place) = foot(curve, point)?;
        if !meets(point, place) {
            return Some(false);
        }
        let mut step = parameter - last;
        if turns {
            step -= (step / TAU).round() * TAU;
        }
        done += step;
        last = parameter;
    }
    Some((done - travel).abs() <= PATH_SLACK * travel.abs())
}

/// The parameter of the point of `curve` nearest `point`, and that point.
fn foot(curve: &AnalyticCurve, point: V3) -> Option<(f64, V3)> {
    let frame = &curve.frame;
    let from_origin = sub(point, frame.position);
    if curve.kind == CurveKind::Line {
        let t = dot(from_origin, frame.axis);
        return Some((t, along(frame.position, frame.axis, t)));
    }
    let y_axis = cross(frame.axis, frame.ref_direction);
    let x = dot(from_origin, frame.ref_direction);
    let y = dot(from_origin, y_axis);
    let first = *curve.params.first()?;
    let second = curve.params.get(1).copied().unwrap_or(first);
    let t = match curve.kind {
        CurveKind::Circle | CurveKind::Ellipse => (y / second).portable_atan2(x / first),
        CurveKind::Parabola => y / (2.0 * first),
        CurveKind::Hyperbola => (y / second).portable_asinh(),
        CurveKind::Line => return None,
    };
    Some((t, point_along(curve, t)?))
}

/// The range of `edge` on `exact`, when the NURBS curve lies on it and runs
/// in its direction.
fn exact_range(
    exact: &AnalyticCurve,
    nurbs: &NurbsCurveRecord<3>,
    edge: &EdgeRecord,
    tolerance: f64,
) -> Option<[f64; 2]> {
    if nurbs.collapsed(tolerance) {
        return None;
    }
    let turns = matches!(exact.kind, CurveKind::Circle | CurveKind::Ellipse);
    let mut start = None;
    let mut last = 0.0;
    let mut travel = 0.0;
    for t in samples(&nurbs.knots, edge.range) {
        let point = evaluate(nurbs, t)?;
        let (parameter, place) = foot(exact, point)?;
        if !within(length(sub(point, place)), point, tolerance) {
            return None;
        }
        if start.is_some() {
            let mut step: f64 = parameter - last;
            if turns && step.abs() > PI {
                step -= TAU.copysign(step);
            }
            if step < -SAME_PARAMETER * (1.0 + parameter.abs()) {
                return None;
            }
            travel += step;
        }
        start.get_or_insert(parameter);
        last = parameter;
    }
    let mut start = start?;
    if travel.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let near = |a: f64, b: f64| (a - b).abs() <= SAME_PARAMETER * (1.0 + a.abs());
    let offset = edge.range[0] - start;
    let turned = if turns {
        offset - (offset / TAU).round() * TAU
    } else {
        offset
    };
    if near(edge.range[1] - edge.range[0], travel)
        && turned.abs() <= SAME_PARAMETER * (1.0 + start.abs())
    {
        return Some(edge.range);
    }
    if turns {
        if near(TAU, travel) {
            travel = TAU;
        } else if travel > TAU {
            return None;
        }
        start = f64::rem_euclid(start, TAU);
        if near(TAU, start) {
            start = 0.0;
        }
    }
    Some([start, start + travel])
}

#[cfg(test)]
mod tests;
