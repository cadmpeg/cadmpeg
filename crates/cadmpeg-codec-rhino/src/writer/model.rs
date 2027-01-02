use cadmpeg_ir::codec::write::required_edge_ends;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::record_invalid;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{
    nurbs::{NurbsCurve, NurbsSurface},
    pcurve::Pcurve,
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::planar::rings::ChordLoop;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::topology::loop_order::open_joints;
use cadmpeg_ir::topology::radial_rings;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, LoopBoundaryRole, Sense, Vertex,
};

use crate::loss::RhinoLossCode;

use super::trims::{validate_singular_trim, validate_trim, TrimEnd};
use super::{
    admit_pcurve, check_frame, check_nurbs_curve, check_nurbs_surface, close_point,
    generated_projected_brep_c2_curve, per_axis_close, singular_trim_iso, stated_write_tolerance,
    EPS_WRITE_DEGENERATE,
};

pub(super) struct WritableModel<'a> {
    pub(super) body: &'a Body,
    pub(super) vertices: Vec<WritableVertex<'a>>,
    pub(super) edges: Vec<WritableEdge<'a>>,
    pub(super) coedges: Vec<WritableCoedge<'a>>,
    pub(super) loops: Vec<WritableLoop<'a>>,
    pub(super) faces: Vec<WritableFace<'a>>,
    pub(super) surfaces: Vec<WritableFaceSurface<'a>>,
    pub(super) losses: Vec<LossNote>,
    pub(super) trim_misses: Vec<TrimMiss>,
}

pub(super) struct TrimMiss {
    pub(super) face: String,
    pub(super) reason: String,
}

/// The trims of one conversion of a scope that were measured against their
/// edges, so that writing the scope again without some faces measures the rest
/// once.
#[derive(Default)]
pub(super) struct TrimChecks {
    /// The faces that a miss leaves out.
    refusable: BTreeSet<String>,
    met: RefCell<HashSet<String>>,
}

impl TrimChecks {
    pub(super) fn new(refusable: BTreeSet<String>) -> Self {
        Self {
            refusable,
            met: RefCell::default(),
        }
    }

    pub(super) fn forget(&mut self) {
        self.met.get_mut().clear();
    }

    fn check(
        &self,
        coedge: &Coedge,
        measure: impl FnOnce() -> Result<Option<String>, CodecError>,
    ) -> Result<Option<String>, CodecError> {
        if self.met.borrow().contains(coedge.id.as_str()) {
            return Ok(None);
        }
        let finding = measure()?;
        if finding.is_none() {
            self.met.borrow_mut().insert(coedge.id.as_str().to_owned());
        }
        Ok(finding)
    }

    fn miss(&self, face: &Face, coedge: &Coedge, finding: &str) -> Option<TrimMiss> {
        let face = face.id.as_str();
        self.refusable.contains(face).then(|| TrimMiss {
            face: face.to_owned(),
            reason: format!("edge {}: {finding}", coedge.edge.as_str()),
        })
    }
}

pub(super) struct WritableVertex<'a> {
    pub(super) source: &'a Vertex,
    pub(super) point: Point3,
    pub(super) tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
}

impl WritableVertex<'_> {
    fn source_trim_end(&self, tolerance: f64) -> TrimEnd {
        TrimEnd {
            point: self.point,
            reach: self
                .source
                .tolerance
                .map_or(tolerance, |own| own.get().max(tolerance)),
        }
    }

    fn trim_end(&self, tolerance: f64) -> TrimEnd {
        TrimEnd {
            point: self.point,
            reach: self
                .tolerance
                .map_or(tolerance, |own| own.get().max(tolerance)),
        }
    }
}

pub(super) struct WritableEdge<'a> {
    pub(super) source: &'a Edge,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) domain: [FiniteReal; 2],
    pub(super) curve_id: &'a str,
    pub(super) curve: WritableEdgeCurve<'a>,
    pub(super) uses: Vec<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum WritableEdgeCurve<'a> {
    Line(cadmpeg_ir::geometry::analytic::LineCurve),
    Nurbs(&'a NurbsCurve),
}

impl WritableEdgeCurve<'_> {
    pub(super) fn point(
        self,
        ctx: &DecodeContext<'_>,
        parameter: FiniteReal,
    ) -> Result<cadmpeg_ir::scalar::FinitePoint3, cadmpeg_ir::eval::EvaluationFailure<Point3>> {
        match self {
            Self::Line(line) => cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                &CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                parameter.get(),
            ),
            Self::Nurbs(nurbs) => cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                nurbs,
                cadmpeg_ir::eval::map_nurbs_curve_parameter(nurbs, parameter)
                    .ok_or(cadmpeg_ir::eval::EvaluationFailure::NoValue)?
                    .get(),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TrimEdge {
    Edge(usize),
    Singular(usize),
}

pub(super) struct WritableCoedge<'a> {
    pub(super) source: &'a Coedge,
    pub(super) edge: TrimEdge,
    pub(super) owner_loop: usize,
    radial_next: usize,
    /// Whether the trim runs against its edge. A 3DM loop runs
    /// counterclockwise in its surface's parameters, so the trim runs the
    /// coedge's way on a forward face and the other way on a reversed face.
    pub(super) reversed: bool,
    pub(super) c2: ([u8; 16], Vec<u8>),
    pub(super) domain: [f64; 2],
    pub(super) fit_tolerance: f64,
    pub(super) iso: i32,
}

pub(super) struct WritablePcurve<'a> {
    pub(super) source: &'a Pcurve,
    pub(super) payload: ([u8; 16], Vec<u8>),
    pub(super) domain_extent_points: Vec<cadmpeg_ir::math::Point2>,
    pub(super) domain: [f64; 2],
    pub(super) reversed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResolvedLoopRole {
    Outer,
    Inner,
}

pub(super) struct WritableLoop<'a> {
    pub(super) source: &'a Loop,
    pub(super) face: usize,
    pub(super) coedges: Vec<usize>,
    pub(super) role: ResolvedLoopRole,
}

pub(super) struct WritableFace<'a> {
    pub(super) source: &'a Face,
    pub(super) surface: usize,
    pub(super) loops: Vec<usize>,
}

pub(super) struct WritableObjectCurve<'a> {
    geometry: ObjectCurveGeometry<'a>,
}

