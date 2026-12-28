// SPDX-License-Identifier: Apache-2.0
//! Optional seam-edge insertion for full round faces (cylinders, circular
//! cones, and non-degenerate torus bands) whose two rims are whole circles.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, TorusSurface,
};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, LoopId, PointId, VertexId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
    Sense, Vertex,
};
use cadmpeg_ir::CadIr;

const RATIO_TOLERANCE: f64 = 1.0e-9;
const COS_TOLERANCE: f64 = 1.0e-9;
const ARC_ANGLE_TOLERANCE: f64 = 1.0e-9;
const ANGLE_TOLERANCE_MIN: f64 = 1.0e-12;
const ANGLE_TOLERANCE_MAX: f64 = 1.0e-3;

/// Transform `ir` by inserting one exact seam edge between the two whole-circle
/// rims of every qualifying cylinder, circular cone, or torus band face that
/// does not already have a seam.
///
/// Any rim shared with a neighbour face is updated on every face that uses it.
/// Spheres, partial faces, degenerate cones/tori, and faces that already have a
/// seam are left unchanged.
///
/// Returns the possibly modified `CadIr` together with filtered overlay slices
/// that exclude any edge or coedge replaced by this pass.
pub(super) fn add_periodic_seams<'ir, 'ov>(
    ir: Cow<'ir, CadIr>,
    edge_overrides: &'ov [Edge],
    coedge_overrides: &'ov [Coedge],
    extra_curves_doc: Option<&'ov CadIr>,
) -> (Cow<'ir, CadIr>, Cow<'ov, [Edge]>, Cow<'ov, [Coedge]>) {
    let Some(mut state) = SeamState::new(&ir, edge_overrides, coedge_overrides, extra_curves_doc)
    else {
        return (
            ir,
            Cow::Borrowed(edge_overrides),
            Cow::Borrowed(coedge_overrides),
        );
    };

    let face_count = ir.geometry.faces.len();
    let mut any_change = false;
    for face_index in 0..face_count {
        if state.process_face(face_index) {
            any_change = true;
        }
    }

    if !any_change {
        return (
            ir,
            Cow::Borrowed(edge_overrides),
            Cow::Borrowed(coedge_overrides),
        );
    }

    let (owned, filtered_edges, filtered_coedges) = state.into_output(ir.into_owned());
    (
        Cow::Owned(owned),
        Cow::Owned(filtered_edges),
        Cow::Owned(filtered_coedges),
    )
}

#[derive(Clone, Copy)]
enum RoundSurface {
    Cylinder(CylinderSurface),
    Cone(ConeSurface),
    Torus(TorusSurface),
}

impl RoundSurface {
    fn from_solved(solved: &SolvedSurfaceGeometry, tol: f64) -> Option<Self> {
        match solved {
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(Self::Cylinder(*cylinder)),
            SolvedSurfaceGeometry::Cone(cone) => {
                // Only circular cones are round surfaces.
                if (cone.ratio().get() - 1.0).abs() > RATIO_TOLERANCE {
                    return None;
                }
                if cone.half_angle().get().portable_cos().abs() <= COS_TOLERANCE {
                    return None;
                }
                Some(Self::Cone(*cone))
            }
            SolvedSurfaceGeometry::Torus(torus) => {
                if torus.major_radius().get() <= torus.minor_radius().get().abs() + tol {
                    return None;
                }
                Some(Self::Torus(*torus))
            }
            _ => None,
        }
    }

    fn origin(self) -> Point3 {
        match self {
            Self::Cylinder(c) => c.origin().get(),
            Self::Cone(c) => c.origin().get(),
            Self::Torus(t) => t.center().get(),
        }
    }

    fn axis(self) -> Vector3 {
        match self {
            Self::Cylinder(c) => *c.frame().axis().as_raw(),
            Self::Cone(c) => *c.frame().axis().as_raw(),
            Self::Torus(t) => *t.frame().axis().as_raw(),
        }
    }

    fn ref_dir(self) -> Vector3 {
        match self {
            Self::Cylinder(c) => *c.frame().reference().as_raw(),
            Self::Cone(c) => *c.frame().reference().as_raw(),
            Self::Torus(t) => *t.frame().reference().as_raw(),
        }
    }

    fn radial(self, theta: f64) -> Vector3 {
        let x = self.ref_dir();
        let y = self.axis().cross(x);
        let (s, c) = theta.portable_sin_cos();
        add_vec(scale_vec(x, c), scale_vec(y, s))
    }

    fn azimuth_of(self, point: Point3) -> f64 {
        let v = point.vector_from(self.origin());
        let x = self.ref_dir();
        let y = self.axis().cross(x);
        v.dot(y).portable_atan2(v.dot(x)).rem_euclid(TAU)
    }

    fn point_on_rim(self, rim: &RimInfo, theta: f64) -> Point3 {
        let center = self.origin().translated(self.axis(), rim.station);
        center.translated(self.radial(theta), rim.radius)
    }

    /// Returns the station and radius of a circle coaxial with this surface
    /// that lies on the surface within `tol`.
    fn classify_rim_circle(self, circle: &CircleCurve, tol: f64) -> Option<CircleStation> {
        let surf_origin = self.origin();
        let surf_axis = self.axis();
        let c_center = circle.center().get();
        let c_axis = *circle.frame().axis().as_raw();
        let c_radius = circle.radius().get();
        if c_radius <= tol {
            return None;
        }
        let dot = c_axis.dot(surf_axis);
        if dot.abs() < 0.999 || c_axis.cross(surf_axis).norm() * c_radius > tol {
            return None;
        }
        let rel = c_center.vector_from(surf_origin);
        let station = rel.dot(surf_axis);
        let on_axis = surf_origin.translated(surf_axis, station);
        if c_center.distance(on_axis) > tol {
            return None;
        }
        match self {
            Self::Cylinder(cyl) => {
                if (c_radius - cyl.radius().get()).abs() > tol {
                    return None;
                }
                Some(CircleStation {
                    station,
                    radius: c_radius,
                    minor_angle: 0.0,
                    signed_cone_radius: c_radius,
                })
            }
            Self::Cone(cone) => {
                let slope = cone.half_angle().get().portable_tan();
                let signed = cone.radius().get() + station * slope;
                if signed.abs() <= tol || (signed.abs() - c_radius).abs() > tol {
                    return None;
                }
                Some(CircleStation {
                    station,
                    radius: c_radius,
                    minor_angle: 0.0,
                    signed_cone_radius: signed,
                })
            }
            Self::Torus(torus) => {
                let major = torus.major_radius().get();
                let minor_abs = torus.minor_radius().get().abs();
                let dr = c_radius - major;
                if (dr.hypot(station) - minor_abs).abs() > tol {
                    return None;
                }
                let minor_angle = station.portable_atan2(dr);
                Some(CircleStation {
                    station,
                    radius: c_radius,
                    minor_angle,
                    signed_cone_radius: c_radius,
                })
            }
        }
    }

