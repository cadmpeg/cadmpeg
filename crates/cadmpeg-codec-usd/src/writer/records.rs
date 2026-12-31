// SPDX-License-Identifier: Apache-2.0
//! The B-rep records of an IR body.
//!
//! Each carrier maps to a record by a parameter map: an affine map of each
//! parameter, with a flag when the map reverses the surface normal. A face
//! whose surface has no record, and an edge whose curve has no record, are
//! counted and the B-rep is written with `brep:valid = false`.

use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::portable::Portable;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::eval::edge_range::{is_full_turn, whole_range};
use cadmpeg_ir::geometry::analytic::unsigned::UnsignedChart;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, FaceId, LoopId, ShellId, SurfaceId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FiniteVector3, UnitVector3};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Edge, FaceBoundary, LoopBoundary, LoopRing,
    PcurveUse, Sense,
};
use cadmpeg_ir::transform::Transform;

use cadmpeg_tessellate::{CoedgeTrace, DerivedPcurve, FaceBatch};

use super::brep::FaceMeshes;

use crate::brep::convert::{walk_periodic_step, MAX_ARC_SPANS};
use crate::brep::nurbs::Nurbs;
use crate::brep::patch::nesting;
use crate::brep::{
    AnalyticCurve, AnalyticPcurve, AnalyticSurface, Brep, Catalog, CurveKind, EdgeRecord,
    FaceRecord, Form, Frame, LoopRecord, NurbsCurveRecord, NurbsSurfaceRecord, OrientedEdgeRecord,
    PcurveKind, Reference, ShellRecord, SolidRecord, SurfaceKind,
};

const SIMILARITY_TOLERANCE: f64 = 1e-9;
const DOMAIN_ROUNDING: f64 = 1e-9;
const DEVIATION_MARGIN: f64 = 2.0;
const POLE_TOLERANCE: f64 = 1e-7;
const APEX_OFFSET: f64 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Affine1 {
    scale: f64,
    offset: f64,
}

impl Affine1 {
    const IDENTITY: Self = Self {
        scale: 1.0,
        offset: 0.0,
    };

    fn apply(self, value: f64) -> f64 {
        self.scale * value + self.offset
    }

    fn then(self, next: Self) -> Self {
        Self {
            scale: next.scale * self.scale,
            offset: next.scale * self.offset + next.offset,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Chart {
    u: Affine1,
    v: Affine1,
    normal_flipped: bool,
}

impl Chart {
    const IDENTITY: Self = Self {
        u: Affine1::IDENTITY,
        v: Affine1::IDENTITY,
        normal_flipped: false,
    };

    fn apply(self, [u, v]: [f64; 2]) -> [f64; 2] {
        [self.u.apply(u), self.v.apply(v)]
    }
}

impl From<UnsignedChart> for Chart {
    fn from(chart: UnsignedChart) -> Self {
        let [u, v] = [0, 1].map(|axis| Affine1 {
            scale: chart.sign()[axis],
            offset: chart.offset()[axis],
        });
        Self {
            u,
            v,
            normal_flipped: chart.reverses_normal(),
        }
    }
}

fn raw(vector: &Vector3) -> [f64; 3] {
    [vector.x, vector.y, vector.z]
}

fn point(point: Point3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn similarity(transform: &Transform) -> Option<f64> {
    transform
        .similarity(SIMILARITY_TOLERANCE)
        .filter(|similarity| !similarity.mirrored)
        .map(|similarity| similarity.scale.get())
}

fn transform_point(transform: &Transform, value: [f64; 3]) -> Option<[f64; 3]> {
    transform
        .apply_point(Point3::new(value[0], value[1], value[2]))
        .map(|point| [point.get().x, point.get().y, point.get().z])
}

fn transform_direction(transform: &Transform, value: [f64; 3]) -> Option<[f64; 3]> {
    let vector = transform.apply_vector(Vector3::new(value[0], value[1], value[2]))?;
    Some(raw(UnitVector3::normalized_nonzero(vector)?.as_raw()))
}

fn place_frame(transform: &Transform, frame: &Frame) -> Option<Frame> {
    Some(Frame {
        position: transform_point(transform, frame.position)?,
        axis: transform_direction(transform, frame.axis)?,
        ref_direction: transform_direction(transform, frame.ref_direction)?,
    })
}

enum CurveRecord {
    Analytic(AnalyticCurve),
    Nurbs(NurbsCurveRecord<3>),
}

enum SurfaceRecord {
    Analytic(AnalyticSurface),
    Nurbs(NurbsSurfaceRecord),
}

pub(super) fn positive_weight(weight: cadmpeg_ir::scalar::NonZeroReal) -> Option<f64> {
    let value = weight.get();
    (value > 0.0).then_some(value)
}

pub(super) fn positive_weights(weights: &[cadmpeg_ir::scalar::NonZeroReal]) -> Option<Vec<f64>> {
    weights.iter().copied().map(positive_weight).collect()
}

pub(super) fn nurbs_curve_record(nurbs: &NurbsCurve) -> Option<NurbsCurveRecord<3>> {
    let points: Vec<[f64; 3]> = nurbs
        .control_points()
        .into_iter()
        .map(|point_value| point(point_value.get()))
        .collect();
    let weights = match nurbs.weights() {
        Some(weights) => positive_weights(&weights)?,
        None => vec![1.0; points.len()],
    };
    Some(NurbsCurveRecord {
        order: usize::try_from(nurbs.degree()).ok()? + 1,
        points,
        weights,
        knots: nurbs.knots().as_slice().to_vec(),
        form: if nurbs.periodic() {
            Form::Periodic
        } else {
            Form::Open
        },
    })
}

fn nurbs_surface_record(nurbs: &NurbsSurface) -> Option<NurbsSurfaceRecord> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;
    let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
    let (points, lane) = match nurbs.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let points: Vec<_> = rows.iter().flatten().map(|p| point(p.get())).collect();
            let weights = vec![1.0; points.len()];
            (points, weights)
        }
        NurbsPoleGrid::Rational { rows } => {
            let mut points = Vec::with_capacity(u_count * v_count);
            let mut weights = Vec::with_capacity(u_count * v_count);
            for pole in rows.iter().flatten() {
                let weight = positive_weight(pole.weight)?;
                points.push(point(pole.point.get()));
                weights.push(weight);
            }
            (points, weights)
        }
    };
    let form = |periodic: bool| if periodic { Form::Periodic } else { Form::Open };
    Some(NurbsSurfaceRecord {
        u_order: usize::try_from(nurbs.u_degree()).ok()? + 1,
        v_order: usize::try_from(nurbs.v_degree()).ok()? + 1,
        u_count,
        v_count,
        u_form: form(nurbs.u_periodic()),
        v_form: form(nurbs.v_periodic()),
        points,
        weights: lane,
        u_knots: nurbs.u_knots().as_slice().to_vec(),
        v_knots: nurbs.v_knots().as_slice().to_vec(),
    })
}

fn solved_curve(geometry: &SolvedCurveGeometry) -> Option<(CurveRecord, Affine1)> {
    let frame = |origin: Point3, axis: &Vector3, reference: &Vector3| Frame {
        position: point(origin),
        axis: raw(axis),
        ref_direction: raw(reference),
    };
    let analytic = |kind, frame, params| {
        Some((
            CurveRecord::Analytic(AnalyticCurve {
                kind,
                frame,
                params,
            }),
            Affine1::IDENTITY,
        ))
    };
    match geometry {
        SolvedCurveGeometry::Line(line) => analytic(
            CurveKind::Line,
            Frame {
                position: point(line.origin().get()),
                axis: raw(line.direction().as_raw()),
                ref_direction: [0.0; 3],
            },
            Vec::new(),
        ),
        SolvedCurveGeometry::Circle(circle) => analytic(
            CurveKind::Circle,
            frame(
                circle.center().get(),
                circle.frame().axis().as_raw(),
                circle.frame().reference().as_raw(),
            ),
            vec![circle.radius().get()],
        ),
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let (major, minor) = (ellipse.major_radius().get(), ellipse.minor_radius().get());
            let axis = raw(ellipse.frame().axis().as_raw());
            let reference = raw(ellipse.frame().reference().as_raw());
            if major >= minor {
                return analytic(
                    CurveKind::Ellipse,
                    Frame {
                        position: point(ellipse.center().get()),
                        axis,
                        ref_direction: reference,
                    },
                    vec![major, minor],
                );
            }
            Some((
                CurveRecord::Analytic(AnalyticCurve {
                    kind: CurveKind::Ellipse,
                    frame: Frame {
                        position: point(ellipse.center().get()),
                        axis,
                        ref_direction: cross(axis, reference),
                    },
                    params: vec![minor, major],
                }),
                Affine1 {
                    scale: 1.0,
                    offset: -std::f64::consts::FRAC_PI_2,
                },
            ))
        }
        SolvedCurveGeometry::Parabola(parabola) => analytic(
            CurveKind::Parabola,
            frame(
                parabola.vertex().get(),
                parabola.frame().axis().as_raw(),
                parabola.frame().reference().as_raw(),
            ),
            vec![parabola.focal_distance().get()],
        ),
        SolvedCurveGeometry::Hyperbola(hyperbola) => analytic(
            CurveKind::Hyperbola,
            frame(
                hyperbola.center().get(),
                hyperbola.frame().axis().as_raw(),
                hyperbola.frame().reference().as_raw(),
            ),
            vec![
                hyperbola.major_radius().magnitude().get(),
                cadmpeg_ir::scalar::Length::from(hyperbola.minor_radius())
                    .magnitude()
                    .get(),
            ],
        ),
        SolvedCurveGeometry::Nurbs(nurbs) => Some((
            CurveRecord::Nurbs(nurbs_curve_record(nurbs)?),
            Affine1::IDENTITY,
        )),
        SolvedCurveGeometry::Transformed(placed) => {
            let (record, map) = solved_curve(placed.basis())?;
            let transform = placed.transform();
            match record {
                CurveRecord::Nurbs(mut nurbs) => {
                    for control in &mut nurbs.points {
                        *control = transform_point(transform, *control)?;
                    }
                    Some((CurveRecord::Nurbs(nurbs), map))
                }
                CurveRecord::Analytic(mut analytic) => {
                    let scale = similarity(transform)?;
                    let line = analytic.kind == CurveKind::Line;
                    analytic.frame = Frame {
                        position: transform_point(transform, analytic.frame.position)?,
                        axis: transform_direction(transform, analytic.frame.axis)?,
                        ref_direction: if line {
                            [0.0; 3]
                        } else {
                            transform_direction(transform, analytic.frame.ref_direction)?
                        },
                    };
                    for param in &mut analytic.params {
                        *param *= scale;
                    }
                    let map = if line {
                        map.then(Affine1 { scale, offset: 0.0 })
                    } else {
                        map
                    };
                    Some((CurveRecord::Analytic(analytic), map))
                }
            }
        }
        _ => None,
    }
}