enum ObjectCurveGeometry<'a> {
    Circle(&'a cadmpeg_ir::geometry::analytic::CircleCurve, [f64; 2]),
    Line {
        from: Point3,
        to: Point3,
        domain: [f64; 2],
    },
    Nurbs(std::borrow::Cow<'a, NurbsCurve>),
}

impl<'a> WritableObjectCurve<'a> {
    pub(super) fn try_new(curve: &'a cadmpeg_ir::geometry::Curve) -> Result<Self, CodecError> {
        let geometry = match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                check_frame(curve.id.as_str(), *circle.frame(), "circle")?;
                let range = curve
                    .parameter_range
                    .map_or([0.0, std::f64::consts::TAU], |range| {
                        FiniteReal::raw_array(range.finite_endpoints())
                    });
                let span = range[1] - range[0];
                if !(span > 0.0 && span <= std::f64::consts::TAU) {
                    return Err(CodecError::NotImplemented(format!(
                        "circle {} has a parameter range that is not an arc of at most one turn",
                        curve.id.as_str()
                    )));
                }
                ObjectCurveGeometry::Circle(circle, range)
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                let range = curve.parameter_range.ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "line {} states no parameter range, and 3DM holds no unbounded line",
                        curve.id.as_str()
                    ))
                })?;
                let domain = FiniteReal::raw_array(range.finite_endpoints());
                let origin = line.origin().get();
                let direction = *line.direction().as_raw();
                let at = |parameter: f64| {
                    Point3::new(
                        origin.x + direction.x * parameter,
                        origin.y + direction.y * parameter,
                        origin.z + direction.z * parameter,
                    )
                };
                ObjectCurveGeometry::Line {
                    from: at(domain[0]),
                    to: at(domain[1]),
                    domain,
                }
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)) => {
                let nurbs = polyline.to_nurbs().map_err(|error| {
                    CodecError::NotImplemented(format!(
                        "polyline {} has no degree-1 NURBS form: {error}",
                        curve.id.as_str()
                    ))
                })?;
                check_nurbs_curve(curve.id.as_str(), &nurbs)?;
                ObjectCurveGeometry::Nurbs(std::borrow::Cow::Owned(nurbs))
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                check_nurbs_curve(curve.id.as_str(), nurbs)?;
                ObjectCurveGeometry::Nurbs(std::borrow::Cow::Borrowed(nurbs))
            }
            CurveGeometry::Solved(solved) => {
                let range = match (curve.parameter_range, solved) {
                    (Some(range), _) => FiniteReal::raw_array(range.finite_endpoints()),
                    (None, SolvedCurveGeometry::Ellipse(_)) => [0.0, std::f64::consts::TAU],
                    (None, _) => {
                        return Err(CodecError::NotImplemented(format!(
                            "curve {} states no parameter range, and 3DM holds no unbounded \
                             curve",
                            curve.id.as_str()
                        )))
                    }
                };
                let nurbs = super::convert::curve_nurbs(solved, range).map_err(|reason| {
                    CodecError::NotImplemented(format!(
                        "curve {} has no NURBS form the writer builds: {reason}",
                        curve.id.as_str()
                    ))
                })?;
                check_nurbs_curve(curve.id.as_str(), &nurbs)?;
                ObjectCurveGeometry::Nurbs(std::borrow::Cow::Owned(nurbs))
            }
            CurveGeometry::Procedural { .. } => {
                return Err(CodecError::NotImplemented(format!(
                    "Rhino writer cannot represent curve {} as a native object",
                    curve.id.as_str()
                )))
            }
        };
        Ok(Self { geometry })
    }

    pub(super) fn payload(&self) -> Result<([u8; 16], Vec<u8>), CodecError> {
        Ok(match &self.geometry {
            ObjectCurveGeometry::Line { from, to, domain } => (
                super::LINE_CLASS,
                super::bounded_line_payload(
                    [from.x, from.y, from.z],
                    [to.x, to.y, to.z],
                    *domain,
                    3,
                )?,
            ),
            ObjectCurveGeometry::Circle(circle, range) => {
                let center = circle.center().get();
                let axis = circle.frame().axis().as_raw();
                let ref_direction = circle.frame().reference().as_raw();
                let radius = circle.radius().get();
                (
                    super::ARC_CLASS,
                    super::circle_payload(center, *axis, *ref_direction, radius, *range)?,
                )
            }
            ObjectCurveGeometry::Nurbs(nurbs) => {
                (super::NURBS_CURVE_CLASS, super::nurbs_curve_payload(nurbs)?)
            }
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum WritableFaceSurface<'a> {
    Plane {
        origin: Point3,
        normal: Vector3,
        u_axis: Vector3,
    },
    Nurbs {
        surface: &'a NurbsSurface,
        pole_count: i32,
    },
}

impl<'a> WritableFaceSurface<'a> {
    pub(super) fn try_new(surface: &'a cadmpeg_ir::geometry::Surface) -> Result<Self, CodecError> {
        match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => {
                let origin = plane.origin().get();
                let normal = plane.frame().axis().as_raw();
                let u_axis = plane.frame().reference().as_raw();
                check_frame(surface.id.as_str(), *plane.frame(), "plane")?;
                Ok(Self::Plane {
                    origin,
                    normal: *normal,
                    u_axis: *u_axis,
                })
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                let pole_count = check_nurbs_surface(surface.id.as_str(), nurbs)?;
                Ok(Self::Nurbs {
                    surface: nurbs,
                    pole_count,
                })
            }
            _ => Err(CodecError::NotImplemented(format!(
                "surface {} is not a plane or NURBS patch",
                surface.id.as_str(),
            ))),
        }
    }

    pub(super) fn payload(self) -> Result<([u8; 16], Vec<u8>), CodecError> {
        Ok(match self {
            Self::Plane {
                origin,
                normal,
                u_axis,
            } => (
                super::PLANE_SURFACE_CLASS,
                super::plane_surface_payload(origin, normal, u_axis)?,
            ),
            Self::Nurbs {
                surface,
                pole_count,
            } => (
                super::NURBS_SURFACE_CLASS,
                super::nurbs_surface_payload(surface, pole_count)?,
            ),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    SingleFace,
    MultiFace,
}

fn positions<'a>(
    ids: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<&'a str, usize>, CodecError> {
    let mut positions = BTreeMap::new();
    for (position, id) in ids.enumerate() {
        if positions.insert(id, position).is_some() {
            return Err(CodecError::malformed(format_args!(
                "duplicate topology identifier {id}"
            )));
        }
    }
    Ok(positions)
}

fn first_positions<'a>(ids: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, usize> {
    let mut positions = BTreeMap::new();
    for (position, id) in ids.enumerate() {
        positions.entry(id).or_insert(position);
    }
    positions
}

fn resolve(positions: &BTreeMap<&str, usize>, id: &str) -> Result<usize, CodecError> {
    positions
        .get(id)
        .copied()
        .ok_or_else(|| CodecError::malformed(format_args!("topology reference {id} is missing")))
}

impl<'a> WritableModel<'a> {
    pub(super) fn try_new(
        ctx: &DecodeContext<'_>,
        ir: &'a CadIr,
        trims: &TrimChecks,
        write_face_colors: bool,
    ) -> Result<Self, CodecError> {
        let model = &ir.model;
        let geometry = &ir.geometry;
        let Some(body) = geometry
            .bodies
            .iter()
            .find(|body| matches!(body.kind, BodyKind::Sheet | BodyKind::Solid))
        else {
            return Err(CodecError::NotImplemented(
                "body topology is not a writable Brep".into(),
            ));
        };
        let edge_count = geometry.coedges.len();
        let singular_count = geometry
            .edges
            .iter()
            .filter(|edge| super::is_singular_edge(edge))
            .count();
        let layout = if body.kind != BodyKind::Solid
            && geometry.faces.len() == 1
            && !geometry.loops.is_empty()
            && geometry.edges.len() == edge_count
            && geometry.vertices.len() == edge_count
            && geometry.points.len() == edge_count
            && geometry.curves.len() == edge_count
            && geometry.surfaces.len() == 1
        {
            Layout::SingleFace
        } else {
            Layout::MultiFace
        };
        let invalid_counts = layout == Layout::MultiFace
            && (geometry.faces.is_empty()
                || geometry.loops.len() < geometry.faces.len()
                || geometry.edges.is_empty()
                || geometry.vertices.is_empty()
                || geometry.points.len() != geometry.vertices.len()
                || geometry.curves.len() != geometry.edges.len() - singular_count
                || geometry.surfaces.len() != geometry.faces.len());
        if geometry.bodies.len() != 1
            || geometry.regions.len() != 1
            || geometry.shells.len() != 1
            || !model.tessellations.is_empty()
            || invalid_counts
        {
            return Err(CodecError::NotImplemented(
                "Brep writing requires one shell with one carrier for each face and edge".into(),
            ));
        }
        let shells = geometry.child_lists().complete_body_shells(&body.id);
        if shells.is_none_or(|regions| regions.len() != 1) {
            return Err(CodecError::NotImplemented(
                "Brep writing requires a body that states every region, shell, face, and loop"
                    .into(),
            ));
        }
        if body.transform.is_some() {
            return Err(CodecError::NotImplemented(
                "Brep body placement is not writable".into(),
            ));
        }
        let region = &geometry.regions[0];
        let shell = &geometry.shells[0];
        if region.body != body.id
            || !region.stated_shells().eq(std::iter::once(&shell.id))
            || shell.region != region.id
            || geometry.faces.iter().any(|face| face.shell != shell.id)
            || !shell.members.is_empty()
        {
            return Err(CodecError::Malformed(
                "Brep ownership graph is inconsistent".into(),
            ));
        }
        let original_coedges = positions(geometry.coedges.iter().map(|coedge| coedge.id.as_str()))?;
        let original_edges = positions(geometry.edges.iter().map(|edge| edge.id.as_str()))?;
        let original_vertices =
            positions(geometry.vertices.iter().map(|vertex| vertex.id.as_str()))?;
        let mut ordered_coedges = Vec::new();
        let mut ordered_edges = Vec::new();
        let mut ordered_vertices = Vec::new();
        match layout {
            Layout::SingleFace => {
                let original_loops =
                    positions(geometry.loops.iter().map(|loop_| loop_.id.as_str()))?;
                let boundary = geometry.faces[0].loops.boundary().ok_or_else(|| {
                    CodecError::Malformed("single-face loop membership is inconsistent".into())
                })?;
                if boundary.len() != geometry.loops.len() {
                    return Err(CodecError::Malformed(
                        "single-face loop membership is inconsistent".into(),
                    ));
                }
                let mut seen_loops = BTreeSet::new();
                let mut used_edges = BTreeSet::new();
                let mut used_vertices = BTreeSet::new();
                for id in boundary {
                    if !seen_loops.insert(id.as_str()) {
                        return Err(CodecError::Malformed(
                            "single-face loop membership is inconsistent".into(),
                        ));
                    }
                    let loop_ = &geometry.loops[resolve(&original_loops, id.as_str())?];
                    for id in loop_.coedges() {
                        let coedge = &geometry.coedges[resolve(&original_coedges, id.as_str())?];
                        let edge = &geometry.edges[resolve(&original_edges, coedge.edge.as_str())?];
                        if !used_edges.insert(edge.id.as_str()) {
                            return Err(CodecError::NotImplemented(
                                "single-face Brep cannot reuse an edge in one loop".into(),
                            ));
                        }
                        let ends = required_edge_ends("Rhino", edge)?;
                        let start = if coedge.sense == Sense::Forward {
                            &ends.start
                        } else {
                            &ends.end
                        };
                        let vertex =
                            &geometry.vertices[resolve(&original_vertices, start.as_str())?];
                        if !used_vertices.insert(vertex.id.as_str()) {
                            return Err(CodecError::Malformed(
                                "single-face Brep loop has repeated traversal vertices".into(),
                            ));
                        }
                        ordered_coedges.push(coedge);
                        ordered_edges.push(edge);
                        ordered_vertices.push(vertex);
                    }
                }
            }
            Layout::MultiFace => {
                ordered_coedges.extend(&geometry.coedges);
                ordered_edges.extend(&geometry.edges);
                ordered_vertices.extend(&geometry.vertices);
            }
        }
        let vertex_positions = positions(ordered_vertices.iter().map(|vertex| vertex.id.as_str()))?;
        let (singular_edges, ordered_edges): (Vec<&Edge>, Vec<&Edge>) = ordered_edges
            .into_iter()
            .partition(|edge| super::is_singular_edge(edge));
        let mut singular = BTreeMap::new();
        for edge in singular_edges {
            let vertex = resolve(
                &vertex_positions,
                required_edge_ends("Rhino", edge)?.start.as_str(),
            )?;
            singular.insert(edge.id.as_str(), (vertex, edge));
        }
        let edge_positions = positions(ordered_edges.iter().map(|edge| edge.id.as_str()))?;
        let coedge_positions = positions(ordered_coedges.iter().map(|coedge| coedge.id.as_str()))?;
        let loop_positions = positions(geometry.loops.iter().map(|loop_| loop_.id.as_str()))?;
        let face_positions = positions(geometry.faces.iter().map(|face| face.id.as_str()))?;
        let surface_positions =
            positions(geometry.surfaces.iter().map(|surface| surface.id.as_str()))?;
        let point_positions =
            first_positions(geometry.points.iter().map(|point| point.id.as_str()));
        let curve_positions =
            first_positions(geometry.curves.iter().map(|curve| curve.id.as_str()));
        let pcurve_positions =
            first_positions(geometry.pcurves.iter().map(|pcurve| pcurve.id.as_str()));
        let mut vertices = ordered_vertices
            .into_iter()
            .map(|vertex| {
                let point = point_positions
                    .get(vertex.point.as_str())
                    .map(|position| &geometry.points[*position])
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "point {} is missing",
                            vertex.point.as_str()
                        ))
                    })?;
                Ok(WritableVertex {
                    source: vertex,
                    point: point.position().get(),
                    tolerance: vertex.tolerance,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let mut findings = Vec::new();
        let mut trim_misses = Vec::new();
        let mut edges = Vec::new();
        let mut used_curves = BTreeSet::new();
        let mut widened_tolerances: Vec<Option<cadmpeg_ir::scalar::PositiveLength>> =
            vec![None; vertices.len()];
        for edge in ordered_edges {
            let curve_id = edge.curve().ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "edge {} has no writable curve",
                    edge.id.as_str()
                ))
            })?;
            let curve = curve_positions
                .get(curve_id.as_str())
                .map(|position| &geometry.curves[*position])
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("curve {} is missing", curve_id.as_str()))
                })?;
            used_curves.insert(curve_id.as_str());
            let domain = edge
                .param_range()
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "edge {} has no parameter range",
                        edge.id.as_str()
                    ))
                })?
                .finite_components();
            let [lo, hi] = FiniteReal::raw_array(domain);
            if lo == hi {
                return Err(CodecError::NotImplemented(format!(
                    "edge {} has a zero-length parameter range",
                    edge.id.as_str()
                )));
            }
            let (geometry, expected_start, expected_end) = match &curve.geometry {
                CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => {
                    let origin = line.origin().get();
                    let direction = *line.direction().as_raw();
                    if !direction.is_unit_within(EPS_WRITE_DEGENERATE) {
                        return Err(CodecError::NotImplemented(format!(
                            "edge {} line parameterization exceeds Rhino's unit-direction bound",
                            edge.id.as_str()
                        )));
                    }
                    (
                        WritableEdgeCurve::Line(*line),
                        Point3::new(
                            origin.x + direction.x * lo,
                            origin.y + direction.y * lo,
                            origin.z + direction.z * lo,
                        ),
                        Point3::new(
                            origin.x + direction.x * hi,
                            origin.y + direction.y * hi,
                            origin.z + direction.z * hi,
                        ),
                    )
                }
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
                    check_nurbs_curve(curve.id.as_str(), nurbs)?;
                    let count = nurbs.control_points().len();
                    if nurbs.periodic()
                        || [
                            nurbs.knots()[usize::try_from(nurbs.degree()).map_err(|_| {
                                CodecError::Malformed("Rhino count exceeds address space".into())
                            })?],
                            nurbs.knots()[count],
                        ] != [lo, hi]
                    {
                        return Err(CodecError::NotImplemented(format!(
                            "edge {} requires a nonperiodic full-domain NURBS curve",
                            edge.id.as_str()
                        )));
                    }
                    let geometry = WritableEdgeCurve::Nurbs(nurbs);
                    let expected_start =
                        geometry
                            .point(ctx, domain[0])
                            .map_err(|failure| match failure {
                                cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit) => {
                                    CodecError::ResourceLimit(limit)
                                }
                                cadmpeg_ir::eval::EvaluationFailure::NoValue
                                | cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)
                                | cadmpeg_ir::eval::EvaluationFailure::WorkExhausted => {
                                    CodecError::malformed(format_args!(
                                        "edge {} curve has no finite start point",
                                        edge.id.as_str()
                                    ))
                                }
                            })?;
                    let expected_end =
                        geometry
                            .point(ctx, domain[1])
                            .map_err(|failure| match failure {
                                cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit) => {
                                    CodecError::ResourceLimit(limit)
                                }
                                cadmpeg_ir::eval::EvaluationFailure::NoValue
                                | cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)
                                | cadmpeg_ir::eval::EvaluationFailure::WorkExhausted => {
                                    CodecError::malformed(format_args!(
                                        "edge {} curve has no finite end point",
                                        edge.id.as_str()
                                    ))
                                }
                            })?;
                    (geometry, expected_start.get(), expected_end.get())
                }
                _ => {
                    return Err(CodecError::NotImplemented(format!(
                        "edge curve {} is not a line or NURBS curve",
                        curve.id.as_str()
                    )))
                }
            };
            let ends = required_edge_ends("Rhino", edge)?;
            let start = resolve(&vertex_positions, ends.start.as_str())?;
            let end = resolve(&vertex_positions, ends.end.as_str())?;
            let tolerance = stated_write_tolerance(edge.tolerance, ir);
            let mut invalid = false;
            for (vertex, expected) in [(start, expected_start), (end, expected_end)] {
                let trim_end = vertices[vertex].source_trim_end(tolerance);
                if close_point(trim_end.point, expected, trim_end.reach) {
                    continue;
                }
                if per_axis_close(trim_end.point, expected, trim_end.reach) {
                    let distance = trim_end.point.distance(expected);
                    if let Some(widened) = cadmpeg_ir::scalar::PositiveLength::new(distance) {
                        if widened_tolerances[vertex]
                            .is_none_or(|current| widened.get() > current.get())
                        {
                            widened_tolerances[vertex] = Some(widened);
                        }
                    }
                    findings.push(RhinoLossCode::VertexToleranceWidened.note(format!(
                        "vertex {} tolerance widened from {} to {} mm to match edge {} curve {}",
                        vertices[vertex].source.id.as_str(),
                        trim_end.reach,
                        distance,
                        edge.id.as_str(),
                        curve.id.as_str()
                    )));
                } else {
                    invalid = true;
                    break;
                }
            }
            if invalid {
                findings.push(record_invalid(
                    EntityKind::Edge,
                    format!(
                        "edge {} endpoints disagree with its curve {}",
                        edge.id.as_str(),
                        curve.id.as_str()
                    ),
                ));
            }
            edges.push(WritableEdge {
                source: edge,
                start,
                end,
                domain,
                curve_id: curve.id.as_str(),
                curve: geometry,
                uses: Vec::new(),
            });
        }
        for (vertex, widened) in vertices.iter_mut().zip(widened_tolerances) {
            if let Some(widened) = widened {
                if vertex
                    .tolerance
                    .is_none_or(|current| widened.get() > current.get())
                {
                    vertex.tolerance = Some(widened);
                }
            }
        }
        if layout == Layout::MultiFace && used_curves.len() != geometry.curves.len() {
            return Err(CodecError::NotImplemented(
                "Brep requires one distinct curve per edge".into(),
            ));
        }
        let surfaces = geometry
            .surfaces
            .iter()
            .map(WritableFaceSurface::try_new)
            .collect::<Result<Vec<_>, _>>()?;
        for surface in &surfaces {
            if let WritableFaceSurface::Nurbs { surface: nurbs, .. } = surface {
                if nurbs.u_periodic() || nurbs.v_periodic() {
                    return Err(CodecError::NotImplemented(
                        "Brep patch surface must be nonperiodic".into(),
                    ));
                }
            }
        }
        let mut used_surfaces = BTreeSet::new();
        let mut owned_loops = BTreeSet::new();
        let faces = geometry
            .faces
            .iter()
            .map(|face| {
                let boundary = face.loops.boundary().filter(|loops| !loops.is_empty());
                if face.shell != shell.id
                    || boundary.is_none()
                    || !used_surfaces.insert(face.surface.as_str())
                {
                    return Err(CodecError::NotImplemented(format!(
                        "face {} has unsupported ownership or shared surface state",
                        face.id.as_str()
                    )));
                }
                let loops = boundary
                    .into_iter()
                    .flatten()
                    .map(|id| {
                        if !owned_loops.insert(id.as_str()) {
                            return Err(CodecError::malformed(format_args!(
                                "loop {} has multiple face owners",
                                id.as_str()
                            )));
                        }
                        resolve(&loop_positions, id.as_str())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(WritableFace {
                    source: face,
                    surface: resolve(&surface_positions, face.surface.as_str())?,
                    loops,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        if owned_loops.len() != geometry.loops.len() {
            return Err(CodecError::NotImplemented(
                "Brep contains orphan loops".into(),
            ));
        }
        let mut owned_coedges = BTreeSet::new();
        let mut loop_roles = Vec::with_capacity(geometry.loops.len());
        let mut loops = geometry
            .loops
            .iter()
            .map(|loop_| {
                let face = resolve(&face_positions, loop_.face.as_str())?;
                if !faces[face].source.loops.contains(&loop_.id) || loop_.coedges().is_empty() {
                    return Err(CodecError::malformed(format_args!(
                        "loop {} ownership or boundary is invalid",
                        loop_.id.as_str()
                    )));
                }
                let mut coedges = loop_
                    .coedges()
                    .iter()
                    .map(|id| {
                        if !owned_coedges.insert(id.as_str()) {
                            return Err(CodecError::malformed(format_args!(
                                "coedge {} has multiple owners",
                                id.as_str()
                            )));
                        }
                        resolve(&coedge_positions, id.as_str())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if faces[face].source.sense == Sense::Reversed {
                    coedges.reverse();
                }
                let declared = faces[face].source.loop_role(&loop_.id);
                loop_roles.push(declared);
                let role = match declared {
                    LoopBoundaryRole::Inner => ResolvedLoopRole::Inner,
                    LoopBoundaryRole::Outer | LoopBoundaryRole::Unspecified => {
                        ResolvedLoopRole::Outer
                    }
                };
                Ok(WritableLoop {
                    source: loop_,
                    face,
                    coedges,
                    role,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let mut faces = faces;
        let face_needs_uv_roles = faces
            .iter()
            .map(|face| {
                face.loops.len() >= 2
                    && face
                        .loops
                        .iter()
                        .any(|&loop_idx| loop_roles[loop_idx] == LoopBoundaryRole::Unspecified)
            })
            .collect::<Vec<_>>();
        let mut coedge_uvs: Vec<Option<Vec<cadmpeg_ir::math::Point2>>> = Vec::new();
        let mut coedge_runs: Vec<ChordRun> = Vec::new();
        if owned_coedges.len() != geometry.coedges.len() {
            return Err(CodecError::NotImplemented(
                "Brep contains orphan coedges".into(),
            ));
        }
        let mut used_pcurves = BTreeSet::new();
        let edge_samples = edges
            .iter()
            .map(|_| std::cell::OnceCell::new())
            .collect::<Vec<_>>();
        let coedges = ordered_coedges
            .into_iter()
            .map(|coedge| {
                let edge = match singular.get(coedge.edge.as_str()) {
                    Some((vertex, _)) => TrimEdge::Singular(*vertex),
                    None => TrimEdge::Edge(resolve(&edge_positions, coedge.edge.as_str())?),
                };
                let edge_domain = match edge {
                    TrimEdge::Edge(position) => Some(FiniteReal::raw_array(edges[position].domain)),
                    TrimEdge::Singular(_) => None,
                };
                let owner_loop = resolve(&loop_positions, coedge.owner_loop.as_str())?;
                if !loops[owner_loop].source.coedges().contains(&coedge.id) {
                    return Err(CodecError::malformed(format_args!(
                        "coedge {} ownership is inconsistent",
                        coedge.id.as_str()
                    )));
                }
                let face_index = loops[owner_loop].face;
                let need_uv = face_needs_uv_roles[face_index];
                let face_reversed = faces[face_index].source.sense == Sense::Reversed;
                let reversed = (coedge.sense == Sense::Reversed) != face_reversed;
                let pcurve = match coedge.pcurves.as_slice() {
                    [] => None,
                    [use_] => {
                        let id = &use_.pcurve;
                        if !used_pcurves.insert(id.as_str()) {
                            return Err(CodecError::NotImplemented(format!(
                                "pcurve {} is shared by multiple coedges",
                                id.as_str()
                            )));
                        }
                        let pcurve = pcurve_positions
                            .get(id.as_str())
                            .map(|position| &geometry.pcurves[*position])
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "pcurve {} is missing",
                                    id.as_str()
                                ))
                            })?;
                        let against_coedge = use_.parameter_range.is_some_and(|range| {
                            let [start, end] = range.endpoints();
                            start > end
                        });
                        Some(admit_pcurve(
                            edge_domain,
                            use_,
                            pcurve,
                            against_coedge != face_reversed,
                        )?)
                    }
                    _ => {
                        return Err(CodecError::NotImplemented(format!(
                            "coedge {} has multiple pcurve uses; Rhino stores one trim C2 carrier",
                            coedge.id.as_str()
                        )))
                    }
                };
                let fit_tolerance = pcurve
                    .as_ref()
                    .and_then(|pcurve| pcurve.source.fit_tolerance())
                    .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
                let face = &faces[loops[owner_loop].face];
                let face_tolerance = stated_write_tolerance(face.source.tolerance, ir);
                let edge = match edge {
                    TrimEdge::Singular(vertex) => {
                        let pcurve = pcurve.ok_or_else(|| {
                            CodecError::NotImplemented(format!(
                                "coedge {} runs along singular edge {} and has no pcurve",
                                coedge.id.as_str(),
                                coedge.edge.as_str(),
                            ))
                        })?;
                        let edge_tolerance = singular
                            .get(coedge.edge.as_str())
                            .and_then(|(_, edge)| edge.tolerance)
                            .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get);
                        let finding = trims.check(coedge, || {
                            validate_singular_trim(
                                ctx,
                                surfaces[face.surface],
                                vertices[vertex].trim_end(face_tolerance.max(edge_tolerance)),
                                &pcurve,
                            )
                        })?;
                        if let Some(finding) = finding {
                            trim_misses.extend(trims.miss(face.source, coedge, &finding));
                            findings.push(record_invalid(EntityKind::Pcurve, finding));
                        }
                        let iso = singular_trim_iso(surfaces[face.surface], &pcurve);
                        let uv_samples = if need_uv {
                            sample_pcurve_uv(ctx, &pcurve)?
                        } else {
                            None
                        };
                        coedge_runs.push(pcurve_run(&pcurve, uv_samples.as_deref()));
                        coedge_uvs.push(uv_samples);
                        return Ok(WritableCoedge {
                            source: coedge,
                            edge: TrimEdge::Singular(vertex),
                            owner_loop,
                            radial_next: resolve(&coedge_positions, coedge.radial_next.as_str())?,
                            reversed,
                            c2: pcurve.payload,
                            domain: pcurve.domain,
                            fit_tolerance,
                            iso,
                        });
                    }
                    TrimEdge::Edge(position) => position,
                };
                let (c2, domain, uv_samples) = if let Some(pcurve) = pcurve {
                    let (from, to) = if reversed {
                        (edges[edge].end, edges[edge].start)
                    } else {
                        (edges[edge].start, edges[edge].end)
                    };
                    let ends = [from, to].map(|vertex| vertices[vertex].trim_end(face_tolerance));
                    let finding = trims.check(coedge, || {
                        validate_trim(
                            ctx,
                            surfaces[face.surface],
                            face_tolerance,
                            &edges[edge],
                            &edge_samples[edge],
                            ends,
                            &pcurve,
                        )
                    })?;
                    if let Some(finding) = finding {
                        let target = super::trims::RecomputeTarget {
                            ctx,
                            face_tolerance,
                            edge: &edges[edge],
                            edge_samples: &edge_samples[edge],
                            ends,
                            reversed,
                            pcurve_id: &pcurve.source.id,
                            need_uv,
                        };
                        let recomputed = match surfaces[face.surface] {
                            WritableFaceSurface::Plane {
                                origin,
                                normal,
                                u_axis,
                            } => {
                                let allowance = cadmpeg_ir::units::binding_allowance(
                                    ir.tolerances.linear,
                                    &[
                                        face.source
                                            .tolerance
                                            .map(cadmpeg_ir::scalar::PositiveLength::get),
                                        edges[edge]
                                            .source
                                            .tolerance
                                            .map(cadmpeg_ir::scalar::PositiveLength::get),
                                    ],
                                );
                                super::trims::recompute_plane_trim(
                                    &target,
                                    &vertices,
                                    super::trims::PlaneFrame {
                                        origin,
                                        normal,
                                        u_axis,
                                        allowance,
                                    },
                                )?
                            }
                            WritableFaceSurface::Nurbs {
                                surface,
                                pole_count,
                            } => super::trims::recompute_nurbs_trim(&target, surface, pole_count)?,
                        };
                        if let Some(recomputed) = recomputed {
                            // Only a plane states the curve of a recomputed
                            // trim: the edge projected onto it.
                            coedge_runs.push(match surfaces[face.surface] {
                                WritableFaceSurface::Plane {
                                    origin,
                                    normal,
                                    u_axis,
                                } => plane_edge_run(
                                    &edges[edge],
                                    reversed,
                                    origin,
                                    normal,
                                    u_axis,
                                    recomputed.uv_samples.as_deref(),
                                ),
                                WritableFaceSurface::Nurbs { .. } => None,
                            });
                            (recomputed.payload, recomputed.domain, recomputed.uv_samples)
                        } else {
                            trim_misses.extend(trims.miss(face.source, coedge, &finding));
                            findings.push(record_invalid(EntityKind::Pcurve, finding));
                            let uv_samples = if need_uv {
                                sample_pcurve_uv(ctx, &pcurve)?
                            } else {
                                None
                            };
                            coedge_runs.push(pcurve_run(&pcurve, uv_samples.as_deref()));
                            (pcurve.payload, pcurve.domain, uv_samples)
                        }
                    } else {
                        let uv_samples = if need_uv {
                            sample_pcurve_uv(ctx, &pcurve)?
                        } else {
                            None
                        };
                        coedge_runs.push(pcurve_run(&pcurve, uv_samples.as_deref()));
                        (pcurve.payload, pcurve.domain, uv_samples)
                    }
                } else if let WritableFaceSurface::Plane {
                    origin,
                    normal,
                    u_axis,
                } = surfaces[face.surface]
                {
                    let plane_allowance = cadmpeg_ir::units::binding_allowance(
                        ir.tolerances.linear,
                        &[
                            face.source
                                .tolerance
                                .map(cadmpeg_ir::scalar::PositiveLength::get),
                            edges[edge]
                                .source
                                .tolerance
                                .map(cadmpeg_ir::scalar::PositiveLength::get),
                        ],
                    );
                    let projected = generated_projected_brep_c2_curve(
                        &vertices,
                        &edges[edge],
                        reversed,
                        origin,
                        normal,
                        u_axis,
                        plane_allowance,
                    )?;
                    let uv_samples = if need_uv {
                        sample_plane_edge_uv(ctx, &edges[edge], reversed, origin, normal, u_axis)?
                    } else {
                        None
                    };
                    coedge_runs.push(plane_edge_run(
                        &edges[edge],
                        reversed,
                        origin,
                        normal,
                        u_axis,
                        uv_samples.as_deref(),
                    ));
                    (
                        projected,
                        FiniteReal::raw_array(edges[edge].domain),
                        uv_samples,
                    )
                } else {
                    return Err(CodecError::NotImplemented(format!(
                        "coedge {} has no explicit pcurve",
                        coedge.id.as_str(),
                    )));
                };
                coedge_uvs.push(uv_samples);
                Ok(WritableCoedge {
                    source: coedge,
                    edge: TrimEdge::Edge(edge),
                    owner_loop,
                    radial_next: resolve(&coedge_positions, coedge.radial_next.as_str())?,
                    reversed,
                    c2,
                    domain,
                    fit_tolerance,
                    iso: 0,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        trim_misses.extend(resolve_unspecified_loop_roles(
            &mut faces,
            &mut loops,
            &loop_roles,
            &coedge_uvs,
            &coedge_runs,
            &surfaces,
        )?);
        if used_pcurves.len() != geometry.pcurves.len() {
            return Err(CodecError::NotImplemented(
                "orphan Brep pcurves are not writable".into(),
            ));
        }
        let mut result = Self {
            body,
            vertices,
            edges,
            coedges,
            loops,
            faces,
            surfaces,
            losses: findings,
            trim_misses,
        };
        for loop_ in &result.loops {
            let ends = loop_.coedges.iter().map(|&at| result.endpoints(at));
            if open_joints(ends).next().is_some() {
                return Err(CodecError::malformed(format_args!(
                    "loop {} coedge traversal does not close",
                    loop_.source.id.as_str()
                )));
            }
        }
        let mut open_solid_edges = Vec::new();
        let mut singular_counts = BTreeMap::new();
        for (index, coedge) in result.coedges.iter().enumerate() {
            if let TrimEdge::Edge(position) = coedge.edge {
                result.edges[position].uses.push(index);
            }
            if singular.contains_key(coedge.source.edge.as_str()) {
                *singular_counts
                    .entry(coedge.source.edge.as_str())
                    .or_insert(0_usize) += 1;
            }
        }
        for edge in &mut result.edges {
            let uses = &edge.uses;
            if uses.is_empty() || uses.len() > 2 || layout == Layout::SingleFace && uses.len() != 1
            {
                return Err(CodecError::NotImplemented(format!(
                    "edge {} incidence is incompatible with the body kind",
                    edge.source.id.as_str()
                )));
            }
            if body.kind == BodyKind::Solid && uses.len() == 1 {
                open_solid_edges.push(edge.source.id.as_str().to_owned());
            }
            let next = |at: usize| {
                let next = result.coedges[at].radial_next;
                uses.contains(&next).then_some(next)
            };
            let Some(ordered) = radial_rings::ring(uses[0], uses.len(), next) else {
                return Err(CodecError::malformed(format_args!(
                    "edge {} radial ring does not close over its uses",
                    edge.source.id.as_str()
                )));
            };
            if ordered.len() == 2
                && result.coedges[ordered[0]].source.sense
                    == result.coedges[ordered[1]].source.sense
            {
                return Err(CodecError::malformed(format_args!(
                    "shared edge {} has equal directed uses",
                    edge.source.id.as_str()
                )));
            }
            edge.uses = ordered;
        }
        for id in singular.keys() {
            let uses = singular_counts.get(id).copied().unwrap_or_default();
            if uses != 1 {
                return Err(CodecError::NotImplemented(format!(
                    "singular edge {id} has {uses} uses, and a 3DM singular trim is one use"
                )));
            }
        }
        let mut plane_findings = Vec::new();
        for loop_ in &result.loops {
            let face = &result.faces[loop_.face];
            match result.surfaces[face.surface] {
                WritableFaceSurface::Nurbs { .. } => {}
                WritableFaceSurface::Plane {
                    origin,
                    normal,
                    u_axis,
                } => {
                    let tolerance = stated_write_tolerance(face.source.tolerance, ir);
                    let mut boundary = Vec::new();
                    for position in &loop_.coedges {
                        let coedge = &result.coedges[*position];
                        let (start, end) = result.endpoints(*position);
                        if let TrimEdge::Edge(edge) = coedge.edge {
                            let edge = &result.edges[edge];
                            if let WritableEdgeCurve::Nurbs(nurbs) = edge.curve {
                                for point in nurbs.control_points() {
                                    let distance = (point.x - origin.x) * normal.x
                                        + (point.y - origin.y) * normal.y
                                        + (point.z - origin.z) * normal.z;
                                    if distance.abs() > tolerance {
                                        plane_findings.push(record_invalid(
                                        EntityKind::Curve,
                                        format!(
                                            "edge curve {} is outside the plane tolerance of face {}",
                                            edge.curve_id,
                                            face.source.id.as_str()
                                        ),
                                    ));
                                        break;
                                    }
                                }
                            }
                        }
                        boundary.push(crate::surfaces::plane_parameters(
                            result.vertices[start].point,
                            origin,
                            normal,
                            u_axis,
                        ));
                        for vertex in [start, end] {
                            let point = result.vertices[vertex].point;
                            let distance = (point.x - origin.x) * normal.x
                                + (point.y - origin.y) * normal.y
                                + (point.z - origin.z) * normal.z;
                            if distance.abs() > tolerance {
                                plane_findings.push(record_invalid(
                                    EntityKind::Vertex,
                                    format!(
                                        "vertex {} of loop {} is outside its face plane tolerance",
                                        result.vertices[vertex].source.id.as_str(),
                                        loop_.source.id.as_str()
                                    ),
                                ));
                            }
                        }
                    }
                    let polygonal =
                        loop_
                            .coedges
                            .iter()
                            .all(|position| match result.coedges[*position].edge {
                                TrimEdge::Edge(edge) => {
                                    matches!(result.edges[edge].curve, WritableEdgeCurve::Line(_))
                                }
                                TrimEdge::Singular(_) => true,
                            });
                    if polygonal {
                        let twice_area = cadmpeg_ir::numeric::planar::polygon_area_twice(&boundary)
                            .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get);
                        if !twice_area.is_finite() || twice_area.abs() <= tolerance * tolerance {
                            plane_findings.push(record_invalid(
                                EntityKind::Loop,
                                format!(
                                    "loop {} has degenerate planar area",
                                    loop_.source.id.as_str()
                                ),
                            ));
                        }
                    }
                }
            }
        }
        result.losses.extend(plane_findings);
        if !open_solid_edges.is_empty() {
            result.losses.push(record_invalid(
                EntityKind::Body,
                format!(
                    "solid body {} has edges with one use and is written as an open Brep: {}",
                    body.id.as_str(),
                    open_solid_edges.join(", ")
                ),
            ));
        }
        let face_attr_msg = if write_face_colors {
            "writes these Brep faces without their name, which a 3DM Brep face does not hold"
        } else {
            "writes these Brep faces without their name or color, which a 3DM Brep face does not hold"
        };
        result.losses.extend(
            RhinoLossCode::WriterAttributesOmitted.listed(
                face_attr_msg,
                geometry
                    .faces
                    .iter()
                    .filter(|face| {
                        face.name.is_some() || (!write_face_colors && face.color.is_some())
                    })
                    .map(|face| face.id.as_str().to_owned()),
            ),
        );
        Ok(result)
    }

    pub(super) fn endpoints(&self, coedge: usize) -> (usize, usize) {
        let coedge = &self.coedges[coedge];
        let edge = match coedge.edge {
            TrimEdge::Edge(edge) => &self.edges[edge],
            TrimEdge::Singular(vertex) => return (vertex, vertex),
        };
        if coedge.reversed {
            (edge.end, edge.start)
        } else {
            (edge.start, edge.end)
        }
    }
}

const LOOP_ROLE_CURVE_SAMPLES: u32 = 16;
const LOOP_UV_AREA_RELATIVE_EPS: f64 = 1e-12;
const LOOP_UV_CONTAINMENT_RELATIVE_TOL: f64 = 1e-10;
const LOOP_BAND_RELATIVE_TOL: f64 = 1e-6;
/// The chords by which a loop is tested for a crossing leave their curve by at
/// most this part of the extent of its poles.
const LOOP_CHORD_RELATIVE_ERROR: f64 = 1e-4;
const LOOP_CHORD_LIMIT: usize = 4096;

/// A coedge curve in the face parameters as chords: the ends of the chords in
/// the direction of the coedge, and the farthest that the curve leaves them.
type ChordRun = Option<(Vec<cadmpeg_ir::math::Point2>, f64)>;

/// The chords of `curve` over `domain`, from its start to its end, or the other
/// way where `reversed`. `None` for a periodic curve.
fn nurbs_run(curve: &PcurveNurbs, [start, end]: [f64; 2], reversed: bool) -> ChordRun {
    let poles = curve
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::scalar::FinitePoint2::get);
    let [min, max] = cadmpeg_ir::numeric::planar::points_bounds(poles)?;
    let error = (max.u - min.u).max(max.v - min.v) * LOOP_CHORD_RELATIVE_ERROR;
    PlanarSpans::build(curve)?.chord_run(
        Some([start.min(end), start.max(end)]),
        error,
        LOOP_CHORD_LIMIT,
        reversed != (start > end),
    )
}

/// The run of a pcurve whose samples are `samples`, where it has them. Only a
/// line and a NURBS state their curve between the samples.
fn pcurve_run(
    pcurve: &WritablePcurve<'_>,
    samples: Option<&[cadmpeg_ir::math::Point2]>,
) -> ChordRun {
    let samples = samples?;
    match &pcurve.source.geometry {
        PcurveGeometry::Line(_) => Some((samples.to_vec(), 0.0)),
        PcurveGeometry::Nurbs { nurbs } => nurbs_run(nurbs, pcurve.domain, pcurve.reversed),
        _ => None,
    }
}

/// The run of an edge on a plane whose samples are `samples`.
fn plane_edge_run(
    edge: &WritableEdge<'_>,
    reversed: bool,
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
    samples: Option<&[cadmpeg_ir::math::Point2]>,
) -> ChordRun {
    let samples = samples?;
    match edge.curve {
        WritableEdgeCurve::Line(_) => Some((samples.to_vec(), 0.0)),
        WritableEdgeCurve::Nurbs(curve) => {
            if curve.periodic() {
                return None;
            }
            let poles: Vec<_> = curve
                .control_points()
                .into_iter()
                .map(|pole| {
                    let [u, v, _] = super::plane_uv(pole.get(), origin, normal, u_axis);
                    cadmpeg_ir::math::Point2::new(u, v)
                })
                .collect();
            let projected = PcurveNurbs::from_lanes(
                curve.degree(),
                curve.knots().as_slice().to_vec(),
                poles,
                curve
                    .weights()
                    .map(|weights| weights.iter().map(|weight| weight.get()).collect()),
                false,
            )
            .ok()?;
            nurbs_run(&projected, FiniteReal::raw_array(edge.domain), reversed)
        }
    }
}

fn sample_parameter(start: f64, end: f64, step: u32, steps: u32) -> f64 {
    if step == 0 {
        start
    } else if step == steps {
        end
    } else {
        let fraction = f64::from(step) / f64::from(steps);
        let (low, high) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        (start + (end - start) * fraction).clamp(low, high)
    }
}

fn sample_pcurve_uv(
    ctx: &DecodeContext<'_>,
    pcurve: &WritablePcurve<'_>,
) -> Result<Option<Vec<cadmpeg_ir::math::Point2>>, CodecError> {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::pcurve_uv;
    use cadmpeg_ir::eval::EvaluationFailure;

    let [start, end] = pcurve.domain;
    let steps = match pcurve.source.geometry {
        PcurveGeometry::Line(_) => 1_u32,
        _ => LOOP_ROLE_CURVE_SAMPLES,
    };
    let Ok(capacity) = usize::try_from(steps + 1) else {
        return Ok(None);
    };
    let mut points = Vec::with_capacity(capacity);
    for step in 0..=steps {
        let t = sample_parameter(start, end, step, steps);
        let point = match pcurve_uv(EvaluationAdmission::Write(ctx), &pcurve.source.geometry, t) {
            Ok(point) => point,
            Err(EvaluationFailure::ResourceLimit(limit)) => {
                return Err(CodecError::ResourceLimit(limit));
            }
            Err(_) => return Ok(None),
        };
        let raw = point.get();
        points.push(cadmpeg_ir::math::Point2::new(raw.u, raw.v));
    }
    if pcurve.reversed {
        points.reverse();
    }
    Ok(Some(points))
}

pub(super) fn sample_plane_edge_uv(
    ctx: &DecodeContext<'_>,
    edge: &WritableEdge<'_>,
    reversed: bool,
    origin: Point3,
    normal: Vector3,
    u_axis: Vector3,
) -> Result<Option<Vec<cadmpeg_ir::math::Point2>>, CodecError> {
    use cadmpeg_ir::eval::EvaluationFailure;

    let [start, end] = FiniteReal::raw_array(edge.domain);
    let steps = match edge.curve {
        WritableEdgeCurve::Line(_) => 1_u32,
        WritableEdgeCurve::Nurbs(_) => LOOP_ROLE_CURVE_SAMPLES,
    };
    let Ok(capacity) = usize::try_from(steps + 1) else {
        return Ok(None);
    };
    let mut points = Vec::with_capacity(capacity);
    for step in 0..=steps {
        let Some(t) = FiniteReal::new(sample_parameter(start, end, step, steps)) else {
            return Ok(None);
        };
        let point = match edge.curve.point(ctx, t) {
            Ok(point) => point.get(),
            Err(EvaluationFailure::ResourceLimit(limit)) => {
                return Err(CodecError::ResourceLimit(limit));
            }
            Err(_) => return Ok(None),
        };
        let [u, v, _] = super::plane_uv(point, origin, normal, u_axis);
        points.push(cadmpeg_ir::math::Point2::new(u, v));
    }
    if reversed {
        points.reverse();
    }
    Ok(Some(points))
}

struct LoopUvPolygon {
    points: Vec<cadmpeg_ir::math::Point2>,
    /// The loop as chords, by which a crossing is proved. `None` where a
    /// coedge has no such form.
    chords: Option<ChordLoop>,
    min: cadmpeg_ir::math::Point2,
    max: cadmpeg_ir::math::Point2,
    abs_twice_area: f64,
}

impl LoopUvPolygon {
    fn from_samples(points: Vec<cadmpeg_ir::math::Point2>) -> Option<Self> {
        use cadmpeg_ir::numeric::planar::{points_bounds, polygon_area_twice};

        if points.len() < 3 || points.iter().any(|pt| !pt.is_finite()) {
            return None;
        }
        let [min, max] = points_bounds(points.iter().copied())?;
        let twice_area = polygon_area_twice(&points)?.get();
        let span = (max.u - min.u).max(max.v - min.v);
        let eps = span * span * LOOP_UV_AREA_RELATIVE_EPS;
        if twice_area.abs() <= eps.max(EPS_WRITE_DEGENERATE * EPS_WRITE_DEGENERATE) {
            return None;
        }
        Some(Self {
            points,
            chords: None,
            min,
            max,
            abs_twice_area: twice_area.abs(),
        })
    }

    /// The distance within which this loop touches another point or side.
    fn contact(&self) -> f64 {
        let span = (self.max.u - self.min.u).max(self.max.v - self.min.v);
        (span * LOOP_UV_CONTAINMENT_RELATIVE_TOL).max(EPS_WRITE_DEGENERATE)
    }

    fn crosses_itself(&self) -> bool {
        self.chords
            .as_ref()
            .is_some_and(|chords| chords.crosses_itself(self.contact()))
    }

    fn strictly_encloses(&self, other: &Self) -> bool {
        use cadmpeg_ir::numeric::planar::{polygon_boundaries_intersect, strictly_inside_polygon};

        let tol = self.contact();
        self.abs_twice_area > other.abs_twice_area
            && other
                .points
                .iter()
                .all(|&point| strictly_inside_polygon(point, &self.points, tol))
            && !polygon_boundaries_intersect(&self.points, &other.points, tol, false)
    }
}

fn assemble_loop_uv_polygon(
    loop_: &WritableLoop<'_>,
    coedge_uvs: &[Option<Vec<cadmpeg_ir::math::Point2>>],
    coedge_runs: &[ChordRun],
) -> Option<LoopUvPolygon> {
    let runs = loop_
        .coedges
        .iter()
        .map(|&coedge| coedge_runs.get(coedge)?.clone())
        .collect::<Option<Vec<_>>>();
    let mut points = Vec::new();
    for &coedge_idx in &loop_.coedges {
        let samples = coedge_uvs.get(coedge_idx)?.as_ref()?;
        if samples.is_empty() {
            return None;
        }
        let take = if samples.len() > 1 {
            samples.len() - 1
        } else {
            samples.len()
        };
        for &point in &samples[..take] {
            if points.last().copied() != Some(point) {
                points.push(point);
            }
        }
    }
    if points.len() >= 2 && points.first() == points.last() {
        points.pop();
    }
    let mut polygon = LoopUvPolygon::from_samples(points)?;
    polygon.chords = runs.map(|runs| ChordLoop::new(&runs));
    Some(polygon)
}

fn periodic_band_lower_pos(
    face: &WritableFace<'_>,
    loops: &[WritableLoop<'_>],
    declared_roles: &[LoopBoundaryRole],
    coedge_uvs: &[Option<Vec<cadmpeg_ir::math::Point2>>],
    surface: WritableFaceSurface<'_>,
) -> Option<usize> {
    use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;

    let WritableFaceSurface::Nurbs { surface: nurbs, .. } = surface else {
        return None;
    };
    let [loop_a, loop_b] = face.loops.as_slice() else {
        return None;
    };
    if declared_roles[*loop_a] != LoopBoundaryRole::Unspecified
        || declared_roles[*loop_b] != LoopBoundaryRole::Unspecified
    {
        return None;
    }
    let domains = [
        nurbs_domain_knots(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count()),
        nurbs_domain_knots(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count()),
    ];
    for (span_axis, domain) in domains.into_iter().enumerate() {
        let Some([s0, s1]) = domain else {
            continue;
        };
        let domain_span = (s1 - s0).abs();
        if !domain_span.is_finite() || domain_span <= EPS_WRITE_DEGENERATE {
            continue;
        }
        let tol = (domain_span * LOOP_BAND_RELATIVE_TOL).max(EPS_WRITE_DEGENERATE);
        let constant_ring = |loop_idx: usize| -> Option<f64> {
            let coedges = loops[loop_idx].coedges.as_slice();
            if coedges.is_empty() {
                return None;
            }
            let mut fixed: Option<f64> = None;
            let mut span_min = f64::INFINITY;
            let mut span_max = f64::NEG_INFINITY;
            for &coedge_idx in coedges {
                let samples = coedge_uvs.get(coedge_idx)?.as_ref()?;
                for pt in samples {
                    if !pt.is_finite() {
                        return None;
                    }
                    let (span_coord, fixed_coord) = if span_axis == 0 {
                        (pt.u, pt.v)
                    } else {
                        (pt.v, pt.u)
                    };
                    let target = *fixed.get_or_insert(fixed_coord);
                    if (fixed_coord - target).abs() > tol {
                        return None;
                    }
                    span_min = span_min.min(span_coord);
                    span_max = span_max.max(span_coord);
                }
            }
            let fixed = fixed?;
            let span = span_max - span_min;
            ((span - domain_span).abs() <= tol).then_some(fixed)
        };
        let (Some(a), Some(b)) = (constant_ring(*loop_a), constant_ring(*loop_b)) else {
            continue;
        };
        if (a - b).abs() > tol {
            return Some(usize::from(b < a));
        }
    }
    None
}

fn resolve_unspecified_loop_roles(
    faces: &mut [WritableFace<'_>],
    loops: &mut [WritableLoop<'_>],
    declared_roles: &[LoopBoundaryRole],
    coedge_uvs: &[Option<Vec<cadmpeg_ir::math::Point2>>],
    coedge_runs: &[ChordRun],
    surfaces: &[WritableFaceSurface<'_>],
) -> Result<Vec<TrimMiss>, CodecError> {
    let single_face = faces.len() == 1;
    let mut misses = Vec::new();
    for face in faces.iter_mut() {
        let has_unspecified = face
            .loops
            .iter()
            .any(|&loop_idx| declared_roles[loop_idx] == LoopBoundaryRole::Unspecified);
        if !has_unspecified {
            continue;
        }
        if face.loops.len() == 1 {
            loops[face.loops[0]].role = ResolvedLoopRole::Outer;
            continue;
        }
        if let Some(lower_pos) = periodic_band_lower_pos(
            face,
            loops,
            declared_roles,
            coedge_uvs,
            surfaces[face.surface],
        ) {
            for (pos, &loop_idx) in face.loops.iter().enumerate() {
                loops[loop_idx].role = if pos == lower_pos {
                    ResolvedLoopRole::Outer
                } else {
                    ResolvedLoopRole::Inner
                };
            }
            face.loops.swap(0, lower_pos);
            continue;
        }
        let mut fail = |reason: String| -> Result<(), CodecError> {
            if single_face {
                Err(CodecError::NotImplemented(reason))
            } else {
                misses.push(TrimMiss {
                    face: face.source.id.as_str().to_owned(),
                    reason,
                });
                Ok(())
            }
        };
        let Some(polygons) = face
            .loops
            .iter()
            .map(|&loop_idx| assemble_loop_uv_polygon(&loops[loop_idx], coedge_uvs, coedge_runs))
            .collect::<Option<Vec<_>>>()
        else {
            fail(format!(
                "face {} has multiple loops with unspecified boundary roles that cannot be classified in parameter space",
                face.source.id.as_str()
            ))?;
            continue;
        };
        if polygons.iter().any(LoopUvPolygon::crosses_itself) {
            fail(format!(
                "face {} has a loop that crosses itself in parameter space",
                face.source.id.as_str()
            ))?;
            continue;
        }
        let explicit_outers = face
            .loops
            .iter()
            .enumerate()
            .filter(|(_, &loop_idx)| declared_roles[loop_idx] == LoopBoundaryRole::Outer)
            .map(|(pos, _)| pos)
            .collect::<Vec<_>>();
        let outer_pos = match explicit_outers.as_slice() {
            [pos] => {
                let outer = *pos;
                let all_contained = (0..face.loops.len()).all(|other| {
                    other == outer
                        || declared_roles[face.loops[other]] != LoopBoundaryRole::Unspecified
                        || polygons[outer].strictly_encloses(&polygons[other])
                });
                if !all_contained {
                    fail(format!(
                        "face {} has an unspecified loop not strictly contained in its explicit outer loop",
                        face.source.id.as_str()
                    ))?;
                    continue;
                }
                outer
            }
            [] => {
                let candidates = (0..face.loops.len())
                    .filter(|&pos| declared_roles[face.loops[pos]] != LoopBoundaryRole::Inner)
                    .filter(|&pos| {
                        (0..face.loops.len()).all(|other| {
                            other == pos || polygons[pos].strictly_encloses(&polygons[other])
                        })
                    })
                    .collect::<Vec<_>>();
                match candidates.as_slice() {
                    [pos] => *pos,
                    _ => {
                        fail(format!(
                            "face {} has multiple loops with unspecified boundary roles whose outer loop cannot be uniquely determined from parameter-space containment",
                            face.source.id.as_str()
                        ))?;
                        continue;
                    }
                }
            }
            _ => {
                fail(format!(
                    "face {} declares multiple outer loops",
                    face.source.id.as_str()
                ))?;
                continue;
            }
        };
        for (pos, &loop_idx) in face.loops.iter().enumerate() {
            loops[loop_idx].role = if pos == outer_pos {
                ResolvedLoopRole::Outer
            } else {
                ResolvedLoopRole::Inner
            };
        }
        face.loops.swap(0, outer_pos);
    }
    Ok(misses)
}