    fn distinct_rims(self, a: &RimInfo, b: &RimInfo, tol: f64) -> bool {
        match self {
            Self::Cylinder(_) => (a.station - b.station).abs() > tol,
            Self::Cone(_) => {
                (a.station - b.station).abs() > tol
                    && a.signed_cone_radius.signum() == b.signed_cone_radius.signum()
            }
            Self::Torus(_) => (a.radius - b.radius).hypot(a.station - b.station) > tol,
        }
    }

    /// Face normal at azimuth `theta` on `rim`, matching `cadmpeg-ir`'s
    /// `analytic_partials` orientation and `face.sense`.
    fn face_normal(self, rim: &RimInfo, theta: f64, sense: Sense) -> Option<Vector3> {
        let axis = self.axis();
        let radial = self.radial(theta);
        let surf_normal = match self {
            Self::Cylinder(_) => radial,
            Self::Cone(cone) => {
                let slope = cone.half_angle().get().portable_tan();
                let e_u = axis.cross(radial);
                let (radial_param, e_u_param) = if rim.signed_cone_radius >= 0.0 {
                    (radial, e_u)
                } else {
                    (scale_vec(radial, -1.0), scale_vec(e_u, -1.0))
                };
                let du = scale_vec(e_u_param, rim.signed_cone_radius);
                let dv = add_vec(scale_vec(radial_param, slope), axis);
                normalize(du.cross(dv))?
            }
            Self::Torus(torus) => {
                let (s, c) = rim.minor_angle.portable_sin_cos();
                let n_out = add_vec(scale_vec(radial, c), scale_vec(axis, s));
                if torus.parameter_frame_reversed() {
                    scale_vec(n_out, -1.0)
                } else {
                    n_out
                }
            }
        };
        Some(match sense {
            Sense::Forward => surf_normal,
            Sense::Reversed => scale_vec(surf_normal, -1.0),
        })
    }

    /// Build the exact seam curve connecting `p0` (on `rim0`) to `p1` (on
    /// `rim1`) at azimuth `theta`, verifying that both rim loop orientations
    /// agree with the face normal and enter the band along the seam.
    fn build_seam_curve(
        self,
        [rim0, rim1]: [&RimInfo; 2],
        theta: f64,
        [p0, p1]: [Point3; 2],
        sense: Sense,
        tol: f64,
    ) -> Option<(CurveGeometry, ParameterInterval)> {
        if p0.distance(p1) <= tol {
            return None;
        }
        let axis = self.axis();
        let radial = self.radial(theta);
        let e_u = axis.cross(radial);
        let n0 = self.face_normal(rim0, theta, sense)?;
        let n1 = self.face_normal(rim1, theta, sense)?;
        let t0 = scale_vec(e_u, rim0.dir_sign);
        let t1 = scale_vec(e_u, rim1.dir_sign);
        let d_in_0 = n0.cross(t0);
        let d_in_1 = n1.cross(t1);

        match self {
            Self::Cylinder(_) | Self::Cone(_) => {
                let span = p1.vector_from(p0);
                let dist = span.norm();
                if !dist.is_finite() || dist <= tol {
                    return None;
                }
                let dir = scale_vec(span, 1.0 / dist);
                if d_in_0.dot(dir) <= 0.5 || d_in_1.dot(scale_vec(dir, -1.0)) <= 0.5 {
                    return None;
                }
                let line = LineCurve::new(
                    FinitePoint3::new(p0)?,
                    UnitVector3::new(dir).or_else(|| UnitVector3::normalized(dir))?,
                );
                let interval = ParameterInterval::new([0.0, dist]).ok()?;
                Some((
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                    interval,
                ))
            }
            Self::Torus(torus) => {
                let major = torus.major_radius().get();
                let minor_abs = torus.minor_radius().get().abs();
                let (s0, c0) = rim0.minor_angle.portable_sin_cos();
                let (s1, c1) = rim1.minor_angle.portable_sin_cos();
                let e_phi_0 = add_vec(scale_vec(radial, -s0), scale_vec(axis, c0));
                let e_phi_1 = add_vec(scale_vec(radial, -s1), scale_vec(axis, c1));
                let proj0 = d_in_0.dot(e_phi_0);
                let proj1 = d_in_1.dot(e_phi_1);
                if proj0.abs() <= 0.5 || proj1.abs() <= 0.5 || proj0 * proj1 >= 0.0 {
                    return None;
                }
                let increasing_phi = proj0 > 0.0;
                let minor_center = self.origin().translated(radial, major);
                let ref_at_p0 = normalize(p0.vector_from(minor_center))?;
                let minor_axis = if increasing_phi {
                    normalize(radial.cross(axis))?
                } else {
                    normalize(axis.cross(radial))?
                };
                let arc_angle = if increasing_phi {
                    (rim1.minor_angle - rim0.minor_angle).rem_euclid(TAU)
                } else {
                    (rim0.minor_angle - rim1.minor_angle).rem_euclid(TAU)
                };
                if !arc_angle.is_finite()
                    || arc_angle <= ARC_ANGLE_TOLERANCE
                    || arc_angle >= TAU - ARC_ANGLE_TOLERANCE
                {
                    return None;
                }
                let circle =
                    CircleCurve::try_new(minor_center, minor_axis, ref_at_p0, minor_abs).ok()?;
                let end_check = circle_point(&circle, arc_angle);
                if end_check.distance(p1) > tol {
                    return None;
                }
                let interval = ParameterInterval::new([0.0, arc_angle]).ok()?;
                Some((
                    CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
                    interval,
                ))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct CircleStation {
    station: f64,
    radius: f64,
    minor_angle: f64,
    signed_cone_radius: f64,
}

#[derive(Clone)]
struct RimInfo {
    loop_id: LoopId,
    station: f64,
    radius: f64,
    minor_angle: f64,
    signed_cone_radius: f64,
    /// `+1.0` if the loop traverses in increasing surface azimuth `u`, `-1.0` otherwise.
    dir_sign: f64,
    coedges: Vec<CoedgeId>,
    vertices: Vec<(VertexId, f64)>,
}

struct SeamState<'ov> {
    tol: f64,
    faces: Vec<Face>,
    loops: Vec<Loop>,
    coedges: Vec<Coedge>,
    edges: Vec<Edge>,
    vertices: Vec<Vertex>,
    points: Vec<Point>,
    curves: Vec<Curve>,
    loop_index: HashMap<String, usize>,
    coedge_index: HashMap<String, usize>,
    edge_index: HashMap<String, usize>,
    vertex_index: HashMap<String, usize>,
    point_index: HashMap<String, usize>,
    curve_index: HashMap<String, usize>,
    /// Coedges currently referencing each edge ID.
    edge_coedges: HashMap<String, Vec<CoedgeId>>,
    /// Owned solved surface geometry lookup (no borrow of `ir`).
    surfaces: HashMap<String, SolvedSurfaceGeometry>,
    /// Surfaces that have a procedural definition (skipped for exact analytic seams).
    procedural_surfaces: HashSet<String>,
    /// Extra curves from `overlay.extra_curves_doc`.
    extra_curves: HashMap<&'ov str, &'ov Curve>,
    /// Edges overridden by `overlay.edge_overrides`.
    overridden_edges: HashSet<String>,
    /// Coedges overridden by `overlay.coedge_overrides`.
    overridden_coedges: HashSet<String>,
    /// Edges/coedges modified or replaced by this pass (filtered out of overlay).
    touched_edges: HashSet<String>,
    touched_coedges: HashSet<String>,
    /// Original overlay slices for rebuilding filtered outputs.
    orig_edge_overrides: &'ov [Edge],
    orig_coedge_overrides: &'ov [Coedge],
    /// IDs of loops, coedges, edges removed by merging/splitting.
    removed_loops: HashSet<String>,
    removed_coedges: HashSet<String>,
    removed_edges: HashSet<String>,
    /// Deterministic counters for newly minted entities.
    next_id: u64,
}

impl<'ov> SeamState<'ov> {
    fn new(
        ir: &CadIr,
        edge_overrides: &'ov [Edge],
        coedge_overrides: &'ov [Coedge],
        extra_curves_doc: Option<&'ov CadIr>,
    ) -> Option<Self> {
        let geom = &ir.geometry;
        let procedural_surfaces: HashSet<String> = geom
            .surfaces
            .iter()
            .filter(|s| s.geometry.procedural_construction().is_some())
            .map(|s| s.id.as_str().to_owned())
            .collect();
        let tol = ir.tolerances.linear.get();

        // Quick bail-out when no face has an eligible direct analytic surface.
        let surfaces: HashMap<String, SolvedSurfaceGeometry> = geom
            .surfaces
            .iter()
            .filter_map(|s| Some((s.id.as_str().to_owned(), s.geometry.solved()?.clone())))
            .collect();
        let any_candidate = geom.faces.iter().any(|face| {
            let Some(boundary) = face.loops.boundary() else {
                return false;
            };
            if boundary.len() < 2 {
                return false;
            }
            if procedural_surfaces.contains(face.surface.as_str()) {
                return false;
            }
            surfaces
                .get(face.surface.as_str())
                .and_then(|solved| RoundSurface::from_solved(solved, tol))
                .is_some()
        });
        if !any_candidate {
            return None;
        }

        let mut edges = geom.edges.clone();
        let edge_index: HashMap<String, usize> = edges
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.as_str().to_owned(), i))
            .collect();
        let mut overridden_edges = HashSet::new();
        for ov in edge_overrides {
            if let Some(&idx) = edge_index.get(ov.id.as_str()) {
                edges[idx] = ov.clone();
                overridden_edges.insert(ov.id.as_str().to_owned());
            }
        }

        let mut coedges = geom.coedges.clone();
        let coedge_index: HashMap<String, usize> = coedges
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str().to_owned(), i))
            .collect();
        let mut overridden_coedges = HashSet::new();
        for ov in coedge_overrides {
            if let Some(&idx) = coedge_index.get(ov.id.as_str()) {
                coedges[idx] = ov.clone();
                overridden_coedges.insert(ov.id.as_str().to_owned());
            }
        }