pub(super) fn wire_nurbs(
    geometry: &SolvedCurveGeometry,
    range: [f64; 2],
) -> Option<(NurbsCurveRecord<3>, [f64; 2])> {
    let unplaced = geometry.unplaced();
    if let SolvedCurveGeometry::Nurbs(_) = unplaced {
        let (CurveRecord::Nurbs(curve), _) = solved_curve(geometry)? else {
            return None;
        };
        return (range[0] < range[1]).then_some((curve, range));
    }
    let sweep = range[1] - range[0];
    let turns = matches!(
        unplaced,
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)
    );
    if turns && sweep > std::f64::consts::TAU && !is_full_turn(sweep) {
        return None;
    }
    let curve = nurbs_curve_record(&geometry.to_nurbs(range, MAX_ARC_SPANS).ok()?)?;
    Some((curve, range))
}

pub(super) fn edge_reach(index: &ModelIndex<'_>, edge: &Edge, base: f64) -> f64 {
    [edge.start(), edge.end()]
        .into_iter()
        .flatten()
        .filter_map(|id| index.vertices(id.as_str(), StandardIndex))
        .filter_map(|vertex| vertex.tolerance)
        .fold(
            edge.tolerance
                .map_or(base, |tolerance| tolerance.get().max(base)),
            |reach, tolerance| reach.max(tolerance.get()),
        )
}

pub(super) fn part_record(
    geometry: &SolvedCurveGeometry,
    range: [f64; 2],
) -> Option<NurbsCurveRecord<3>> {
    let held = match geometry.unplaced() {
        SolvedCurveGeometry::Nurbs(_) => geometry
            .period()
            .map(IncreasingParameterInterval::endpoints)
            .is_none_or(|[low, high]| low <= range[0] && range[1] <= high),
        _ => solved_curve(geometry).is_some(),
    };
    if held {
        return None;
    }
    nurbs_curve_record(&geometry.to_nurbs(range, MAX_ARC_SPANS).ok()?)
}

fn curve_start(geometry: &SolvedCurveGeometry, range: [f64; 2]) -> Option<[f64; 3]> {
    let (curve, [start, _]) = match part_record(geometry, range) {
        Some(part) => (part, range),
        None => wire_nurbs(geometry, range)?,
    };
    crate::brep::convert::evaluate(&curve, start)
}

fn curve_record(geometry: &CurveGeometry) -> Option<(CurveRecord, Affine1)> {
    match geometry {
        CurveGeometry::Solved(solved) => solved_curve(solved),
        CurveGeometry::Procedural { cache, .. } => cache.as_ref().and_then(solved_curve),
    }
}

fn solved_surface(geometry: &SolvedSurfaceGeometry) -> Option<(SurfaceRecord, Chart)> {
    let analytic = |kind, position: Point3, axis: &Vector3, reference: &Vector3, params| {
        SurfaceRecord::Analytic(AnalyticSurface {
            kind,
            frame: Frame {
                position: point(position),
                axis: raw(axis),
                ref_direction: raw(reference),
            },
            params,
            profile: None,
        })
    };
    let (geometry, chart) = geometry.unsigned();
    let mut chart = chart.map_or(Chart::IDENTITY, Chart::from);
    match geometry.as_ref() {
        SolvedSurfaceGeometry::Plane(plane) => Some((
            analytic(
                SurfaceKind::Plane,
                plane.origin().get(),
                plane.frame().axis().as_raw(),
                plane.frame().reference().as_raw(),
                Vec::new(),
            ),
            Chart::IDENTITY,
        )),
        SolvedSurfaceGeometry::Cylinder(cylinder) => Some((
            analytic(
                SurfaceKind::Cylinder,
                cylinder.origin().get(),
                cylinder.frame().axis().as_raw(),
                cylinder.frame().reference().as_raw(),
                vec![cylinder.radius().get()],
            ),
            Chart::IDENTITY,
        )),
        SolvedSurfaceGeometry::Cone(cone) => {
            if cone.ratio().get() != 1.0 {
                return None;
            }
            let axis = raw(cone.frame().axis().as_raw());
            let reference = raw(cone.frame().reference().as_raw());
            let angle = cone.half_angle().get();
            let mut origin = point(cone.origin().get());
            let mut radius = cone.radius().get();
            if angle == 0.0 {
                return Some((
                    SurfaceRecord::Analytic(AnalyticSurface {
                        kind: SurfaceKind::Cylinder,
                        frame: Frame {
                            position: origin,
                            axis,
                            ref_direction: reference,
                        },
                        params: vec![radius],
                        profile: None,
                    }),
                    chart,
                ));
            }
            if angle >= std::f64::consts::FRAC_PI_2 {
                return None;
            }
            if radius <= 0.0 {
                origin = [0, 1, 2].map(|k| origin[k] + APEX_OFFSET * axis[k]);
                radius = APEX_OFFSET * angle.portable_tan();
                chart.v.offset -= APEX_OFFSET;
            }
            Some((
                SurfaceRecord::Analytic(AnalyticSurface {
                    kind: SurfaceKind::Cone,
                    frame: Frame {
                        position: origin,
                        axis,
                        ref_direction: reference,
                    },
                    params: vec![radius, angle],
                    profile: None,
                }),
                chart,
            ))
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let record = analytic(
                SurfaceKind::Sphere,
                sphere.center().get(),
                sphere.frame().axis().as_raw(),
                sphere.frame().reference().as_raw(),
                vec![sphere.radius().get()],
            );
            Some((record, chart))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let (major, minor) = (torus.major_radius().get(), torus.minor_radius().get());
            if major <= minor {
                return None;
            }
            let record = analytic(
                SurfaceKind::Torus,
                torus.center().get(),
                torus.frame().axis().as_raw(),
                torus.frame().reference().as_raw(),
                vec![major, minor],
            );
            Some((record, chart))
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => Some((
            SurfaceRecord::Nurbs(nurbs_surface_record(nurbs)?),
            Chart {
                normal_flipped: nurbs.normal_reversed(),
                ..Chart::IDENTITY
            },
        )),
        SolvedSurfaceGeometry::Transformed(placed) => {
            let (record, mut chart) = solved_surface(placed.basis())?;
            let transform = placed.transform();
            match record {
                SurfaceRecord::Nurbs(mut nurbs) => {
                    for control in &mut nurbs.points {
                        *control = transform_point(transform, *control)?;
                    }
                    let flipped = transform.orientation()? < 0.0;
                    Some((
                        SurfaceRecord::Nurbs(nurbs),
                        Chart {
                            normal_flipped: chart.normal_flipped != flipped,
                            ..chart
                        },
                    ))
                }
                SurfaceRecord::Analytic(mut analytic) => {
                    let scale = similarity(transform)?;
                    analytic.frame = place_frame(transform, &analytic.frame)?;
                    match analytic.kind {
                        SurfaceKind::Plane => {
                            chart.u = chart.u.then(Affine1 { scale, offset: 0.0 });
                            chart.v = chart.v.then(Affine1 { scale, offset: 0.0 });
                        }
                        SurfaceKind::Cylinder => {
                            analytic.params[0] *= scale;
                            chart.v = chart.v.then(Affine1 { scale, offset: 0.0 });
                        }
                        SurfaceKind::Cone => {
                            analytic.params[0] *= scale;
                            chart.v = chart.v.then(Affine1 { scale, offset: 0.0 });
                        }
                        SurfaceKind::Sphere => analytic.params[0] *= scale,
                        SurfaceKind::Torus => {
                            analytic.params[0] *= scale;
                            analytic.params[1] *= scale;
                        }
                        SurfaceKind::Extrusion | SurfaceKind::Revolution => return None,
                    }
                    Some((SurfaceRecord::Analytic(analytic), chart))
                }
            }
        }
        _ => None,
    }
}

struct Exporter<'t, 'ir> {
    index: &'t ModelIndex<'ir>,
    pending: FaceMeshes,
    meshes: FaceMeshes,
    brep: Brep,
    vertices: BTreeMap<VertexId, usize>,
    edges: BTreeMap<EdgeId, Option<usize>>,
    edge_ranges: BTreeMap<EdgeId, [f64; 2]>,
    curves: BTreeMap<CurveId, Option<(Reference, Affine1)>>,
    surfaces: BTreeMap<SurfaceId, Option<(Reference, Chart)>>,
    faces: Vec<FaceId>,
    unwritten: Unwritten,
    placed: bool,
    placed_skipped: bool,
    /// The limit that stopped the check of a pcurve. It ends the write.
    refusal: Option<cadmpeg_core::decode::ResourceLimit>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Unwritten {
    pub(super) faces: usize,
    pub(super) edges: usize,
    pub(super) pole_uses: usize,
    pub(super) outside_pcurve_ranges: usize,
    pub(super) unmeshed: Vec<String>,
    /// Faces that do not tell which of their loops is the outer one.
    pub(super) outer_loops: usize,
}

impl Unwritten {
    /// The range of a use. `None`, for the whole pcurve, where none is stated
    /// or the stated one lies outside the domain, which is counted.
    fn range(&mut self, range: UseRange) -> Option<[f64; 2]> {
        match range {
            UseRange::Range(range) => Some(range),
            UseRange::OutsideDomain => {
                self.outside_pcurve_ranges += 1;
                None
            }
            UseRange::Missing => None,
        }
    }
}

pub(super) struct Exported {
    pub(super) brep: Brep,
    pub(super) faces: Vec<FaceId>,
    pub(super) edges: Vec<(EdgeId, usize)>,
    pub(super) vertices: Vec<(VertexId, usize)>,
    pub(super) unwritten: Unwritten,
    pub(super) meshes: FaceMeshes,
    pub(super) placed_skipped: bool,
}

impl<'t, 'ir> Exporter<'t, 'ir> {
    fn new(index: &'t ModelIndex<'ir>) -> Self {
        Self {
            index,
            pending: FaceMeshes::new(),
            meshes: FaceMeshes::new(),
            brep: Brep {
                tolerance: index.ir().tolerances.linear.get(),
                angle_scale: 1.0,
                valid: true,
                ..Brep::default()
            },
            vertices: BTreeMap::new(),
            edges: BTreeMap::new(),
            edge_ranges: BTreeMap::new(),
            curves: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            faces: Vec::new(),
            unwritten: Unwritten::default(),
            placed: false,
            placed_skipped: false,
            refusal: None,
        }
    }

    fn add_curve(&mut self, record: CurveRecord) -> Reference {
        match record {
            CurveRecord::Analytic(curve) => {
                self.brep.analytic_curves.push(curve);
                (Catalog::Analytic, self.brep.analytic_curves.len() - 1)
            }
            CurveRecord::Nurbs(curve) => {
                self.brep.nurbs_curves.push(curve);
                (Catalog::Nurbs, self.brep.nurbs_curves.len() - 1)
            }
        }
    }

    fn curve(&mut self, id: &CurveId) -> Option<(Reference, Affine1)> {
        if let Some(found) = self.curves.get(id) {
            return *found;
        }
        let record = self
            .index
            .curves(id.as_str(), StandardIndex)
            .and_then(|curve| curve_record(&curve.geometry));
        let out = record.map(|(record, map)| (self.add_curve(record), map));
        self.curves.insert(id.clone(), out);
        out
    }

    fn surface(&mut self, id: &SurfaceId) -> Option<(Reference, Chart)> {
        if let Some(found) = self.surfaces.get(id) {
            return *found;
        }
        let surface = self.index.surfaces(id.as_str(), StandardIndex);
        let record = match surface.map(|surface| &surface.geometry) {
            Some(SurfaceGeometry::Solved(solved)) => solved_surface(solved),
            Some(SurfaceGeometry::Procedural {
                construction,
                cache,
            }) => {
                let shaped = cache
                    .as_ref()
                    .is_some_and(|cache| !matches!(cache, SolvedSurfaceGeometry::Unknown { .. }));
                self.procedural_surface(construction.as_str(), shaped)
                    .or_else(|| cache.as_ref().and_then(solved_surface))
            }
            None => None,
        };
        let out = record.map(|(record, chart)| {
            let reference = match record {
                SurfaceRecord::Analytic(surface) => {
                    self.brep.analytic_surfaces.push(surface);
                    (Catalog::Analytic, self.brep.analytic_surfaces.len() - 1)
                }
                SurfaceRecord::Nurbs(surface) => {
                    self.brep.nurbs_surfaces.push(surface);
                    (Catalog::Nurbs, self.brep.nurbs_surfaces.len() - 1)
                }
            };
            (reference, chart)
        });
        self.surfaces.insert(id.clone(), out);
        out
    }

    fn procedural_surface(
        &mut self,
        construction: &str,
        shaped: bool,
    ) -> Option<(SurfaceRecord, Chart)> {
        let procedural = self
            .index
            .procedural_surfaces(construction, StandardIndex)?;
        match procedural.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => {
                self.extrusion(sweep.directrix(), sweep.direction().get())
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion)
                if !shaped
                    && extrusion.parameter_interval().is_none()
                    && extrusion.revision_form().is_none() =>
            {
                self.extrusion(extrusion.directrix(), extrusion.direction().get())
            }
            ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
                let (profile, map) = self.curve(revolution.directrix())?;
                let axis = revolution.axis_direction();
                Some((
                    SurfaceRecord::Analytic(AnalyticSurface {
                        kind: SurfaceKind::Revolution,
                        frame: Frame {
                            position: point(revolution.axis_origin().get()),
                            axis: raw(axis.as_raw()),
                            ref_direction: raw(axis.derived_reference().as_raw()),
                        },
                        params: Vec::new(),
                        profile: Some(profile),
                    }),
                    Chart {
                        u: Affine1::IDENTITY,
                        v: map,
                        normal_flipped: map.scale < 0.0,
                    },
                ))
            }
            _ => None,
        }
    }

    fn extrusion(
        &mut self,
        directrix: &CurveId,
        direction: Vector3,
    ) -> Option<(SurfaceRecord, Chart)> {
        let (profile, map) = self.curve(directrix)?;
        let axis = UnitVector3::normalized_nonzero(FiniteVector3::new(direction)?)?;
        let direction = raw(&direction);
        let length = dot(direction, direction).sqrt();
        Some((
            SurfaceRecord::Analytic(AnalyticSurface {
                kind: SurfaceKind::Extrusion,
                frame: Frame {
                    position: [0.0; 3],
                    axis: raw(axis.as_raw()),
                    ref_direction: raw(axis.derived_reference().as_raw()),
                },
                params: Vec::new(),
                profile: Some(profile),
            }),
            Chart {
                u: map,
                v: Affine1 {
                    scale: length,
                    offset: 0.0,
                },
                normal_flipped: map.scale < 0.0,
            },
        ))
    }

    fn vertex(&mut self, id: &VertexId) -> Option<usize> {
        if let Some(index) = self.vertices.get(id) {
            return Some(*index);
        }
        let vertex = self.index.vertices(id.as_str(), StandardIndex)?;
        let position = self
            .index
            .points(vertex.point.as_str(), StandardIndex)?
            .position()
            .get();
        self.brep.vertices.push(point(position));
        let index = self.brep.vertices.len() - 1;
        self.vertices.insert(id.clone(), index);
        Some(index)
    }

    fn edge(&mut self, id: &EdgeId) -> Option<usize> {
        if let Some(index) = self.edges.get(id) {
            return *index;
        }
        let edge = self.index.edges(id.as_str(), StandardIndex)?;
        let carrier = edge
            .curve()
            .and_then(|curve| self.index.curves(curve.as_str(), StandardIndex));
        let range = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::finite_components)
            .map(|range| [range[0].get(), range[1].get()]);
        let whole = carrier
            .filter(|_| edge.start() == edge.end())
            .and_then(|curve| whole_range(self.index, curve));
        let stated = range.or(whole);
        let vertices = match &edge.ends {
            Some(ends) => [self.vertex(&ends.start)?, self.vertex(&ends.end)?],
            None => {
                let start = carrier
                    .and_then(|curve| curve.geometry.solved())
                    .zip(stated)
                    .and_then(|(geometry, range)| curve_start(geometry, range));
                let Some(start) = start else {
                    self.unwritten.edges += 1;
                    self.brep.valid = false;
                    self.edges.insert(id.clone(), None);
                    return None;
                };
                self.brep.vertices.push(start);
                [self.brep.vertices.len() - 1; 2]
            }
        };
        let point_edge = self.point_edge(edge, vertices);
        let curve = carrier.filter(|_| !point_edge).and_then(|curve| {
            let part = curve.geometry.solved().zip(stated);
            match part.and_then(|(geometry, range)| part_record(geometry, range)) {
                Some(part) => Some((self.add_curve(CurveRecord::Nurbs(part)), Affine1::IDENTITY)),
                None => self.curve(&curve.id),
            }
        });
        let ends = curve.and_then(|(reference, map)| {
            let ends = match stated {
                Some(range) => range.map(|value| map.apply(value)),
                None => self.nearest_ends(reference, vertices, self.point_reach(edge))?,
            };
            (ends[0] != ends[1]).then_some((reference, map, ends))
        });
        if let Some((_, map, ends)) = ends {
            let to_ir = |value: f64| (value - map.offset) / map.scale;
            self.edge_ranges
                .insert(id.clone(), [to_ir(ends[0]), to_ir(ends[1])]);
        }
        if let (true, Some(range)) = (point_edge, range) {
            self.edge_ranges.insert(id.clone(), range);
        }
        let record = match ends {
            Some((reference, _, ends)) => EdgeRecord {
                vertices,
                curve: Some(reference),
                range: [ends[0].min(ends[1]), ends[0].max(ends[1])],
                same_sense: ends[0] < ends[1],
                tolerance: None,
            },
            None => {
                if edge.curve().is_some() && !point_edge {
                    self.unwritten.edges += 1;
                    self.brep.valid = false;
                }
                EdgeRecord {
                    vertices,
                    curve: None,
                    range: [0.0, 0.0],
                    same_sense: true,
                    tolerance: None,
                }
            }
        };
        let tolerance = edge
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get)
            .filter(|tolerance| *tolerance > self.brep.tolerance);
        self.brep.edges.push(EdgeRecord {
            tolerance,
            ..record
        });
        let index = self.brep.edges.len() - 1;
        self.edges.insert(id.clone(), Some(index));
        Some(index)
    }

    fn apex(&mut self, ring: &LoopRing, surface: Reference) -> Option<usize> {
        let ([coedge_id], []) = (ring.coedges(), ring.vertex_uses()) else {
            return None;
        };
        let coedge = self.index.coedges(coedge_id.as_str(), StandardIndex)?;
        if !coedge.pcurves.is_empty() {
            return None;
        }
        let edge = self.index.edges(coedge.edge.as_str(), StandardIndex)?;
        let vertices = [self.vertex(edge.start()?)?, self.vertex(edge.end()?)?];
        if !self.point_edge(edge, vertices) {
            return None;
        }
        let (Catalog::Analytic, index) = surface else {
            return None;
        };
        let vertex = *self.brep.vertices.get(vertices[0])?;
        let reach = self.vertex_reach(edge);
        let at_singular_point = singular_points(self.brep.analytic_surfaces.get(index)?)
            .into_iter()
            .any(|point| {
                let gap = [0, 1, 2].map(|axis| point[axis] - vertex[axis]);
                dot(gap, gap).sqrt() <= reach
            });
        (at_singular_point && self.index.edge_has_one_use(coedge.edge.as_str()))
            .then_some(vertices[0])
    }

    fn vertex_reach(&self, edge: &Edge) -> f64 {
        edge.start()
            .and_then(|start| self.index.vertices(start.as_str(), StandardIndex))
            .and_then(|start| start.tolerance)
            .map_or(self.brep.tolerance, |tolerance| {
                tolerance.get().max(self.brep.tolerance)
            })
    }

    fn point_reach(&self, edge: &Edge) -> f64 {
        edge_reach(self.index, edge, self.brep.tolerance)
    }

    fn point_edge(&self, edge: &Edge, vertices: [usize; 2]) -> bool {
        let Some(single) = edge
            .curve()
            .and_then(|curve| self.index.curves(curve.as_str(), StandardIndex))
            .and_then(|curve| curve.geometry.solved()?.single_point())
        else {
            return false;
        };
        let Some(vertex) = self.brep.vertices.get(vertices[0]) else {
            return false;
        };
        let reach = self.point_reach(edge);
        let offset = [0, 1, 2].map(|axis| point(single)[axis] - vertex[axis]);
        vertices[0] == vertices[1] && dot(offset, offset).sqrt() <= reach
    }

    fn nearest_ends(
        &self,
        reference: Reference,
        vertices: [usize; 2],
        reach: f64,
    ) -> Option<[f64; 2]> {
        let (Catalog::Nurbs, index) = reference else {
            return None;
        };
        let record = self.brep.nurbs_curves.get(index)?;
        let curve = Nurbs::from_record(record)?;
        let [low, high] = curve.domain()?;
        let (start, start_sq) = curve.nearest_with_distance(self.brep.vertices[vertices[0]])?;
        let (mut end, end_sq) = curve.nearest_with_distance(self.brep.vertices[vertices[1]])?;
        if start_sq.sqrt() > reach || end_sq.sqrt() > reach {
            return None;
        }
        if record.form == Form::Periodic && end <= start {
            end += high - low;
        }
        Some([start, end])
    }

    /// The oriented edge of pole `pole` (spec §17.2): a use of an edge whose
    /// ends are the pole vertex and whose curve stays there, with the
    /// collapsed side of the face domain as its trim curve. A pole with no
    /// trim curve, such as one with no pcurve or a line pcurve with no range,
    /// has none and pushes no record.
    fn pole_edgeuse(&mut self, pole: &AnchoredVertexUse, chart: Chart) -> Option<usize> {
        let [use_] = pole.pcurves.as_slice() else {
            return None;
        };
        let pcurve = self.index.pcurves(use_.pcurve.as_str(), StandardIndex)?;
        if matches!(pcurve.geometry, PcurveGeometry::Transformed(_)) && !self.placed {
            self.placed_skipped = true;
            return None;
        }
        let range = self
            .unwritten
            .range(use_range(use_, pcurve, Sense::Forward, None));
        let curve = pcurve_nurbs(&pcurve.geometry, range)?.map(|point| chart.apply(point));
        let vertex = self.vertex(&pole.vertex)?;
        let position = *self.brep.vertices.get(vertex)?;
        self.brep.nurbs_pcurves.push(NurbsCurveRecord {
            order: curve.degree + 1,
            points: curve.points,
            weights: curve.weights,
            knots: curve.knots,
            form: Form::Open,
        });
        let pcurve = (Catalog::Nurbs, self.brep.nurbs_pcurves.len() - 1);
        self.brep.nurbs_curves.push(NurbsCurveRecord {
            order: 2,
            points: vec![position, position],
            weights: vec![1.0, 1.0],
            knots: vec![0.0, 0.0, 1.0, 1.0],
            form: Form::Open,
        });
        self.brep.edges.push(EdgeRecord {
            vertices: [vertex, vertex],
            curve: Some((Catalog::Nurbs, self.brep.nurbs_curves.len() - 1)),
            range: [0.0, 1.0],
            same_sense: true,
            tolerance: None,
        });
        self.brep.oriented_edges.push(OrientedEdgeRecord {
            edge: self.brep.edges.len() - 1,
            orientation: true,
            pcurve: Some(pcurve),
        });
        Some(self.brep.oriented_edges.len() - 1)
    }

    fn pcurve_meets_ends(
        &self,
        surface_id: &SurfaceId,
        coedge: &Coedge,
        pcurve: &Pcurve,
        curve: &Nurbs<2>,
    ) -> Result<Option<bool>, cadmpeg_core::decode::ResourceLimit> {
        let (Some(edge), Some(surface), Some([lo, hi])) = (
            self.index.edges(coedge.edge.as_str(), StandardIndex),
            self.index.surfaces(surface_id.as_str(), StandardIndex),
            curve.domain(),
        ) else {
            return Ok(Some(false));
        };
        let (Some(ends), Some(solved_surface), Some(first), Some(last)) = (
            &edge.ends,
            surface.geometry.solved(),
            curve.point_at(lo),
            curve.point_at(hi),
        ) else {
            return Ok(Some(false));
        };
        let point = |uv: [f64; 2]| -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
            Ok(
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    solved_surface,
                    uv[0],
                    uv[1],
                ))?
                .map(cadmpeg_ir::scalar::FinitePoint3::get),
            )
        };
        let vertex = |id: &VertexId| {
            let v = self.index.vertices(id.as_str(), StandardIndex)?;
            let p = self.index.points(v.point.as_str(), StandardIndex)?;
            Some((
                p.position().get(),
                v.tolerance
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get),
            ))
        };
        let (Some(p0), Some(p1), Some((v0, t0)), Some((v1, t1))) = (
            point(first)?,
            point(last)?,
            vertex(&ends.start),
            vertex(&ends.end),
        ) else {
            return Ok(Some(false));
        };
        let allowance = self
            .brep
            .tolerance
            .max(
                edge.tolerance
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get),
            )
            .max(t0)
            .max(t1)
            .max(
                pcurve
                    .fit_tolerance()
                    .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            );
        let expected = match coedge.sense {
            Sense::Forward => [v0, v1],
            Sense::Reversed => [v1, v0],
        };
        let misses = cadmpeg_ir::eval::end_order::EndMisses::new([p0, p1], expected);
        if misses.along <= allowance {
            Ok(Some(false))
        } else if misses.against <= allowance {
            Ok(Some(true))
        } else {
            Ok(None)
        }
    }

    fn pcurve(
        &mut self,
        surface_id: &SurfaceId,
        coedge: &Coedge,
        chart: Chart,
        planar: bool,
    ) -> Result<Option<Reference>, cadmpeg_core::decode::ResourceLimit> {
        let [use_] = coedge.pcurves.as_slice() else {
            return Ok(None);
        };
        let Some(pcurve) = self.index.pcurves(use_.pcurve.as_str(), StandardIndex) else {
            return Ok(None);
        };
        let edge_range = self.edge_ranges.get(&coedge.edge).copied();
        let stated = pcurve.directed_range_of(use_, coedge.sense);
        let range = self
            .unwritten
            .range(use_range(use_, pcurve, coedge.sense, edge_range));
        if matches!(pcurve.geometry, PcurveGeometry::Transformed(_)) && (planar || !self.placed) {
            self.placed_skipped |= !planar;
            return Ok(None);
        }
        if planar {
            if let Some(axes) = pcurve.geometry.harmonic_axes() {
                let range = range.unwrap_or([0.0, std::f64::consts::TAU]);
                if let Some(analytic) = analytic_pcurve(axes, range) {
                    self.brep.analytic_pcurves.push(analytic);
                    return Ok(Some((
                        Catalog::Analytic,
                        self.brep.analytic_pcurves.len() - 1,
                    )));
                }
            }
        }
        let Some(curve) = pcurve_nurbs(&pcurve.geometry, range) else {
            return Ok(None);
        };
        let curve = if stated.is_none() && bounded_domain(&pcurve.geometry).is_some() {
            match self.pcurve_meets_ends(surface_id, coedge, pcurve, &curve)? {
                Some(false) => curve,
                Some(true) => match curve.reversed() {
                    Some(reversed) => reversed,
                    None => return Ok(None),
                },
                None => {
                    self.unwritten.outside_pcurve_ranges += 1;
                    return Ok(None);
                }
            }
        } else {
            curve
        };
        let mapped = curve.map(|point| chart.apply(point));
        self.brep.nurbs_pcurves.push(NurbsCurveRecord {
            order: mapped.degree + 1,
            points: mapped.points,
            weights: mapped.weights,
            knots: mapped.knots,
            form: Form::Open,
        });
        Ok(Some((Catalog::Nurbs, self.brep.nurbs_pcurves.len() - 1)))
    }

    fn planar(&self, surface: Reference) -> bool {
        matches!(surface, (Catalog::Analytic, index)
            if self.brep.analytic_surfaces[index].kind == SurfaceKind::Plane)
    }

    fn derived_use(&mut self, face_id: &FaceId) -> Option<DerivedUse> {
        let face = self.index.faces(face_id.as_str(), StandardIndex)?;
        let of_plane = has_unordered_loops(face).then_some(DerivedUse::Guide);
        let carrier = self.index.surfaces(face.surface.as_str(), StandardIndex)?;
        if let SurfaceGeometry::Solved(solved) = &carrier.geometry {
            match solved {
                SolvedSurfaceGeometry::Plane(_) => return of_plane,
                SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Sphere(_) => {
                    return Some(DerivedUse::Guide);
                }
                SolvedSurfaceGeometry::Cone(cone) => {
                    return (cone.ratio().get() == 1.0
                        && cone.principal_half_angle().abs() < std::f64::consts::FRAC_PI_2)
                        .then_some(DerivedUse::Guide);
                }
                SolvedSurfaceGeometry::Torus(torus) => {
                    return (torus.major_radius().get() > torus.minor_radius().get().abs())
                        .then_some(DerivedUse::Guide);
                }
                SolvedSurfaceGeometry::Nurbs(nurbs) => {
                    if let cadmpeg_ir::geometry::nurbs::NurbsPoleGrid::Rational { rows } =
                        nurbs.pole_grid()
                    {
                        if rows.iter().flatten().any(|pole| pole.weight.get() <= 0.0) {
                            return None;
                        }
                    }
                    return Some(DerivedUse::Trim);
                }
                _ => {}
            }
        }
        let (surface, _) = self.surface(&face.surface)?;
        match surface {
            _ if self.planar(surface) => of_plane,
            (Catalog::Analytic, index)
                if matches!(
                    self.brep.analytic_surfaces[index].kind,
                    SurfaceKind::Cylinder
                        | SurfaceKind::Cone
                        | SurfaceKind::Sphere
                        | SurfaceKind::Torus
                ) =>
            {
                Some(DerivedUse::Guide)
            }
            _ => Some(DerivedUse::Trim),
        }
    }

    fn face(&mut self, face_id: &FaceId) {
        let Some(face) = self.index.faces(face_id.as_str(), StandardIndex) else {
            return;
        };
        let Some((surface, chart)) = self.surface(&face.surface) else {
            self.unwritten.faces += 1;
            self.brep.valid = false;
            return;
        };
        let planar = self.planar(surface);
        let tessellated = self
            .pending
            .remove(face_id)
            .or_else(|| self.meshes.get(face_id).cloned());
        if let Some(Err(refusal)) = &tessellated {
            self.unwritten
                .unmeshed
                .push(format!("{face_id}: {refusal}"));
        }
        let mesh = tessellated.as_ref().and_then(|result| result.as_ref().ok());
        let mut traces = BTreeMap::new();
        if let Some(mesh) = mesh {
            for t in &mesh.coedges {
                traces.entry(&t.coedge).or_insert(t);
            }
        }
        let mut loop_ids: Vec<_> = face.loops.boundary().into_iter().flatten().collect();
        if has_unordered_loops(face) {
            let periods = self.record_periods(surface);
            match self.outer_loop(&loop_ids, &traces, chart, periods) {
                Some(outer) => loop_ids[..=outer].rotate_right(1),
                None if periods == [None; 2] => self.unwritten.outer_loops += 1,
                None => {}
            }
        }
        let mut loops = Vec::new();
        for loop_id in loop_ids {
            let Some(loop_) = self.index.loops(loop_id.as_str(), StandardIndex) else {
                continue;
            };
            // The first loop of a face is its outer loop (spec §17.2).
            let apex = match &loop_.boundary {
                LoopBoundary::Ring(ring) if !loops.is_empty() => self.apex(ring, surface),
                LoopBoundary::Ring(_) | LoopBoundary::Vertex { .. } => None,
            };
            match &loop_.boundary {
                LoopBoundary::Vertex { vertex, .. } => {
                    let vertex = self.vertex(vertex);
                    self.brep.loops.push(LoopRecord {
                        oriented_edges: Vec::new(),
                        vertex,
                        poles: Vec::new(),
                    });
                }
                LoopBoundary::Ring(_) if apex.is_some() => {
                    self.brep.loops.push(LoopRecord {
                        oriented_edges: Vec::new(),
                        vertex: apex,
                        poles: Vec::new(),
                    });
                }
                LoopBoundary::Ring(ring) => {
                    let mut oriented = Vec::new();
                    for coedge_id in ring.coedges() {
                        let Some(coedge) = self.index.coedges(coedge_id.as_str(), StandardIndex)
                        else {
                            continue;
                        };
                        let Some(edge) = self.edge(&coedge.edge) else {
                            continue;
                        };
                        let trace = traces.get(coedge_id).copied().filter(|_| !planar);
                        let trusted = trace.is_none_or(|trace| trace.from_pcurve);
                        let pcurve = if trusted {
                            match self.pcurve(&face.surface, coedge, chart, planar) {
                                Ok(pcurve) => pcurve,
                                Err(limit) => {
                                    self.refusal.get_or_insert(limit);
                                    None
                                }
                            }
                        } else {
                            None
                        }
                        .or_else(|| self.derived_pcurve(trace?, chart));
                        self.brep.oriented_edges.push(OrientedEdgeRecord {
                            edge,
                            orientation: coedge.sense == Sense::Forward,
                            pcurve,
                        });
                        oriented.push(self.brep.oriented_edges.len() - 1);
                        for pole in ring
                            .vertex_uses()
                            .iter()
                            .filter(|pole| &pole.after == coedge_id)
                        {
                            match self.pole_edgeuse(pole, chart) {
                                Some(edgeuse) => oriented.push(edgeuse),
                                None => self.unwritten.pole_uses += 1,
                            }
                        }
                    }
                    self.join_pcurves(&mut oriented, surface);
                    self.brep.loops.push(LoopRecord {
                        oriented_edges: oriented,
                        vertex: None,
                        poles: Vec::new(),
                    });
                }
            }
            loops.push(self.brep.loops.len() - 1);
        }
        let Ok(id) = i64::try_from(self.brep.faces.len()) else {
            self.unwritten.faces += 1;
            self.brep.valid = false;
            return;
        };
        self.brep.faces.push(FaceRecord {
            loops,
            surface,
            same_sense: (face.sense == Sense::Forward) != chart.normal_flipped,
            id,
        });
        self.faces.push(face_id.clone());
        if let Some(tessellated) = tessellated {
            self.meshes.insert(face_id.clone(), tessellated);
        }
    }

    /// The position of the outer loop among `loop_ids`: a loop that goes
    /// around a period of the surface, else the one loop that no other loop
    /// holds.
    fn outer_loop(
        &self,
        loop_ids: &[&LoopId],
        traces: &BTreeMap<&CoedgeId, &CoedgeTrace>,
        chart: Chart,
        periods: [Option<f64>; 2],
    ) -> Option<usize> {
        let mut positions = Vec::new();
        let mut polygons = Vec::new();
        for (position, id) in loop_ids.iter().enumerate() {
            let loop_ = self.index.loops(id.as_str(), StandardIndex)?;
            let LoopBoundary::Ring(ring) = &loop_.boundary else {
                continue;
            };
            let mut polygon: Vec<[f64; 2]> = Vec::new();
            for coedge in ring.coedges() {
                polygon.extend(traces.get(coedge)?.uv.iter().map(|uv| chart.apply(*uv)));
            }
            let (first, last) = (polygon.first()?, polygon.last()?);
            let goes_around = (0..2).any(|axis| {
                periods[axis].is_some_and(|period| (last[axis] - first[axis]).abs() > period / 2.0)
            });
            if goes_around {
                return Some(position);
            }
            positions.push(position);
            polygons.push(polygon);
        }
        let outer = nesting(&polygons, periods).ok()?.outermost()?;
        positions.get(outer).copied()
    }

    fn record_periods(&self, surface: Reference) -> [Option<f64>; 2] {
        let turn = Some(std::f64::consts::TAU);
        match surface {
            (Catalog::Analytic, index) => match self.brep.analytic_surfaces[index].kind {
                SurfaceKind::Cylinder
                | SurfaceKind::Cone
                | SurfaceKind::Sphere
                | SurfaceKind::Revolution => [turn, None],
                SurfaceKind::Torus => [turn, turn],
                SurfaceKind::Plane | SurfaceKind::Extrusion => [None, None],
            },
            (Catalog::Nurbs, index) => {
                let record = &self.brep.nurbs_surfaces[index];
                let period = |form: Form, knots: &[f64], order: usize, count: usize| {
                    (form != Form::Open)
                        .then(|| Some(knots.get(count)? - knots.get(order - 1)?))
                        .flatten()
                };
                [
                    period(
                        record.u_form,
                        &record.u_knots,
                        record.u_order,
                        record.u_count,
                    ),
                    period(
                        record.v_form,
                        &record.v_knots,
                        record.v_order,
                        record.v_count,
                    ),
                ]
            }
        }
    }

    fn at_pole(&self, surface: Reference, uv: [f64; 2]) -> bool {
        let (Catalog::Analytic, index) = surface else {
            return false;
        };
        let record = &self.brep.analytic_surfaces[index];
        match record.kind {
            SurfaceKind::Sphere => {
                (uv[1].abs() - std::f64::consts::FRAC_PI_2).abs() <= POLE_TOLERANCE
            }
            SurfaceKind::Cone => {
                let [radius, angle] = [record.params[0], record.params[1]];
                (radius + uv[1] * angle.portable_tan()).abs() <= POLE_TOLERANCE * radius.max(1.0)
            }
            _ => false,
        }
    }

    fn join_pcurves(&mut self, oriented: &mut [usize], surface: Reference) {
        let periods = self.record_periods(surface);
        if periods.iter().all(Option::is_none) {
            return;
        }
        if let Some(start) = (0..oriented.len()).find(|at| {
            let before = at.checked_sub(1).unwrap_or(oriented.len() - 1);
            matches!(self.brep.oriented_edges[oriented[before]].pcurve, Some((Catalog::Nurbs, index))
                if self.brep.nurbs_pcurves[index].points.last().is_some_and(|end| self.at_pole(surface, *end)))
        }) {
            oriented.rotate_left(start);
        }
        let mut walk = LoopWalk::new(periods);
        for at in oriented.iter() {
            let Some((Catalog::Nurbs, index)) = self.brep.oriented_edges[*at].pcurve else {
                walk.break_off();
                continue;
            };
            let record = &mut self.brep.nurbs_pcurves[index];
            let (Some(first), Some(last)) = (
                record.points.first().copied(),
                record.points.last().copied(),
            ) else {
                walk.break_off();
                continue;
            };
            let at_pole = self.at_pole(surface, last);
            let record = &mut self.brep.nurbs_pcurves[index];
            walk_periodic_step(&mut walk, [first, last], at_pole, &mut record.points);
        }
    }

    fn derived_pcurve(&mut self, trace: &CoedgeTrace, chart: Chart) -> Option<Reference> {
        if let Some(derived) = &trace.derived {
            let points: Vec<[f64; 2]> = derived
                .control_points
                .iter()
                .map(|uv| chart.apply(*uv))
                .collect();
            self.brep.nurbs_pcurves.push(NurbsCurveRecord {
                order: DerivedPcurve::DEGREE + 1,
                weights: vec![1.0; points.len()],
                points,
                knots: derived.knots.clone(),
                form: Form::Open,
            });
            return Some((Catalog::Nurbs, self.brep.nurbs_pcurves.len() - 1));
        }
        let mut points: Vec<[f64; 2]> = Vec::new();
        for uv in &trace.uv {
            let mapped = chart.apply(*uv);
            if points.last() != Some(&mapped) {
                points.push(mapped);
            }
        }
        if points.len() < 2 {
            return None;
        }
        let mut lengths = vec![0.0];
        for pair in points.windows(2) {
            let step = (pair[1][0] - pair[0][0]).portable_hypot(pair[1][1] - pair[0][1]);
            lengths.push(lengths.last().copied().unwrap_or_default() + step);
        }
        let total = lengths.last().copied().unwrap_or_default();
        if !(total.is_finite() && total > 0.0) {
            return None;
        }
        let mut knots = vec![0.0];
        knots.extend(lengths.iter().map(|length| length / total));
        knots.push(1.0);
        let weights = std::iter::repeat_n(1.0, points.len()).collect();
        self.brep.nurbs_pcurves.push(NurbsCurveRecord {
            order: 2,
            points,
            weights,
            knots,
            form: Form::Open,
        });
        Some((Catalog::Nurbs, self.brep.nurbs_pcurves.len() - 1))
    }
}