        let loop_index = geom
            .loops
            .iter()
            .enumerate()
            .map(|(i, l)| (l.id.as_str().to_owned(), i))
            .collect();
        let vertex_index = geom
            .vertices
            .iter()
            .enumerate()
            .map(|(i, v)| (v.id.as_str().to_owned(), i))
            .collect();
        let point_index = geom
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.as_str().to_owned(), i))
            .collect();
        let curve_index = geom
            .curves
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str().to_owned(), i))
            .collect();

        let mut edge_coedges: HashMap<String, Vec<CoedgeId>> = HashMap::new();
        for c in &coedges {
            edge_coedges
                .entry(c.edge.as_str().to_owned())
                .or_default()
                .push(c.id.clone());
        }

        let extra_curves: HashMap<&'ov str, &'ov Curve> = extra_curves_doc
            .map(|doc| {
                doc.geometry
                    .curves
                    .iter()
                    .map(|c| (c.id.as_str(), c))
                    .collect()
            })
            .unwrap_or_default();

        Some(Self {
            tol,
            faces: geom.faces.clone(),
            loops: geom.loops.clone(),
            coedges,
            edges,
            vertices: geom.vertices.clone(),
            points: geom.points.clone(),
            curves: geom.curves.clone(),
            loop_index,
            coedge_index,
            edge_index,
            vertex_index,
            point_index,
            curve_index,
            edge_coedges,
            surfaces,
            procedural_surfaces,
            extra_curves,
            overridden_edges,
            overridden_coedges,
            touched_edges: HashSet::new(),
            touched_coedges: HashSet::new(),
            orig_edge_overrides: edge_overrides,
            orig_coedge_overrides: coedge_overrides,
            removed_loops: HashSet::new(),
            removed_coedges: HashSet::new(),
            removed_edges: HashSet::new(),
            next_id: 1,
        })
    }

    fn into_output(self, mut ir: CadIr) -> (CadIr, Vec<Edge>, Vec<Coedge>) {
        // Materialize any extra curve referenced by a filtered overlay edge
        // override if that edge wasn't touched. Actually, Builder still sees
        // `extra_curves_doc`, so untouched overrides keep working unchanged!
        ir.geometry.faces = self.faces;
        ir.geometry.loops = self
            .loops
            .into_iter()
            .filter(|l| !self.removed_loops.contains(l.id.as_str()))
            .collect();
        ir.geometry.coedges = self
            .coedges
            .into_iter()
            .filter(|c| !self.removed_coedges.contains(c.id.as_str()))
            .collect();
        ir.geometry.edges = self
            .edges
            .into_iter()
            .filter(|e| !self.removed_edges.contains(e.id.as_str()))
            .collect();
        ir.geometry.vertices = self.vertices;
        ir.geometry.points = self.points;
        ir.geometry.curves = self.curves;
        ir.geometry
            .loops
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.geometry
            .coedges
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.geometry
            .edges
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.geometry
            .vertices
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.geometry
            .points
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        ir.geometry
            .curves
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));

        let filtered_edges = self
            .orig_edge_overrides
            .iter()
            .filter(|e| !self.touched_edges.contains(e.id.as_str()))
            .cloned()
            .collect();
        let filtered_coedges = self
            .orig_coedge_overrides
            .iter()
            .filter(|c| !self.touched_coedges.contains(c.id.as_str()))
            .cloned()
            .collect();
        (ir, filtered_edges, filtered_coedges)
    }

    fn get_loop(&self, id: &LoopId) -> Option<&Loop> {
        let &idx = self.loop_index.get(id.as_str())?;
        self.loops.get(idx)
    }

    fn get_coedge(&self, id: &CoedgeId) -> Option<&Coedge> {
        let &idx = self.coedge_index.get(id.as_str())?;
        self.coedges.get(idx)
    }

    fn get_edge(&self, id: &EdgeId) -> Option<&Edge> {
        let &idx = self.edge_index.get(id.as_str())?;
        self.edges.get(idx)
    }

    fn get_vertex_point(&self, id: &VertexId) -> Option<Point3> {
        let &vidx = self.vertex_index.get(id.as_str())?;
        let pid = &self.vertices.get(vidx)?.point;
        let &pidx = self.point_index.get(pid.as_str())?;
        Some(self.points.get(pidx)?.position().get())
    }

    fn get_circle(&self, curve_id: &CurveId) -> Option<CircleCurve> {
        let curve = if let Some(&idx) = self.curve_index.get(curve_id.as_str()) {
            self.curves.get(idx)?
        } else {
            *self.extra_curves.get(curve_id.as_str())?
        };
        match curve.geometry.solved()? {
            SolvedCurveGeometry::Circle(circle) => Some(*circle),
            _ => None,
        }
    }

    fn mint_point(&mut self, pos: Point3) -> Option<PointId> {
        let finite = FinitePoint3::new(pos)?;
        let id = loop {
            let candidate = format!("step:writer:point#seam-{}", self.next_id);
            self.next_id += 1;
            if !self.point_index.contains_key(&candidate) {
                break PointId::mint(candidate).ok()?;
            }
        };
        let idx = self.points.len();
        self.points.push(Point::new(id.clone(), finite, None));
        self.point_index.insert(id.as_str().to_owned(), idx);
        Some(id)
    }

    fn mint_vertex(&mut self, point_id: PointId) -> Option<VertexId> {
        let id = loop {
            let candidate = format!("step:writer:vertex#seam-{}", self.next_id);
            self.next_id += 1;
            if !self.vertex_index.contains_key(&candidate) {
                break VertexId::mint(candidate).ok()?;
            }
        };
        let idx = self.vertices.len();
        self.vertices.push(Vertex::new(id.clone(), point_id));
        self.vertex_index.insert(id.as_str().to_owned(), idx);
        Some(id)
    }

    fn mint_curve(&mut self, geom: CurveGeometry) -> Option<CurveId> {
        let id = loop {
            let candidate = format!("step:writer:curve#seam-{}", self.next_id);
            self.next_id += 1;
            if !self.curve_index.contains_key(&candidate) {
                break CurveId::mint(candidate).ok()?;
            }
        };
        let idx = self.curves.len();
        self.curves.push(Curve::new(id.clone(), geom));
        self.curve_index.insert(id.as_str().to_owned(), idx);
        Some(id)
    }

    fn mint_edge(&mut self, carrier: EdgeCarrier, ends: Option<EdgeEnds>) -> Option<EdgeId> {
        let id = loop {
            let candidate = format!("step:writer:edge#seam-{}", self.next_id);
            self.next_id += 1;
            if !self.edge_index.contains_key(&candidate) {
                break EdgeId::mint(candidate).ok()?;
            }
        };
        let idx = self.edges.len();
        self.edges.push(Edge {
            ends,
            ..Edge::new(id.clone(), carrier)
        });
        self.edge_index.insert(id.as_str().to_owned(), idx);
        Some(id)
    }

    fn mint_coedge(
        &mut self,
        owner_loop: LoopId,
        edge: &EdgeId,
        sense: Sense,
        radial_placeholder: CoedgeId,
    ) -> Option<CoedgeId> {
        let id = loop {
            let candidate = format!("step:writer:coedge#seam-{}", self.next_id);
            self.next_id += 1;
            if !self.coedge_index.contains_key(&candidate) {
                break CoedgeId::mint(candidate).ok()?;
            }
        };
        let idx = self.coedges.len();
        self.coedges.push(Coedge::new(
            id.clone(),
            owner_loop,
            edge.clone(),
            radial_placeholder,
            sense,
        ));
        self.coedge_index.insert(id.as_str().to_owned(), idx);
        self.edge_coedges
            .entry(edge.as_str().to_owned())
            .or_default()
            .push(id.clone());
        Some(id)
    }

    fn process_face(&mut self, face_idx: usize) -> bool {
        let (face_id, surface_id, face_sense, loop_ids) = {
            let face = &self.faces[face_idx];
            let Some(boundary) = face.loops.boundary() else {
                return false;
            };
            if boundary.len() < 2 {
                return false;
            }
            (
                face.id.clone(),
                face.surface.clone(),
                face.sense,
                boundary.to_vec(),
            )
        };
        if self.procedural_surfaces.contains(surface_id.as_str()) {
            return false;
        }
        let Some(surf) = self
            .surfaces
            .get(surface_id.as_str())
            .and_then(|solved| RoundSurface::from_solved(solved, self.tol))
        else {
            return false;
        };

        // Ensure the face does not already have a seam edge (any edge used more than once).
        let mut face_edges = HashSet::new();
        let mut rims = Vec::new();
        let mut others = Vec::new();
        for lid in &loop_ids {
            let Some(lp) = self.get_loop(lid) else {
                return false;
            };
            if lp.face != face_id {
                return false;
            }
            for cid in lp.coedges() {
                let Some(coedge) = self.get_coedge(cid) else {
                    return false;
                };
                if !face_edges.insert(coedge.edge.clone()) {
                    // Already has a seam edge (or repeated edge on this face).
                    return false;
                }
            }
            if let Some(rim) = self.classify_rim_loop(surf, lp) {
                rims.push(rim);
            } else {
                others.push(lid.clone());
            }
        }

        if rims.len() != 2 {
            return false;
        }
        let (Some(mut rim1), Some(mut rim0)) = (rims.pop(), rims.pop()) else {
            return false;
        };
        if !surf.distinct_rims(&rim0, &rim1, self.tol) {
            return false;
        }
        if rim0.dir_sign * rim1.dir_sign >= 0.0 {
            return false;
        }

        // Choose a deterministic seam azimuth, preferring an angle where both
        // rims already have a vertex, then one rim, then 0.0 — avoiding any
        // interior hole loop when the face has additional bounds.
        let Some(theta) = self.choose_seam_azimuth(surf, &rim0, &rim1, &others) else {
            return false;
        };
        let p0_target = surf.point_on_rim(&rim0, theta);
        let p1_target = surf.point_on_rim(&rim1, theta);

        // Pre-validate that the exact seam curve can be built and both rims
        // orient cleanly with the face normal BEFORE mutating any edge/loop.
        if surf
            .build_seam_curve(
                [&rim0, &rim1],
                theta,
                [p0_target, p1_target],
                face_sense,
                self.tol,
            )
            .is_none()
        {
            return false;
        }

        // Pre-validate that both rims can be prepared (existing vertex or valid split).
        let plan0 = self.plan_rim_vertex(surf, &rim0, theta, p0_target);
        let plan1 = self.plan_rim_vertex(surf, &rim1, theta, p1_target);
        let (Some(plan0), Some(plan1)) = (plan0, plan1) else {
            return false;
        };

        // Check actual endpoint points (reusing existing vertex positions when present).
        let p0 = match &plan0 {
            VertexPlan::Existing(v) => {
                let Some(p) = self.get_vertex_point(v) else {
                    return false;
                };
                p
            }
            VertexPlan::AddToClosed { point, .. } | VertexPlan::SplitEdge { point, .. } => *point,
        };
        let p1 = match &plan1 {
            VertexPlan::Existing(v) => {
                let Some(p) = self.get_vertex_point(v) else {
                    return false;
                };
                p
            }
            VertexPlan::AddToClosed { point, .. } | VertexPlan::SplitEdge { point, .. } => *point,
        };
        let Some((seam_geom, seam_range)) =
            surf.build_seam_curve([&rim0, &rim1], theta, [p0, p1], face_sense, self.tol)
        else {
            return false;
        };

        // Commit rim vertex plans (this updates shared rims on neighbour faces too).
        let Some(v0) = self.apply_vertex_plan(&mut rim0, plan0) else {
            return false;
        };
        let Some(v1) = self.apply_vertex_plan(&mut rim1, plan1) else {
            return false;
        };
        if v0 == v1 {
            return false;
        }

        // Rotate both rim coedge lists so each starts and ends at its seam vertex.
        let Some(r0_coedges) = self.rotate_rim_to_vertex(&rim0.coedges, &v0) else {
            return false;
        };
        let Some(r1_coedges) = self.rotate_rim_to_vertex(&rim1.coedges, &v1) else {
            return false;
        };

        // Mint the exact seam curve, edge, and pair of opposite coedges.
        let Some(seam_curve_id) = self.mint_curve(seam_geom) else {
            return false;
        };
        let Some(seam_edge_id) = self.mint_edge(
            EdgeCarrier::Bounded(seam_curve_id, seam_range),
            Some(EdgeEnds::new(v0, v1)),
        ) else {
            return false;
        };
        let merged_loop_id = rim0.loop_id.clone();
        let placeholder = r0_coedges[0].clone();
        let Some(seam_fwd) = self.mint_coedge(
            merged_loop_id.clone(),
            &seam_edge_id,
            Sense::Forward,
            placeholder.clone(),
        ) else {
            return false;
        };
        let Some(seam_rev) = self.mint_coedge(
            merged_loop_id.clone(),
            &seam_edge_id,
            Sense::Reversed,
            seam_fwd.clone(),
        ) else {
            return false;
        };
        if let Some(&idx) = self.coedge_index.get(seam_fwd.as_str()) {
            self.coedges[idx].radial_next = seam_rev.clone();
        }

        // Update owner_loop on rim1's coedges to point to the merged loop.
        for cid in &r1_coedges {
            if let Some(&idx) = self.coedge_index.get(cid.as_str()) {
                self.coedges[idx].owner_loop = merged_loop_id.clone();
                if self.overridden_coedges.contains(cid.as_str()) {
                    self.touched_coedges.insert(cid.as_str().to_owned());
                }
            }
        }

        let mut merged_coedges = Vec::with_capacity(r0_coedges.len() + r1_coedges.len() + 2);
        merged_coedges.extend(r0_coedges);
        merged_coedges.push(seam_fwd);
        merged_coedges.extend(r1_coedges);
        merged_coedges.push(seam_rev);

        let Ok(ring) = LoopRing::new(merged_coedges, Vec::new()) else {
            return false;
        };
        if let Some(&lidx) = self.loop_index.get(merged_loop_id.as_str()) {
            self.loops[lidx].boundary = LoopBoundary::Ring(ring);
        }
        self.removed_loops.insert(rim1.loop_id.as_str().to_owned());

        // Classify the merged rim loop as outer and keep any additional loops as inner.
        self.faces[face_idx].loops = FaceLoops::classified(merged_loop_id, others);
        true
    }

    fn classify_rim_loop(&self, surf: RoundSurface, lp: &Loop) -> Option<RimInfo> {
        let LoopBoundary::Ring(ring) = &lp.boundary else {
            return None;
        };
        if !ring.vertex_uses().is_empty() || ring.coedges().is_empty() {
            return None;
        }
        let coedge_ids = ring.coedges();
        if coedge_ids.len() == 1 {
            let coedge = self.get_coedge(&coedge_ids[0])?;
            if coedge.use_curve.is_some() {
                return None;
            }
            let edge = self.get_edge(&coedge.edge)?;
            let circle = self.get_circle(edge.curve()?)?;
            let station = surf.classify_rim_circle(&circle, self.tol)?;
            let angle_tol =
                (self.tol / station.radius).clamp(ANGLE_TOLERANCE_MIN, ANGLE_TOLERANCE_MAX);
            if let Some(range) = edge.param_range() {
                let span = (range.get()[1] - range.get()[0]).abs();
                if (span - TAU).abs() > angle_tol {
                    return None;
                }
            }
            let mut vertices = Vec::new();
            match &edge.ends {
                None => {}
                Some(ends) if ends.start == ends.end => {
                    let pt = self.get_vertex_point(&ends.start)?;
                    if pt.distance(circle_point(&circle, circle_param(&circle, pt))) > self.tol {
                        return None;
                    }
                    vertices.push((ends.start.clone(), surf.azimuth_of(pt)));
                }
                Some(_) => return None,
            }
            let axis_dot = circle.frame().axis().as_raw().dot(surf.axis());
            let edge_sign = if axis_dot >= 0.0 { 1.0 } else { -1.0 };
            let dir_sign = match coedge.sense {
                Sense::Forward => edge_sign,
                Sense::Reversed => -edge_sign,
            };
            return Some(RimInfo {
                loop_id: lp.id.clone(),
                station: station.station,
                radius: station.radius,
                minor_angle: station.minor_angle,
                signed_cone_radius: station.signed_cone_radius,
                dir_sign,
                coedges: coedge_ids.to_vec(),
                vertices,
            });
        }

        // Multi-edge whole-circle rim (e.g. already split by an adjacent round face).
        let mut first_station: Option<CircleStation> = None;
        let mut total_delta = 0.0;
        let mut expected_sign: Option<f64> = None;
        let mut prev_end: Option<VertexId> = None;
        let mut first_start: Option<VertexId> = None;
        let mut vertices = Vec::new();
        for cid in coedge_ids {
            let coedge = self.get_coedge(cid)?;
            if coedge.use_curve.is_some() {
                return None;
            }
            let edge = self.get_edge(&coedge.edge)?;
            let ends = edge.ends.as_ref()?;
            if ends.start == ends.end {
                return None;
            }
            let circle = self.get_circle(edge.curve()?)?;
            let station = surf.classify_rim_circle(&circle, self.tol)?;
            if let Some(ref fs) = first_station {
                if (fs.station - station.station).abs() > self.tol
                    || (fs.radius - station.radius).abs() > self.tol
                {
                    return None;
                }
            } else {
                first_station = Some(station);
            }
            let (s_vid, e_vid) = ends.along(coedge.sense);
            if first_start.is_none() {
                first_start = Some(s_vid.clone());
            }
            if let Some(ref prev) = prev_end {
                if prev != s_vid {
                    return None;
                }
            }
            prev_end = Some(e_vid.clone());

            let p_s = self.get_vertex_point(s_vid)?;
            let p_e = self.get_vertex_point(e_vid)?;
            let theta_s = surf.azimuth_of(p_s);
            let axis_dot = circle.frame().axis().as_raw().dot(surf.axis());
            let edge_sign = if axis_dot >= 0.0 { 1.0 } else { -1.0 };
            let dir_sign = match coedge.sense {
                Sense::Forward => edge_sign,
                Sense::Reversed => -edge_sign,
            };
            if let Some(s) = expected_sign {
                if s != dir_sign {
                    return None;
                }
            } else {
                expected_sign = Some(dir_sign);
            }
            let mag = if let Some(range) = edge.param_range() {
                let span = range.get()[1] - range.get()[0];
                if span <= 0.0 || span >= TAU {
                    return None;
                }
                span
            } else {
                let ts = circle_param(&circle, p_s);
                let te = circle_param(&circle, p_e);
                match coedge.sense {
                    Sense::Forward => (te - ts).rem_euclid(TAU),
                    Sense::Reversed => (ts - te).rem_euclid(TAU),
                }
            };
            total_delta += dir_sign * mag;
            vertices.push((s_vid.clone(), theta_s));
        }
        if first_start != prev_end {
            return None;
        }
        let station = first_station?;
        let angle_tol = (self.tol / station.radius).clamp(ANGLE_TOLERANCE_MIN, ANGLE_TOLERANCE_MAX);
        if (total_delta.abs() - TAU).abs() > angle_tol {
            return None;
        }
        Some(RimInfo {
            loop_id: lp.id.clone(),
            station: station.station,
            radius: station.radius,
            minor_angle: station.minor_angle,
            signed_cone_radius: station.signed_cone_radius,
            dir_sign: expected_sign?,
            coedges: coedge_ids.to_vec(),
            vertices,
        })
    }

    fn choose_seam_azimuth(
        &self,
        surf: RoundSurface,
        rim0: &RimInfo,
        rim1: &RimInfo,
        others: &[LoopId],
    ) -> Option<f64> {
        let mut candidates: Vec<f64> = Vec::new();
        // 1. Prefer an azimuth where both rims already have a vertex (zero splits).
        for &(_, a0) in &rim0.vertices {
            let p1 = surf.point_on_rim(rim1, a0);
            if rim1.vertices.iter().any(|(v1, _)| {
                self.get_vertex_point(v1)
                    .is_some_and(|q| q.distance(p1) <= self.tol)
            }) {
                candidates.push(a0.rem_euclid(TAU));
            }
        }
        // 2. Otherwise prefer an existing vertex on rim0 or rim1 (one split max),
        // ordered by ascending azimuth for determinism.
        let mut single_rim: Vec<f64> = rim0
            .vertices
            .iter()
            .chain(rim1.vertices.iter())
            .map(|&(_, a)| a.rem_euclid(TAU))
            .collect();
        single_rim.sort_by(f64::total_cmp);
        candidates.extend(single_rim);
        if others.is_empty() {
            return Some(candidates.into_iter().next().unwrap_or(0.0));
        }

        // Collect azimuthal forbidden arcs for every interior hole loop so the
        // seam ruling stays clear of holes.
        let blocked = self.hole_azimuth_intervals(surf, others);
        let clear = |theta: f64| {
            !blocked
                .iter()
                .any(|&(start, span)| (theta - start).rem_euclid(TAU) <= span)
        };
        for &theta in &candidates {
            if clear(theta) {
                return Some(theta);
            }
        }
        for fallback in [
            0.0,
            std::f64::consts::PI,
            std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2,
        ] {
            if clear(fallback) {
                return Some(fallback);
            }
        }
        // Find the widest clear gap between blocked intervals.
        let mut sample_angles = Vec::with_capacity(blocked.len() * 2 + 16);
        for k in 0_u32..16 {
            sample_angles.push(f64::from(k) * (TAU / 16.0));
        }
        sample_angles
            .into_iter()
            .find(|&theta| clear(theta))
            .or_else(|| {
                const GAP_MARGIN: f64 = 1.0e-4;
                let mut best: Option<(f64, f64)> = None;
                for &(start, span) in &blocked {
                    let end = (start + span).rem_euclid(TAU);
                    let candidate = (end + GAP_MARGIN).rem_euclid(TAU);
                    if clear(candidate) && best.is_none_or(|(b, _)| candidate < b) {
                        best = Some((candidate, span));
                    }
                }
                best.map(|(theta, _)| theta)
            })
    }

    fn hole_azimuth_intervals(&self, surf: RoundSurface, others: &[LoopId]) -> Vec<(f64, f64)> {
        const HOLE_MARGIN: f64 = 1.0e-3;
        let mut intervals = Vec::new();
        for lid in others {
            let Some(lp) = self.get_loop(lid) else {
                continue;
            };
            let mut angles = Vec::new();
            for v in lp.vertices() {
                if let Some(p) = self.get_vertex_point(v) {
                    angles.push(surf.azimuth_of(p));
                }
            }
            for cid in lp.coedges() {
                let Some(c) = self.get_coedge(cid) else {
                    continue;
                };
                let Some(e) = self.get_edge(&c.edge) else {
                    continue;
                };
                for v in e.vertices() {
                    if let Some(p) = self.get_vertex_point(v) {
                        angles.push(surf.azimuth_of(p));
                    }
                }
            }
            if angles.is_empty() {
                continue;
            }
            angles.sort_by(f64::total_cmp);
            // The complement of the largest gap between consecutive sorted angles
            // is the smallest circular interval covering the hole's vertices.
            let mut max_gap = -1.0;
            let mut gap_after = 0_usize;
            for i in 0..angles.len() {
                let next = angles[(i + 1) % angles.len()];
                let gap = (next - angles[i]).rem_euclid(TAU);
                if gap > max_gap {
                    max_gap = gap;
                    gap_after = i;
                }
            }
            let start = (angles[(gap_after + 1) % angles.len()] - HOLE_MARGIN).rem_euclid(TAU);
            let span = (TAU - max_gap + 2.0 * HOLE_MARGIN).min(TAU);
            intervals.push((start, span));
        }
        intervals
    }

    fn plan_rim_vertex(
        &self,
        _surf: RoundSurface,
        rim: &RimInfo,
        _theta: f64,
        target: Point3,
    ) -> Option<VertexPlan> {
        // Check if an existing vertex on the rim already coincides with `target`.
        for (vid, _) in &rim.vertices {
            if let Some(p) = self.get_vertex_point(vid) {
                if p.distance(target) <= self.tol {
                    return Some(VertexPlan::Existing(vid.clone()));
                }
            }
        }

        // Single vertexless closed circle edge: introduce a vertex directly on it.
        if rim.coedges.len() == 1 {
            let coedge = self.get_coedge(&rim.coedges[0])?;
            let edge = self.get_edge(&coedge.edge)?;
            let circle = self.get_circle(edge.curve()?)?;
            if !self.all_edge_uses_splittable(&edge.id) {
                return None;
            }
            let t0 = circle_param(&circle, target);
            let point = circle_point(&circle, t0);
            if point.distance(target) > self.tol {
                return None;
            }
            if edge.ends.is_none() {
                return Some(VertexPlan::AddToClosed {
                    edge_id: edge.id.clone(),
                    point,
                    t0,
                });
            }
            let ends = edge.ends.as_ref()?;
            if ends.start != ends.end {
                return None;
            }
            let p_orig = self.get_vertex_point(&ends.start)?;
            let angle_tol =
                (self.tol / circle.radius().get()).clamp(ANGLE_TOLERANCE_MIN, ANGLE_TOLERANCE_MAX);
            let t_orig = edge
                .param_range()
                .map(|r| r.get()[0])
                .filter(|&r0| circle_point(&circle, r0).distance(p_orig) <= self.tol)
                .unwrap_or_else(|| circle_param(&circle, p_orig));
            let delta = (t0 - t_orig).rem_euclid(TAU);
            if delta <= angle_tol || TAU - delta <= angle_tol {
                return None;
            }
            return Some(VertexPlan::SplitEdge {
                edge_id: edge.id.clone(),
                curve_id: edge.curve()?.clone(),
                start_vertex: ends.start.clone(),
                end_vertex: ends.end.clone(),
                point,
                range1: [t_orig, t_orig + delta],
                range2: [t_orig + delta, t_orig + TAU],
            });
        }

        // Multi-edge rim: find the arc edge whose interval strictly contains `target`.
        for cid in &rim.coedges {
            let coedge = self.get_coedge(cid)?;
            let edge = self.get_edge(&coedge.edge)?;
            let ends = edge.ends.as_ref()?;
            let circle = self.get_circle(edge.curve()?)?;
            let angle_tol =
                (self.tol / circle.radius().get()).clamp(ANGLE_TOLERANCE_MIN, ANGLE_TOLERANCE_MAX);
            let p_a = self.get_vertex_point(&ends.start)?;
            let p_b = self.get_vertex_point(&ends.end)?;
            let (t_a, t_b) = if let Some(range) = edge.param_range() {
                let [r0, r1] = range.get();
                if r1 <= r0
                    || r1 - r0 >= TAU + angle_tol
                    || circle_point(&circle, r0).distance(p_a) > self.tol
                    || circle_point(&circle, r1).distance(p_b) > self.tol
                {
                    continue;
                }
                (r0, r1)
            } else {
                let ta = circle_param(&circle, p_a);
                let tb = circle_param(&circle, p_b);
                let span = (tb - ta).rem_euclid(TAU);
                if span <= angle_tol || span >= TAU - angle_tol {
                    continue;
                }
                (ta, ta + span)
            };
            let t_raw = circle_param(&circle, target);
            let offset = (t_raw - t_a).rem_euclid(TAU);
            if offset > angle_tol && offset < (t_b - t_a) - angle_tol {
                let t_seam = t_a + offset;
                let point = circle_point(&circle, t_seam);
                if point.distance(target) > self.tol {
                    return None;
                }
                if !self.all_edge_uses_splittable(&edge.id) {
                    return None;
                }
                return Some(VertexPlan::SplitEdge {
                    edge_id: edge.id.clone(),
                    curve_id: edge.curve()?.clone(),
                    start_vertex: ends.start.clone(),
                    end_vertex: ends.end.clone(),
                    point,
                    range1: [t_a, t_seam],
                    range2: [t_seam, t_b],
                });
            }
        }
        None
    }

    fn all_edge_uses_splittable(&self, edge_id: &EdgeId) -> bool {
        let Some(uses) = self.edge_coedges.get(edge_id.as_str()) else {
            return false;
        };
        if uses.is_empty() {
            return false;
        }
        let mut seen_loops = HashSet::new();
        for cid in uses {
            if self.removed_coedges.contains(cid.as_str()) {
                continue;
            }
            let Some(coedge) = self.get_coedge(cid) else {
                return false;
            };
            if coedge.use_curve.is_some() {
                return false;
            }
            let Some(lp) = self.get_loop(&coedge.owner_loop) else {
                return false;
            };
            let LoopBoundary::Ring(ring) = &lp.boundary else {
                return false;
            };
            if !ring.vertex_uses().is_empty() {
                return false;
            }
            if !ring.coedges().contains(cid) {
                return false;
            }
            // Avoid rewriting the same loop twice from a single edge split.
            if !seen_loops.insert(coedge.owner_loop.clone()) {
                return false;
            }
        }
        true
    }

    fn apply_vertex_plan(&mut self, rim: &mut RimInfo, plan: VertexPlan) -> Option<VertexId> {
        match plan {
            VertexPlan::Existing(v) => Some(v),
            VertexPlan::AddToClosed { edge_id, point, t0 } => {
                let point_id = self.mint_point(point)?;
                let vertex_id = self.mint_vertex(point_id)?;
                let interval = ParameterInterval::new([t0, t0 + TAU]).ok()?;
                if let Some(&eidx) = self.edge_index.get(edge_id.as_str()) {
                    self.edges[eidx].ends =
                        Some(EdgeEnds::new(vertex_id.clone(), vertex_id.clone()));
                    self.edges[eidx].set_param_range(Some(interval));
                    if self.overridden_edges.contains(edge_id.as_str()) {
                        self.touched_edges.insert(edge_id.as_str().to_owned());
                    }
                }
                // Clear pcurves on coedges using this edge so parameter origins do not drift.
                if let Some(uses) = self.edge_coedges.get(edge_id.as_str()).cloned() {
                    for cid in uses {
                        if let Some(&cidx) = self.coedge_index.get(cid.as_str()) {
                            self.coedges[cidx].pcurves.clear();
                            if self.overridden_coedges.contains(cid.as_str()) {
                                self.touched_coedges.insert(cid.as_str().to_owned());
                            }
                        }
                    }
                }
                Some(vertex_id)
            }
            VertexPlan::SplitEdge {
                edge_id,
                curve_id,
                start_vertex,
                end_vertex,
                point,
                range1,
                range2,
            } => {
                let point_id = self.mint_point(point)?;
                let v_seam = self.mint_vertex(point_id)?;
                let r1 = ParameterInterval::new(range1).ok()?;
                let r2 = ParameterInterval::new(range2).ok()?;
                let e1 = self.mint_edge(
                    EdgeCarrier::Bounded(curve_id.clone(), r1),
                    Some(EdgeEnds::new(start_vertex, v_seam.clone())),
                )?;
                let e2 = self.mint_edge(
                    EdgeCarrier::Bounded(curve_id, r2),
                    Some(EdgeEnds::new(v_seam.clone(), end_vertex)),
                )?;

                // Collect every active coedge referencing `edge_id` across ALL faces.
                let active_uses: Vec<CoedgeId> = self
                    .edge_coedges
                    .remove(edge_id.as_str())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|cid| !self.removed_coedges.contains(cid.as_str()))
                    .collect();

                let mut e1_coedges = Vec::with_capacity(active_uses.len());
                let mut e2_coedges = Vec::with_capacity(active_uses.len());
                // Map old coedge ID -> replacement pair in owning loop traversal order.
                let mut replacements: BTreeMap<String, [CoedgeId; 2]> = BTreeMap::new();

                for old_cid in &active_uses {
                    let (owner_loop, sense) = {
                        let c = self.get_coedge(old_cid)?;
                        (c.owner_loop.clone(), c.sense)
                    };
                    let c1 = self.mint_coedge(owner_loop.clone(), &e1, sense, old_cid.clone())?;
                    let c2 = self.mint_coedge(owner_loop.clone(), &e2, sense, old_cid.clone())?;
                    e1_coedges.push(c1.clone());
                    e2_coedges.push(c2.clone());
                    let pair = match sense {
                        Sense::Forward => [c1, c2],
                        Sense::Reversed => [c2, c1],
                    };
                    replacements.insert(old_cid.as_str().to_owned(), pair.clone());

                    // Replace `old_cid` in its owning loop (on BOTH the round face
                    // AND any neighbour face sharing this rim!).
                    if let Some(&lidx) = self.loop_index.get(owner_loop.as_str()) {
                        if let LoopBoundary::Ring(ref ring) = self.loops[lidx].boundary {
                            let mut next_coedges = Vec::with_capacity(ring.coedges().len() + 1);
                            for member in ring.coedges() {
                                if member == old_cid {
                                    next_coedges.extend(pair.iter().cloned());
                                } else {
                                    next_coedges.push(member.clone());
                                }
                            }
                            if let Ok(new_ring) = LoopRing::new(next_coedges, Vec::new()) {
                                self.loops[lidx].boundary = LoopBoundary::Ring(new_ring);
                            }
                        }
                    }

                    self.removed_coedges.insert(old_cid.as_str().to_owned());
                    if self.overridden_coedges.contains(old_cid.as_str()) {
                        self.touched_coedges.insert(old_cid.as_str().to_owned());
                    }
                }

                // Wire closed radial_next cycles for both split edges.
                link_radial_cycle(&mut self.coedges, &self.coedge_index, &e1_coedges);
                link_radial_cycle(&mut self.coedges, &self.coedge_index, &e2_coedges);

                // Remove the replaced original edge.
                self.removed_edges.insert(edge_id.as_str().to_owned());
                if self.overridden_edges.contains(edge_id.as_str()) {
                    self.touched_edges.insert(edge_id.as_str().to_owned());
                }

                // Update `rim.coedges` in place to match the updated loop.
                let mut updated = Vec::with_capacity(rim.coedges.len() + 1);
                for cid in &rim.coedges {
                    if let Some(pair) = replacements.get(cid.as_str()) {
                        updated.extend(pair.iter().cloned());
                    } else {
                        updated.push(cid.clone());
                    }
                }
                rim.coedges = updated;
                Some(v_seam)
            }
        }
    }

    fn rotate_rim_to_vertex(
        &self,
        coedges: &[CoedgeId],
        vertex: &VertexId,
    ) -> Option<Vec<CoedgeId>> {
        let pos = coedges.iter().position(|cid| {
            let Some(c) = self.get_coedge(cid) else {
                return false;
            };
            let Some(e) = self.get_edge(&c.edge) else {
                return false;
            };
            let Some(ends) = e.ends.as_ref() else {
                return false;
            };
            let (start, _) = ends.along(c.sense);
            start == vertex
        })?;
        let mut rotated = Vec::with_capacity(coedges.len());
        rotated.extend(coedges[pos..].iter().cloned());
        rotated.extend(coedges[..pos].iter().cloned());
        Some(rotated)
    }
}