fn analytic_pcurve(axes: [Point2; 3], range: [f64; 2]) -> Option<AnalyticPcurve> {
    let [center, a, b] = axes.map(|point| [point.u, point.v]);
    let (length_a, length_b) = (a[0].portable_hypot(a[1]), b[0].portable_hypot(b[1]));
    if !(length_a > 0.0 && length_b > 0.0) {
        return None;
    }
    let x = [a[0] / length_a, a[1] / length_a];
    let y = [b[0] / length_b, b[1] / length_b];
    if (x[0] * y[0] + x[1] * y[1]).abs() > SIMILARITY_TOLERANCE || length_a < length_b {
        return None;
    }
    let reflected = x[0] * y[1] - x[1] * y[0] < 0.0;
    let range = if reflected {
        range.map(|value| -value)
    } else {
        range
    };
    let circle = (length_a - length_b).abs() <= SIMILARITY_TOLERANCE * length_a;
    Some(AnalyticPcurve {
        kind: if circle {
            PcurveKind::Circle
        } else {
            PcurveKind::Ellipse
        },
        position: center,
        ref_direction: x,
        params: if circle {
            vec![length_a]
        } else {
            vec![length_a, length_b]
        },
        range,
    })
}

fn complete_faces<'a, 'ir>(
    index: &'a ModelIndex<'ir>,
    body: &Body,
) -> Option<Vec<Vec<&'a [&'ir cadmpeg_ir::topology::Face]>>> {
    let lists = index.child_lists();
    let faces = |shells: &[ShellId]| {
        (shells.iter().map(|shell| lists.stated_shell_faces(shell)))
            .filter(|faces| !faces.is_empty())
            .collect()
    };
    let regions = lists.complete_body_shells(&body.id)?;
    Some(regions.into_iter().map(faces).collect())
}

/// Whether the order of the loops of `face` does not state its outer loop.
fn has_unordered_loops(face: &cadmpeg_ir::topology::Face) -> bool {
    matches!(
        face.loops.boundary(),
        Some(FaceBoundary::Unspecified([_, _, ..]))
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DerivedUse {
    Trim,
    Guide,
}

fn meshed_faces<'ir>(
    index: &ModelIndex<'ir>,
    complete: &[Vec<&[&'ir cadmpeg_ir::topology::Face]>],
) -> Vec<(&'ir FaceId, DerivedUse)> {
    let mut scratch = Exporter::new(index);
    complete
        .iter()
        .flatten()
        .flat_map(|faces| faces.iter())
        .map(|face| &face.id)
        .filter_map(|face| Some((face, scratch.derived_use(face)?)))
        .collect()
}

/// The B-rep records of `body`, from the document of `records`. The meshes that
/// the records take their trims from are made from the document of `index`.
pub(super) fn export<'ir>(
    records: &ModelIndex<'_>,
    index: &ModelIndex<'ir>,
    body: &Body,
    tessellator: &mut FaceBatch<'_, 'ir>,
) -> Result<Option<Exported>, cadmpeg_core::decode::ResourceLimit> {
    let Some(complete) = complete_faces(index, body) else {
        return Ok(None);
    };
    let meshed = meshed_faces(index, &complete);
    let faces: Vec<&FaceId> = meshed.iter().map(|(face, _)| *face).collect();
    let trims: BTreeSet<&FaceId> = meshed
        .iter()
        .filter(|(_, derived)| *derived == DerivedUse::Trim)
        .map(|(face, _)| *face)
        .collect();
    let pending = faces
        .iter()
        .map(|face| (*face).clone())
        .zip(tessellator.faces_deriving(&faces, |face| trims.contains(face)))
        .collect();
    let Some(complete) = complete_faces(records, body) else {
        return Ok(None);
    };
    export_from(records, body, complete, pending, false)
}

pub(super) fn export_placed(
    index: &ModelIndex<'_>,
    body: &Body,
    meshes: FaceMeshes,
) -> Result<Option<Exported>, cadmpeg_core::decode::ResourceLimit> {
    let Some(complete) = complete_faces(index, body) else {
        return Ok(None);
    };
    export_from(index, body, complete, meshes, true)
}

fn export_from<'ir>(
    index: &ModelIndex<'ir>,
    body: &Body,
    complete: Vec<Vec<&[&'ir cadmpeg_ir::topology::Face]>>,
    pending: FaceMeshes,
    placed: bool,
) -> Result<Option<Exported>, cadmpeg_core::decode::ResourceLimit> {
    let mut exporter = Exporter::new(index);
    exporter.placed = placed;
    exporter.pending = pending;
    for shells in complete {
        let mut region_shells = Vec::new();
        for shell_faces in shells {
            let start = exporter.brep.faces.len();
            for face in shell_faces {
                exporter.face(&face.id);
            }
            let faces: Vec<usize> = (start..exporter.brep.faces.len()).collect();
            if faces.is_empty() {
                continue;
            }
            exporter.brep.shells.push(ShellRecord {
                faces,
                closed: body.kind == BodyKind::Solid,
            });
            region_shells.push(exporter.brep.shells.len() - 1);
        }
        if body.kind == BodyKind::Solid {
            if let Some((outer, voids)) = region_shells.split_first() {
                exporter.brep.solids.push(SolidRecord {
                    outer: *outer,
                    voids: voids.to_vec(),
                });
            }
        }
    }
    if let Some(limit) = exporter.refusal {
        return Err(limit);
    }
    if exporter.brep.faces.is_empty() {
        return Ok(None);
    }
    let mut tolerance = exporter.brep.tolerance;
    for face in &exporter.faces {
        if let Some(value) = index
            .faces(face.as_str(), StandardIndex)
            .and_then(|face| face.tolerance)
        {
            tolerance = tolerance.max(value.get());
        }
    }
    for vertex in exporter.vertices.keys() {
        if let Some(value) = index
            .vertices(vertex.as_str(), StandardIndex)
            .and_then(|vertex| vertex.tolerance)
        {
            tolerance = tolerance.max(value.get());
        }
    }
    for edge in &exporter.brep.edges {
        if let Some(value) = edge.tolerance {
            tolerance = tolerance.max(value);
        }
    }
    for mesh in exporter.meshes.values().flatten() {
        tolerance = tolerance.max(mesh.deviation * DEVIATION_MARGIN);
    }
    exporter.brep.tolerance = tolerance;
    for edge in &mut exporter.brep.edges {
        edge.tolerance = edge.tolerance.filter(|value| *value > tolerance);
    }
    Ok(Some(Exported {
        brep: exporter.brep,
        faces: exporter.faces,
        edges: exporter
            .edges
            .into_iter()
            .filter_map(|(id, index)| Some((id, index?)))
            .collect(),
        vertices: exporter.vertices.into_iter().collect(),
        unwritten: exporter.unwritten,
        meshes: exporter.meshes,
        placed_skipped: exporter.placed_skipped,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum UseRange {
    Range([f64; 2]),
    OutsideDomain,
    Missing,
}

pub(super) fn use_range(
    use_: &PcurveUse,
    pcurve: &Pcurve,
    sense: Sense,
    edge: Option<[f64; 2]>,
) -> UseRange {
    if let Some(range) = pcurve.directed_range_of(use_, sense) {
        return UseRange::Range(range.endpoints());
    }
    let Some([start, end]) = edge else {
        return UseRange::Missing;
    };
    let range = if let Some([first, last]) = bounded_domain(&pcurve.geometry) {
        let (low, high) = (first.min(last), first.max(last));
        let tol = DOMAIN_ROUNDING * (high - low);
        if start.min(end) < low - tol || start.max(end) > high + tol {
            return UseRange::OutsideDomain;
        }
        let clamped = [start.clamp(low, high), end.clamp(low, high)];
        if start != end && clamped[0] == clamped[1] {
            return UseRange::OutsideDomain;
        }
        clamped
    } else {
        [start, end]
    };
    UseRange::Range(sense.along(range))
}

fn bounded_domain(geometry: &PcurveGeometry) -> Option<[f64; 2]> {
    geometry
        .parameter_domain_independent()
        .ok()
        .flatten()
        .map(IncreasingParameterInterval::endpoints)
}

fn pcurve_leaf(mut geometry: &PcurveGeometry) -> Option<&PcurveGeometry> {
    loop {
        geometry = match geometry {
            PcurveGeometry::Transformed(placed) => {
                let [[uu, uv, _], [vu, vv, _]] = placed.transform().affine_rows();
                let determinant = uu * vv - uv * vu;
                if !(determinant.is_finite() && determinant != 0.0) {
                    return None;
                }
                placed.basis()
            }
            PcurveGeometry::Trimmed(trimmed) => trimmed.basis(),
            leaf => return Some(leaf),
        };
    }
}

pub(super) fn pcurve_nurbs(geometry: &PcurveGeometry, range: Option<[f64; 2]>) -> Option<Nurbs<2>> {
    let leaf = pcurve_leaf(geometry)?;
    let [start, end] = range.or_else(|| bounded_domain(geometry)).or_else(|| {
        let turn = [0.0, std::f64::consts::TAU];
        geometry.harmonic_axes().map(|_| turn)
    })?;
    let nurbs = geometry
        .to_nurbs([start.min(end), start.max(end)], MAX_ARC_SPANS)
        .ok()?;
    let mut knots = nurbs.knots().as_slice().to_vec();
    if !matches!(leaf, PcurveGeometry::Nurbs { .. }) {
        let mut joint = 0.0;
        let mut last = *knots.first()?;
        for knot in &mut knots {
            if *knot != last {
                last = *knot;
                joint += 1.0;
            }
            *knot = joint;
        }
    }
    let points = nurbs.control_points();
    let weights = match nurbs.weights() {
        Some(weights) => positive_weights(&weights)?,
        None => vec![1.0; points.len()],
    };
    let curve = Nurbs::<2> {
        degree: usize::try_from(nurbs.degree()).ok()?,
        knots,
        weights,
        points: points.iter().map(|point| [point.u, point.v]).collect(),
    };
    if start <= end {
        Some(curve)
    } else {
        curve.reversed()
    }
}

fn singular_points(surface: &AnalyticSurface) -> Vec<[f64; 3]> {
    let Frame { position, axis, .. } = surface.frame;
    let along = |distance: f64| [0, 1, 2].map(|k| distance.mul_add(axis[k], position[k]));
    match (surface.kind, surface.params.as_slice()) {
        (SurfaceKind::Cone, [radius, angle, ..]) => vec![along(-radius / angle.portable_tan())],
        (SurfaceKind::Sphere, [radius, ..]) => vec![along(*radius), along(-radius)],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests;