enum VertexPlan {
    Existing(VertexId),
    AddToClosed {
        edge_id: EdgeId,
        point: Point3,
        t0: f64,
    },
    SplitEdge {
        edge_id: EdgeId,
        curve_id: CurveId,
        start_vertex: VertexId,
        end_vertex: VertexId,
        point: Point3,
        range1: [f64; 2],
        range2: [f64; 2],
    },
}

fn link_radial_cycle(
    coedges: &mut [Coedge],
    coedge_index: &HashMap<String, usize>,
    cycle: &[CoedgeId],
) {
    let n = cycle.len();
    for i in 0..n {
        let next = cycle[(i + 1) % n].clone();
        if let Some(&idx) = coedge_index.get(cycle[i].as_str()) {
            coedges[idx].radial_next = next;
        }
    }
}

fn scale_vec(v: Vector3, s: f64) -> Vector3 {
    Vector3::new(v.x * s, v.y * s, v.z * s)
}

fn add_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn normalize(v: Vector3) -> Option<Vector3> {
    let n = v.norm();
    if !n.is_finite() || n <= 1.0e-15 {
        return None;
    }
    Some(scale_vec(v, 1.0 / n))
}

fn circle_param(circle: &CircleCurve, point: Point3) -> f64 {
    let v = point.vector_from(circle.center().get());
    let x = *circle.frame().reference().as_raw();
    let y = circle.frame().axis().as_raw().cross(x);
    v.dot(y).portable_atan2(v.dot(x)).rem_euclid(TAU)
}

fn circle_point(circle: &CircleCurve, param: f64) -> Point3 {
    let x_dir = *circle.frame().reference().as_raw();
    let y_dir = circle.frame().axis().as_raw().cross(x_dir);
    let (sin_t, cos_t) = param.portable_sin_cos();
    let radius = circle.radius().get();
    circle.center().get().translated(
        add_vec(scale_vec(x_dir, cos_t), scale_vec(y_dir, sin_t)),
        radius,
    )
}
