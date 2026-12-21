// SPDX-License-Identifier: Apache-2.0
//! Neutral-binary transmit stream writing.
//!
//! The writer states the `PS` transmit header, a direct base-13006 schema token,
//! and one terminated node sequence. Each node states the base field list of its
//! type, so a Parasolid reader frames the records without an embedded schema
//! declaration, and each reference states its target XMT index. The writer
//! states bodies, regions, shells with their free vertices, faces, loops, fins,
//! edges, vertices, points, the analytic and B-spline surfaces and curves,
//! constant-radius circular rolling-ball blend surfaces, swept, spun, and
//! offset surfaces, MESH surfaces, polyline curves, surface-intersection
//! curves with their charts and limits, trimmed curves,
//! parameter-space curves, and the face-colour attribute
//! family. A model shape with no transmit record returns
//! [`CodecError::NotImplemented`].

use std::collections::{BTreeMap, BTreeSet};

use super::parts::PartStructure;
use super::{describe, EmitterProfile};
use crate::pointer;
use crate::records::node_type as kind;
use crate::xt::carrier::geometry_work::{
    model_geometry_work_limit, GeometryWorkBudget, MAX_ADAPTIVE_GEOMETRY_WORK,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, BlendSurfacePayload, LinearSweepSurfaceConstruction,
    OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
    procedural_curves::ProceduralCurveDefinition, procedural_surfaces::ProceduralSurfaceDefinition,
    surface_curves::SurfaceCurveFamily, CurveGeometry, OffsetAsm, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralSurfaceId,
    RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{BodyKind, Face, LoopBoundary, PcurveUse, Sense};

/// The transmit description of a partition body.
const TRANSMIT_DESCRIPTION: &str = ": TRANSMIT FILE (partition)";

/// The direct schema token that names the base-13006 field lists.
const TRANSMIT_SCHEMA: &str = "SCH_999_13006";

/// The embedded schema token over base 13006 that a stream with mesh records
/// states.
const EMBEDDED_SCHEMA: &str = "SCH_999_13006_13006";

/// The XMT indices of one written model.
#[derive(Default)]
struct Indices {
    bodies: BTreeMap<BodyId, u32>,
    regions: BTreeMap<RegionId, u32>,
    shells: BTreeMap<ShellId, u32>,
    faces: BTreeMap<FaceId, u32>,
    loops: BTreeMap<LoopId, u32>,
    coedges: BTreeMap<CoedgeId, u32>,
    edges: BTreeMap<EdgeId, u32>,
    vertices: BTreeMap<VertexId, u32>,
    points: BTreeMap<PointId, u32>,
    surfaces: BTreeMap<SurfaceId, u32>,
    curves: BTreeMap<CurveId, u32>,
    face_attributes: BTreeMap<FaceId, u32>,
    face_colour_values: BTreeMap<FaceId, u32>,
    colour_identifier: Option<u32>,
    colour_definition: Option<u32>,
    next: u32,
}

/// The fin identities one edge states: the fin that ends the edge and the fin
/// that starts it, in that order.
#[derive(Clone, Copy)]
struct EdgeFins {
    ends: u32,
    starts: u32,
}

/// The fin identity of every coedge and the two fins of every edge.
#[derive(Default)]
struct Fins {
    coedges: BTreeMap<CoedgeId, u32>,
    edges: BTreeMap<EdgeId, EdgeFins>,
    vertex_loops: BTreeMap<LoopId, u32>,
}

/// The supporting record identities of one B-spline carrier.
#[derive(Clone, Copy)]
struct NurbsIds {
    descriptor: u32,
    data: u32,
    vertices: u32,
    arrays: [u32; 4],
}

/// One written surface carrier family and its supporting records.
#[derive(Clone)]
enum SurfacePlan {
    /// One fixed analytic carrier of the stated node type.
    Analytic { kind: u16 },
    /// One B-spline surface and its descriptor, data, and value records.
    Nurbs(NurbsIds),
    /// One constant-radius circular rolling-ball blend.
    Blend(BlendPlan),
    /// One polygonal surface as a MESH record and its PSM mesh records.
    Mesh(mesh::MeshPlan),
    /// One `SWEPT_SURF`: a section curve translated along a unit direction.
    Swept { section: CurveId, sweep: [f64; 3] },
    /// One full-revolution `SPUN_SURF`: a profile curve revolved about the
    /// axis through `base`, in document length units.
    Spun {
        profile: CurveId,
        base: cadmpeg_ir::math::Point3,
        axis: cadmpeg_ir::units::UnitVector3,
    },
    /// One `OFFSET_SURF`: a support surface offset by a signed distance in
    /// document length units, with the header sense of its recursive support.
    Offset {
        support: SurfaceId,
        distance: f64,
        sense: Sense,
    },
}

/// The null real of an absent `SWEPT_SURF`, `SPUN_SURF`, or `OFFSET_SURF`
/// value.
const NULL_REAL: f64 = crate::xt::driver::MISSING_TOLERANCE;

/// The `OFFSET_SURF` check status of a surface the writer has not checked.
const UNCHECKED_OFFSET: u8 = b'U';

/// The fields of one rolling-ball `BLEND_SURF` record: its support surfaces, its
/// spine, and the signed support offsets in document length units.
#[derive(Clone)]
struct BlendPlan {
    supports: [SurfaceId; 2],
    spine: CurveId,
    range: [f64; 2],
}

/// The `BLEND_SURF` subtype byte of a rolling-ball blend.
const ROLLING_BALL_SUBTYPE: u8 = b'R';

/// The thumb weight of each side of a circular rolling-ball cross-section.
const CIRCULAR_THUMB_WEIGHT: f64 = 1.0;

/// One written curve carrier family and its supporting records.
#[derive(Clone)]
enum CurvePlan {
    /// One fixed analytic carrier of the stated node type.
    Analytic { kind: u16 },
    /// One B-spline curve and its descriptor, data, and value records.
    Nurbs(NurbsIds),
    /// One polyline and its data and position records.
    Polyline(polyline::PolylinePlan),
    /// One surface-intersection construction and its chart and limit
    /// records.
    Intersection(intersection::IntersectionPlan),
    /// One surface-curve record over a parameter-space B-spline on its
    /// support surface.
    SurfaceCurve {
        surface: SurfaceId,
        basis: PcurveCarrier,
        /// The `SP_CURVE` identity and the interval of a `TRIMMED_CURVE` that
        /// states a construction range inside the B-spline domain.
        trim: Option<(u32, [f64; 2])>,
    },
}

/// One written parameter-space curve and its supporting records.
#[derive(Clone)]
struct PcurveCarrier {
    main: u32,
    ids: NurbsIds,
    degree: u32,
    rational: bool,
    periodic: bool,
    poles: Vec<f64>,
    multiplicities: Vec<u16>,
    knots: Vec<f64>,
    unit_class: PcurveUnits,
    parameters: PcurveParameters,
}

/// The map from a neutral parameter-space curve parameter to the parameter of
/// its written B-spline.
#[derive(Clone, Copy)]
enum PcurveParameters {
    /// The B-spline keeps the neutral parameter.
    Same,
    /// A circle, ellipse, or harmonic curve written as `arcs` rational
    /// quadratic quarter arcs whose knots are the quarter angles from `start`.
    QuarterArcs { start: f64, arcs: u8 },
}

impl PcurveParameters {
    /// The B-spline parameter of the neutral parameter `value`.
    fn written(self, value: f64) -> f64 {
        match self {
            Self::Same => value,
            Self::QuarterArcs { start, arcs } => quarter_arc_parameter(value - start, arcs) + start,
        }
    }
}

/// The weight of the corner pole of a rational quadratic quarter arc: the
/// cosine of half the arc angle.
const QUARTER_ARC_CORNER_WEIGHT: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The quarter arcs of one turn of a written harmonic curve.
const HARMONIC_TURN_ARCS: u8 = 4;

/// The most quarter arcs of a written harmonic curve: two turns, so a closed
/// use that starts between two quarter angles fits after the quarter below it.
const HARMONIC_MAXIMUM_ARCS: u8 = 8;

/// The B-spline parameter, measured from the arc start, of the circle angle
/// `angle` (measured from the arc start, in `[0, arcs · π/2]`) on `arcs`
/// rational quadratic quarter arcs with quarter-angle knots.
///
/// On one quarter arc with local parameter `t`, start pole `(1, 0)`, corner
/// pole `(1, 1)` of weight `w`, and end pole `(0, 1)`, the point at local
/// angle `b` satisfies
/// `(1 - 2w)(cos b - sin b) t² + (2w cos b - (2w - 2) sin b) t - sin b = 0`.
fn quarter_arc_parameter(angle: f64, arcs: u8) -> f64 {
    let quarter = std::f64::consts::FRAC_PI_2;
    let arc = (angle / quarter)
        .floor()
        .clamp(0.0, (f64::from(arcs) - 1.0).max(0.0));
    let local = angle - arc * quarter;
    let (sine, cosine) = local.sin_cos();
    let weight = QUARTER_ARC_CORNER_WEIGHT;
    let square = (1.0 - 2.0 * weight) * (cosine - sine);
    let linear = 2.0 * weight * cosine - (2.0 * weight - 2.0) * sine;
    let constant = -sine;
    let local_parameter = if square == 0.0 {
        -constant / linear
    } else {
        let root = linear
            .mul_add(linear, -4.0 * square * constant)
            .max(0.0)
            .sqrt();
        let half = -0.5 * (linear + linear.signum() * root);
        [half / square, constant / half]
            .into_iter()
            .filter(|candidate| candidate.is_finite())
            .min_by(|left, right| {
                let distance = |value: f64| (value.clamp(0.0, 1.0) - value).abs();
                distance(*left).total_cmp(&distance(*right))
            })
            .unwrap_or(0.0)
    };
    (arc + local_parameter.clamp(0.0, 1.0)) * quarter
}

/// The `2 · arcs + 1` poles and weights of the harmonic curve `center + cos a
/// cosine + sin a sine` as `arcs` rational quadratic quarter arcs from angle
/// `start`.
/// Each quarter arc states its two curve points and the corner pole where their
/// tangents meet, at `1 / cos(π/4)` along the arc bisector. The curve is the
/// affine image of the unit circle, so the poles are the affine images of the
/// unit-circle poles.
fn quarter_arc_poles(
    center: [f64; 2],
    [cosine_axis, sine_axis]: [[f64; 2]; 2],
    start: f64,
    arcs: u8,
) -> Vec<([f64; 2], f64)> {
    let quarter = std::f64::consts::FRAC_PI_2;
    (0..=2 * arcs)
        .map(|step| {
            let angle = start + quarter * f64::from(step) / 2.0;
            let (sine, cosine) = angle.sin_cos();
            let (distance, weight) = if step % 2 == 0 {
                (1.0, 1.0)
            } else {
                (1.0 / QUARTER_ARC_CORNER_WEIGHT, QUARTER_ARC_CORNER_WEIGHT)
            };
            (
                [
                    center[0] + distance * (cosine * cosine_axis[0] + sine * sine_axis[0]),
                    center[1] + distance * (cosine * cosine_axis[1] + sine * sine_axis[1]),
                ],
                weight,
            )
        })
        .collect()
}

/// The center and the cosine and sine axes of a parameter-space curve
/// `center + cos t cosine + sin t sine`: a circle, an ellipse, or a general
/// first-order harmonic curve.
fn harmonic_pcurve_axes(geometry: &PcurveGeometry) -> Option<([f64; 2], [[f64; 2]; 2])> {
    let scaled = |axis: &cadmpeg_ir::units::FinitePoint2, scale: f64| {
        let axis = axis.as_raw();
        [axis.u * scale, axis.v * scale]
    };
    let raw = |point: &cadmpeg_ir::units::FinitePoint2| scaled(point, 1.0);
    match geometry {
        PcurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            Some((
                raw(circle.center()),
                [
                    scaled(circle.x_axis(), radius),
                    scaled(circle.y_axis(), radius),
                ],
            ))
        }
        PcurveGeometry::Ellipse(ellipse) => Some((
            raw(ellipse.center()),
            [
                scaled(ellipse.x_axis(), ellipse.major_radius().get()),
                scaled(ellipse.y_axis(), ellipse.minor_radius().get()),
            ],
        )),
        PcurveGeometry::Harmonic(harmonic) => Some((
            raw(harmonic.center()),
            [raw(harmonic.cosine()), raw(harmonic.sine())],
        )),
        _ => None,
    }
}

/// The three poles of the parabola `vertex + t² / (4 focal) x + t y` over the
/// parameter extent `[first, last]` as one non-rational quadratic Bézier
/// segment. A polynomial of degree two in `t` is its own Bézier form over any
/// interval, so the segment keeps the parabola parameter.
fn parabola_poles(
    vertex: [f64; 2],
    [x_axis, y_axis]: [[f64; 2]; 2],
    focal: f64,
    [first, last]: [f64; 2],
) -> [[f64; 2]; 3] {
    let point = |t: f64| {
        let axial = t * t / (4.0 * focal);
        [
            vertex[0] + axial * x_axis[0] + t * y_axis[0],
            vertex[1] + axial * x_axis[1] + t * y_axis[1],
        ]
    };
    let half = 0.5 * (last - first);
    let slope = first / (2.0 * focal);
    let start = point(first);
    [
        start,
        [
            start[0] + half * (slope * x_axis[0] + y_axis[0]),
            start[1] + half * (slope * x_axis[1] + y_axis[1]),
        ],
        point(last),
    ]
}

impl PcurveCarrier {
    fn vertex_dim(&self) -> i16 {
        if self.rational {
            3
        } else {
            2
        }
    }
}

/// One surface-curve record that binds a parameter-space curve to a surface.
#[derive(Clone)]
struct SurfaceCurvePlan {
    xmt: u32,
    surface: SurfaceId,
    basis: u32,
    tolerance: f64,
}

/// One trimmed-curve record that states the coedge interval on a basis curve.
#[derive(Clone)]
struct TrimmedCurvePlan {
    xmt: u32,
    basis: u32,
    endpoints: [f64; 2],
}

/// The lists one record needs from the written model.
struct Sources<'a> {
    ir: &'a CadIr,
    indices: Indices,
    fins: Fins,
    surface_plans: BTreeMap<SurfaceId, SurfacePlan>,
    curve_plans: BTreeMap<CurveId, CurvePlan>,
    pcurve_carriers: BTreeMap<PcurveId, PcurveCarrier>,
    surface_curves: Vec<SurfaceCurvePlan>,
    trimmed_curves: Vec<TrimmedCurvePlan>,
    /// The trimmed record that states the interval of a bounded edge.
    edge_trims: BTreeMap<EdgeId, TrimmedCurvePlan>,
    coedge_pcurves: BTreeMap<CoedgeId, u32>,
    coedge_use_curves: BTreeMap<CoedgeId, UseCurvePlan>,
    profile: &'a EmitterProfile<'a>,
    parts: &'a PartStructure,
    parts_indices: assembly::PartIndices,
    owners: Owners<'a>,
    /// The offsets whose `OFFSET_SURF` header states the `-` sense of their
    /// recursive `B_SURFACE` support.
    reversed_nurbs_offsets: BTreeSet<SurfaceId>,
    /// The per-vertex normals of each polygonal surface a tessellation shades.
    mesh_normals: BTreeMap<SurfaceId, Vec<[f64; 3]>>,
}

/// The first owner of each point, surface, and curve carrier in model order,
/// and the edges by identity.
struct Owners<'a> {
    points: BTreeMap<&'a PointId, &'a VertexId>,
    surfaces: BTreeMap<&'a SurfaceId, &'a FaceId>,
    curves: BTreeMap<&'a CurveId, &'a EdgeId>,
    edges: BTreeMap<&'a EdgeId, &'a cadmpeg_ir::topology::Edge>,
    surfaces_by_id: BTreeMap<&'a SurfaceId, &'a cadmpeg_ir::geometry::Surface>,
    definitions: BTreeMap<&'a ProceduralSurfaceId, &'a ProceduralSurfaceDefinition>,
    lines: BTreeMap<&'a CurveId, bool>,
    procedural_curves:
        BTreeMap<&'a cadmpeg_ir::ids::ProceduralCurveId, &'a cadmpeg_ir::geometry::ProceduralCurve>,
}

impl<'a> Owners<'a> {
    fn new(ir: &'a CadIr) -> Self {
        let model = &ir.geometry;
        let mut points = BTreeMap::new();
        for vertex in &model.vertices {
            points.entry(&vertex.point).or_insert(&vertex.id);
        }
        let mut surfaces = BTreeMap::new();
        for face in &model.faces {
            surfaces.entry(&face.surface).or_insert(&face.id);
        }
        let mut curves = BTreeMap::new();
        for edge in &model.edges {
            if let Some(curve) = edge.curve() {
                curves.entry(curve).or_insert(&edge.id);
            }
        }
        Self {
            points,
            surfaces,
            curves,
            edges: model.edges.iter().map(|edge| (&edge.id, edge)).collect(),
            surfaces_by_id: model
                .surfaces
                .iter()
                .map(|surface| (&surface.id, surface))
                .collect(),
            definitions: model
                .procedural_surfaces
                .iter()
                .rev()
                .map(|p| (&p.id, p.definition()))
                .collect(),
            lines: model
                .curves
                .iter()
                .rev()
                .map(|c| {
                    (
                        &c.id,
                        matches!(
                            c.geometry,
                            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
                        ),
                    )
                })
                .collect(),
            procedural_curves: model
                .procedural_curves
                .iter()
                .map(|procedural| (&procedural.id, procedural))
                .collect(),
        }
    }
}

/// One coedge-local 3D curve and the trimmed record that states it.
#[derive(Clone, Copy)]
struct UseCurvePlan {
    trimmed: u32,
    curve: u32,
    parameters: [f64; 2],
}

impl Sources<'_> {
    fn next(&mut self) -> Result<u32, CodecError> {
        let value = self.indices.next;
        self.indices.next = self
            .indices
            .next
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("XT transmit node count overflows"))?;
        Ok(value)
    }

    fn take(&mut self) -> Result<u32, CodecError> {
        let value = self.next()?;
        Ok(value)
    }
}

/// Allocate one identity in a map and return its XMT index.
fn allocate<T: Ord>(map: &mut BTreeMap<T, u32>, id: T, next: &mut u32) -> Result<u32, CodecError> {
    let value = *next;
    *next = next
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("XT transmit node count overflows"))?;
    map.insert(id, value);
    Ok(value)
}

/// Return the two fin XMT indices of a written edge.
fn need_fins(map: &BTreeMap<EdgeId, EdgeFins>, id: &EdgeId) -> Result<EdgeFins, CodecError> {
    map.get(id)
        .copied()
        .ok_or_else(|| CodecError::malformed("XT transmit stream has no edge fin records"))
}

/// Return the XMT index of a written identity.
fn need<T: Ord>(map: &BTreeMap<T, u32>, id: &T, what: &str) -> Result<u32, CodecError> {
    map.get(id)
        .copied()
        .ok_or_else(|| CodecError::malformed(format!("XT transmit stream has no {what} record")))
}

/// Return the millimeter coordinate scaled to the model metre unit.
fn metres(value: f64, profile: &EmitterProfile<'_>) -> f64 {
    super::length::metres(value, profile.length_scale)
}

/// One writable node field sequence.
struct Fields<'a> {
    bytes: &'a mut Vec<u8>,
}

impl Fields<'_> {
    fn ptr(&mut self, value: u32) -> Result<(), CodecError> {
        pointer::write(self.bytes, value).ok_or_else(|| {
            CodecError::malformed("XT transmit node index exceeds the pointer range")
        })
    }

    fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn short(&mut self, value: i16) {
        self.bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn real(&mut self, value: f64) {
        self.bytes.extend_from_slice(&value.to_be_bytes());
    }

    fn byte(&mut self, value: u8) {
        self.bytes.push(value);
    }

    fn sense(&mut self, value: Sense) {
        self.bytes
            .push(if value == Sense::Forward { b'+' } else { b'-' });
    }

    fn vector(&mut self, value: [f64; 3]) {
        for part in value {
            self.real(part);
        }
    }
}

/// The node bytes of one transmit stream.
///
/// An embedded-schema stream states first-use schema information after the
/// type of the first node of each type: `ff` for a base type, and the complete
/// declaration for a mesh type. A direct-schema stream states none.
struct Sink {
    bytes: Vec<u8>,
    declared: Option<std::collections::BTreeSet<u16>>,
}

impl std::ops::Deref for Sink {
    type Target = Vec<u8>;

    fn deref(&self) -> &Vec<u8> {
        &self.bytes
    }
}

impl std::ops::DerefMut for Sink {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        &mut self.bytes
    }
}

/// Write one schema node with its kind, XMT identity, and base field sequence.
fn node(
    out: &mut Sink,
    kind: u16,
    xmt: u32,
    fields: impl FnOnce(&mut Fields<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    node_with_count(out, kind, None, xmt, fields)
}

/// Write one schema node whose definition states a variable-length field, so a
/// `u32` count precedes its identity.
fn node_with_count(
    out: &mut Sink,
    kind: u16,
    count: Option<u32>,
    xmt: u32,
    fields: impl FnOnce(&mut Fields<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    out.extend_from_slice(&kind.to_be_bytes());
    if out
        .declared
        .as_mut()
        .is_some_and(|declared| declared.insert(kind))
    {
        match mesh::declaration(kind)
            .or_else(|| polyline::declaration(kind))
            .or_else(|| intersection::declaration(kind))
        {
            Some(declaration) => out.extend_from_slice(&declaration),
            None => out.push(BASE_FIELD_LIST),
        }
    }
    if let Some(count) = count {
        out.extend_from_slice(&count.to_be_bytes());
    }
    Fields { bytes: out }.ptr(xmt)?;
    fields(&mut Fields { bytes: out })
}

/// The first-use byte that declares the base field list of a node type.
const BASE_FIELD_LIST: u8 = 0xff;

/// Write the neutral-binary transmit stream of the model's B-Rep shapes.
pub fn write_transmit_stream(
    ir: &CadIr,
    profile: &EmitterProfile<'_>,
) -> Result<Vec<u8>, CodecError> {
    write_transmit_stream_with_parts(ir, profile, &PartStructure::default())
}

/// Write the neutral-binary transmit stream of the model's B-Rep shapes under
/// the transmit description `description`.
///
/// # Errors
///
/// Returns [`CodecError::NotImplemented`] when a model shape has no transmit
/// record, and [`CodecError::Malformed`] when a length exceeds its field.
pub fn write_described_transmit_stream(
    ir: &CadIr,
    profile: &EmitterProfile<'_>,
    description: &str,
) -> Result<Vec<u8>, CodecError> {
    write_stream(ir, profile, &PartStructure::default(), description)
}

/// The tessellations whose shape a transmit stream of `ir` states in the
/// MESH record of a polygonal face: vertices, triangles, and per-vertex
/// normals.
#[must_use]
pub fn stated_tessellations(ir: &CadIr) -> BTreeSet<cadmpeg_ir::tessellation::TessellationId> {
    mesh::stated(ir).into_keys().cloned().collect()
}

/// Write the neutral-binary transmit stream of the model's B-Rep shapes and
/// the ASSEMBLY, INSTANCE, and TRANSFORM records of `parts`.
pub fn write_transmit_stream_with_parts(
    ir: &CadIr,
    profile: &EmitterProfile<'_>,
    parts: &PartStructure,
) -> Result<Vec<u8>, CodecError> {
    write_stream(ir, profile, parts, TRANSMIT_DESCRIPTION)
}

fn write_stream(
    ir: &CadIr,
    profile: &EmitterProfile<'_>,
    parts: &PartStructure,
    description: &str,
) -> Result<Vec<u8>, CodecError> {
    if let Some(body) = ir
        .geometry
        .bodies
        .iter()
        .find(|body| profile.refused_body_kinds.contains(&body.kind))
    {
        return Err(CodecError::NotImplemented(format!(
            "{} cannot write {:?} body {} as a solid lump",
            profile.product_label, body.kind, body.id
        )));
    }
    let mut sources = Sources {
        ir,
        indices: Indices::default(),
        fins: Fins::default(),
        surface_plans: BTreeMap::new(),
        curve_plans: BTreeMap::new(),
        pcurve_carriers: BTreeMap::new(),
        surface_curves: Vec::new(),
        trimmed_curves: Vec::new(),
        edge_trims: BTreeMap::new(),
        coedge_pcurves: BTreeMap::new(),
        coedge_use_curves: BTreeMap::new(),
        profile,
        parts,
        parts_indices: assembly::PartIndices::default(),
        owners: Owners::new(ir),
        reversed_nurbs_offsets: crate::xt::carrier::offset::reversed_nurbs_offsets(ir),
        mesh_normals: mesh::shading(ir),
    };
    sources.indices.next = 2;
    allocate_indices(&mut sources)?;
    allocate_fins(&mut sources)?;
    assembly::allocate(&mut sources)?;
    let meshes = sources
        .surface_plans
        .values()
        .any(|plan| matches!(plan, SurfacePlan::Mesh(_)));
    let polylines = sources
        .curve_plans
        .values()
        .any(|plan| matches!(plan, CurvePlan::Polyline(_)));
    let support_data = sources.curve_plans.values().any(
        |plan| matches!(plan, CurvePlan::Intersection(intersection) if intersection.data.is_some()),
    );
    let maximum = [
        (meshes, mesh::MAXIMUM_NODE_TYPE),
        (polylines, polyline::MAXIMUM_NODE_TYPE),
        (support_data, intersection::MAXIMUM_NODE_TYPE),
    ]
    .into_iter()
    .filter_map(|(stated, maximum)| stated.then_some(maximum))
    .max();
    let mut out = if let Some(maximum) = maximum {
        Sink {
            bytes: write_transmit_header(description, EMBEDDED_SCHEMA, Some(maximum))?,
            declared: Some(std::collections::BTreeSet::new()),
        }
    } else {
        Sink {
            bytes: write_transmit_header(description, TRANSMIT_SCHEMA, None)?,
            declared: None,
        }
    };
    write_points(&mut out, &mut sources)?;
    write_vertices(&mut out, &mut sources)?;
    write_fins(&mut out, &mut sources)?;
    write_edges(&mut out, &mut sources)?;
    write_loops(&mut out, &mut sources)?;
    write_faces(&mut out, &mut sources)?;
    write_shells(&mut out, &mut sources)?;
    write_regions(&mut out, &mut sources)?;
    write_bodies(&mut out, &mut sources)?;
    assembly::write(&mut out, &sources)?;
    write_surfaces(&mut out, &mut sources)?;
    write_curves(&mut out, &mut sources)?;
    write_pcurve_families(&mut out, &mut sources)?;
    write_colour_attributes(&mut out, &mut sources)?;
    out.extend_from_slice(&kind::TERMINATOR.to_be_bytes());
    Fields { bytes: &mut out }.ptr(1)?;
    Ok(out.bytes)
}

/// The `PS` transmit header of `parasolid.md` §1: description, schema token,
/// the maximum node type of an embedded schema, and zero user fields.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the description or the schema token
/// exceeds its `u32` length field.
pub fn write_transmit_header(
    description: &str,
    schema: &str,
    maximum: Option<u16>,
) -> Result<Vec<u8>, CodecError> {
    let description_length = u32::try_from(description.len())
        .map_err(|_| CodecError::malformed("XT transmit description exceeds u32"))?;
    let schema_length = u32::try_from(schema.len())
        .map_err(|_| CodecError::malformed("XT transmit schema token exceeds u32"))?;
    let mut out = Vec::new();
    out.extend_from_slice(b"PS");
    out.extend_from_slice(&description_length.to_be_bytes());
    out.extend_from_slice(description.as_bytes());
    out.extend_from_slice(&schema_length.to_be_bytes());
    out.extend_from_slice(schema.as_bytes());
    if let Some(maximum) = maximum {
        out.extend_from_slice(&maximum.to_be_bytes());
    }
    out.extend_from_slice(&0_u32.to_be_bytes());
    Ok(out)
}

/// Assign the XMT indices of every node this writer states.
fn allocate_indices(sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for body in &sources.ir.geometry.bodies {
        allocate(
            &mut sources.indices.bodies,
            body.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for region in &sources.ir.geometry.regions {
        allocate(
            &mut sources.indices.regions,
            region.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for shell in &sources.ir.geometry.shells {
        allocate(
            &mut sources.indices.shells,
            shell.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for face in &sources.ir.geometry.faces {
        allocate(
            &mut sources.indices.faces,
            face.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for loop_ in &sources.ir.geometry.loops {
        allocate(
            &mut sources.indices.loops,
            loop_.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for coedge in &sources.ir.geometry.coedges {
        allocate(
            &mut sources.indices.coedges,
            coedge.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for edge in &sources.ir.geometry.edges {
        allocate(
            &mut sources.indices.edges,
            edge.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for vertex in &sources.ir.geometry.vertices {
        allocate(
            &mut sources.indices.vertices,
            vertex.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for point in &sources.ir.geometry.points {
        allocate(
            &mut sources.indices.points,
            point.id.clone(),
            &mut sources.indices.next,
        )?;
    }
    for surface in &sources.ir.geometry.surfaces {
        let plan = match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => {
                SurfacePlan::Analytic { kind: kind::PLANE }
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => SurfacePlan::Analytic {
                kind: kind::CYLINDER,
            },
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
                let ratio = cone.ratio().get();
                let half_angle = cone.half_angle().get();
                if ratio != 1.0 {
                    return Err(CodecError::NotImplemented(format!(
                        "{} cannot write the elliptical cone carrier of surface {} \
                         as a reference circular cone",
                        sources.profile.product_label, surface.id
                    )));
                }
                if !(half_angle > 0.0 && half_angle < std::f64::consts::FRAC_PI_2) {
                    return Err(CodecError::NotImplemented(format!(
                        "{} cannot write the cone carrier of surface {} as a reference cone \
                         with an acute positive half-angle",
                        sources.profile.product_label, surface.id
                    )));
                }
                SurfacePlan::Analytic { kind: kind::CONE }
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => {
                SurfacePlan::Analytic { kind: kind::SPHERE }
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => {
                SurfacePlan::Analytic { kind: kind::TORUS }
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) => {
                SurfacePlan::Nurbs(NurbsIds {
                    descriptor: sources.take()?,
                    data: sources.take()?,
                    vertices: sources.take()?,
                    arrays: [
                        sources.take()?,
                        sources.take()?,
                        sources.take()?,
                        sources.take()?,
                    ],
                })
            }
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } => procedural_surface_plan(sources, surface, construction)?,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)) => {
                SurfacePlan::Mesh(mesh::plan(sources, &surface.id, polygonal)?)
            }
            _ => {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write the {} XT surface carrier of surface {}",
                    sources.profile.product_label,
                    describe::surface_kind(sources.ir, &surface.geometry),
                    surface.id
                )));
            }
        };
        allocate(
            &mut sources.indices.surfaces,
            surface.id.clone(),
            &mut sources.indices.next,
        )?;
        sources.surface_plans.insert(surface.id.clone(), plan);
    }
    let chart_index = intersection::ChartIndex::new(sources.ir);
    let ir = sources.ir;
    let lane_index = std::cell::OnceCell::new();
    let arena = DecodeArena::new();
    let context = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let lane_budget = GeometryWorkBudget::from_context(
        &context,
        model_geometry_work_limit(MAX_ADAPTIVE_GEOMETRY_WORK, ir.geometry.coedges.len()),
    );
    let unattached = unattached_coedge_supports(ir);
    for curve in &sources.ir.geometry.curves {
        let plan = match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => {
                CurvePlan::Analytic { kind: kind::LINE }
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) => {
                CurvePlan::Analytic { kind: kind::CIRCLE }
            }
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_)) => CurvePlan::Analytic {
                kind: kind::ELLIPSE,
            },
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) => CurvePlan::Nurbs(NurbsIds {
                descriptor: sources.take()?,
                data: sources.take()?,
                vertices: sources.take()?,
                arrays: [sources.take()?, sources.take()?, 0, 0],
            }),
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(geometry)) => {
                polyline::base_parameter(geometry)?;
                CurvePlan::Polyline(polyline::PolylinePlan {
                    data: sources.take()?,
                    values: sources.take()?,
                })
            }
            geometry @ CurveGeometry::Procedural { cache: Some(_), .. } => {
                let chart = intersection::chart(
                    &chart_index,
                    geometry,
                    intersection::BlendSupports::Admitted,
                )
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "{} cannot write the {} XT curve carrier of curve {}",
                        sources.profile.product_label,
                        describe::curve_kind(sources.ir, &curve.geometry),
                        curve.id
                    ))
                })?;
                let chart_xmt = sources.take()?;
                let limits = [sources.take()?, sources.take()?];
                let lanes = chart.transferred_lanes(
                    lane_index.get_or_init(|| ModelIndex::new_model_only(ir)),
                    &lane_budget,
                    |surface| !unattached.contains(&(&curve.id, surface)),
                )?;
                let data = match support_lane_values(sources, &chart, lanes) {
                    Some(values) => Some(intersection::SupportData::new(sources.take()?, values)),
                    None => None,
                };
                CurvePlan::Intersection(intersection::IntersectionPlan {
                    chart,
                    chart_xmt,
                    limits,
                    data,
                })
            }
            geometry => {
                if let Some(plan) = surface_curve_plan(sources, geometry)? {
                    plan
                } else {
                    return Err(CodecError::NotImplemented(format!(
                        "{} cannot write the {} XT curve carrier of curve {}",
                        sources.profile.product_label,
                        describe::curve_kind(sources.ir, &curve.geometry),
                        curve.id
                    )));
                }
            }
        };
        allocate(
            &mut sources.indices.curves,
            curve.id.clone(),
            &mut sources.indices.next,
        )?;
        sources.curve_plans.insert(curve.id.clone(), plan);
    }
    allocate_pcurves(sources)?;
    allocate_edge_trims(sources)?;
    for face in &sources.ir.geometry.faces {
        if face.color.is_none() {
            continue;
        }
        let attribute = sources.take()?;
        sources
            .indices
            .face_attributes
            .insert(face.id.clone(), attribute);
        let values = sources.take()?;
        sources
            .indices
            .face_colour_values
            .insert(face.id.clone(), values);
    }
    if sources.indices.colour_identifier.is_none() && !sources.indices.face_attributes.is_empty() {
        let identifier = sources.take()?;
        sources.indices.colour_identifier = Some(identifier);
        let definition = sources.take()?;
        sources.indices.colour_definition = Some(definition);
    }
    for body in &sources.ir.geometry.bodies {
        let mut body_regions = sources.ir.geometry.stated_body_regions(&body.id).peekable();
        if body_regions.peek().is_none() {
            Err(CodecError::NotImplemented(format!(
                "{} cannot write the region-free XT body {} as a solid lump",
                sources.profile.product_label, body.id
            )))?;
        }
        for region in body_regions {
            if region.stated_shells().next().is_none() {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write the shell-free XT region {}",
                    sources.profile.product_label, region.id
                )));
            }
        }
    }
    Ok(())
}

/// Assign one fin to every coedge and two fins to every edge.
fn allocate_fins(sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut by_edge: BTreeMap<EdgeId, Vec<CoedgeId>> = BTreeMap::new();
    for coedge in &sources.ir.geometry.coedges {
        by_edge
            .entry(coedge.edge.clone())
            .or_default()
            .push(coedge.id.clone());
    }
    for coedge in &sources.ir.geometry.coedges {
        let xmt = sources.take()?;
        sources.fins.coedges.insert(coedge.id.clone(), xmt);
    }
    for edge in &sources.ir.geometry.edges {
        let coedges: &[CoedgeId] = by_edge.get(&edge.id).map_or(&[], Vec::as_slice);
        match coedges {
            [first, second] => {
                let ends = need(&sources.fins.coedges, first, "coedge fin")?;
                let starts = need(&sources.fins.coedges, second, "coedge fin")?;
                sources
                    .fins
                    .edges
                    .insert(edge.id.clone(), EdgeFins { ends, starts });
            }
            [first] => {
                let ends = need(&sources.fins.coedges, first, "coedge fin")?;
                let starts = sources.take()?;
                sources
                    .fins
                    .edges
                    .insert(edge.id.clone(), EdgeFins { ends, starts });
            }
            [] => {
                let ends = sources.take()?;
                let starts = sources.take()?;
                sources
                    .fins
                    .edges
                    .insert(edge.id.clone(), EdgeFins { ends, starts });
            }
            _ => {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write the non-manifold XT edge {} in the transmit form",
                    sources.profile.product_label, edge.id
                )));
            }
        }
    }
    for loop_ in &sources.ir.geometry.loops {
        if matches!(loop_.boundary, LoopBoundary::Vertex { .. }) {
            let fin = sources.take()?;
            sources.fins.vertex_loops.insert(loop_.id.clone(), fin);
        }
    }
    Ok(())
}

/// The relative distance within which a pcurve range end equals the pcurve
/// domain end: the rounding of an accumulated chart parameter.
const EPS_PCURVE_RANGE_DOMAIN_RELATIVE: f64 = 1.0e-12;

/// The interval on which a FIN evaluates its pcurve: the use range, else the
/// pcurve range when that range is narrower than the pcurve domain.
fn use_interval(use_: &PcurveUse, pcurve: Option<&Pcurve>) -> Option<[f64; 2]> {
    if let Some(range) = use_.parameter_range {
        return Some(range.endpoints());
    }
    let pcurve = pcurve?;
    let range = pcurve.parameter_range()?.get();
    let ordered = crate::xt::carrier::pcurves::ordered_parameter_range(range)?;
    let Some(domain) = crate::xt::carrier::pcurves::pcurve_parameter_range(&pcurve.geometry) else {
        return Some(range);
    };
    let scale = domain
        .iter()
        .chain(&ordered)
        .fold(domain[1] - domain[0], |scale, value| scale.max(value.abs()));
    let tolerance = EPS_PCURVE_RANGE_DOMAIN_RELATIVE * scale;
    let whole = ordered
        .iter()
        .zip(domain)
        .all(|(end, domain_end)| (end - domain_end).abs() <= tolerance);
    (!whole).then_some(range)
}

/// The interval on which a FIN evaluates its pcurve use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum FinInterval {
    /// The use range, or the pcurve range narrower than the pcurve domain.
    Stated([f64; 2]),
    /// The interval over which a pcurve with no range reaches the edge ends.
    Derived([f64; 2]),
    /// A pcurve with no range whose ends reach the edge ends over no interval.
    Unreached,
    /// A pcurve with no range that evaluates over its domain.
    Domain,
}

impl FinInterval {
    /// The stated or derived interval.
    pub(super) const fn interval(self) -> Option<[f64; 2]> {
        match self {
            Self::Stated(interval) | Self::Derived(interval) => Some(interval),
            Self::Unreached | Self::Domain => None,
        }
    }
}

/// The pcurves of a model and the intervals of their FIN uses.
pub(super) struct FinIntervals<'a> {
    pcurves: BTreeMap<&'a PcurveId, &'a Pcurve>,
    extent_model: pcurve_extent::ExtentModel<'a>,
}

impl<'a> FinIntervals<'a> {
    pub(super) fn new(ir: &'a CadIr) -> Self {
        Self {
            pcurves: ir
                .geometry
                .pcurves
                .iter()
                .map(|pcurve| (&pcurve.id, pcurve))
                .collect(),
            extent_model: pcurve_extent::ExtentModel::new(ir),
        }
    }

    /// The pcurve that `use_` names.
    pub(super) fn pcurve(&self, use_: &PcurveUse) -> Option<&'a Pcurve> {
        self.pcurves.get(&use_.pcurve).copied()
    }

    /// The interval on which the FIN of `coedge` evaluates `use_`.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub(super) fn of(
        &self,
        coedge: &cadmpeg_ir::topology::Coedge,
        use_: &PcurveUse,
    ) -> Result<FinInterval, cadmpeg_core::decode::ResourceLimit> {
        let pcurve = self.pcurve(use_);
        if let Some(interval) = use_interval(use_, pcurve) {
            return Ok(FinInterval::Stated(interval));
        }
        let Some(pcurve) = pcurve else {
            return Ok(FinInterval::Domain);
        };
        if matches!(pcurve.geometry, PcurveGeometry::Nurbs { .. }) {
            return Ok(FinInterval::Domain);
        }
        Ok(self
            .extent_model
            .use_interval(coedge, pcurve)?
            .map_or(FinInterval::Unreached, FinInterval::Derived))
    }
}

/// Allocate the parameter-space curve records and their surface-curve bindings.
fn allocate_pcurves(sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let fin_intervals = FinIntervals::new(sources.ir);
    let surfaces: BTreeMap<&SurfaceId, &cadmpeg_ir::geometry::Surface> = sources
        .ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, surface))
        .collect();
    let mut extents: BTreeMap<&PcurveId, [f64; 2]> = BTreeMap::new();
    let mut derived: BTreeMap<&CoedgeId, [f64; 2]> = BTreeMap::new();
    for (coedge, use_) in sources
        .ir
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(move |use_| (coedge, use_)))
    {
        let fin_interval = fin_intervals.of(coedge, use_)?;
        if let FinInterval::Derived(found) = fin_interval {
            derived.insert(&coedge.id, found);
        }
        if let Some([first, second]) = fin_interval.interval() {
            let extent = extents
                .entry(&use_.pcurve)
                .or_insert([first.min(second), first.max(second)]);
            extent[0] = extent[0].min(first.min(second));
            extent[1] = extent[1].max(first.max(second));
        }
    }
    let mut loop_surface: BTreeMap<LoopId, SurfaceId> = BTreeMap::new();
    for face in &sources.ir.geometry.faces {
        for loop_id in face.loops.stated() {
            loop_surface.insert(loop_id.clone(), face.surface.clone());
        }
    }
    for coedge in &sources.ir.geometry.coedges {
        if let Some(use_curve) = &coedge.use_curve {
            if !coedge.pcurves.is_empty() {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot state both a parameter-space curve and a local 3D curve on \
                     coedge {}: a FIN states one curve reference",
                    sources.profile.product_label, coedge.id
                )));
            }
            let curve = need(&sources.indices.curves, &use_curve.curve, "curve")?;
            let parameters = use_curve.parameter_range.endpoints();
            if parameters[0] == parameters[1] {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write the degenerate local curve interval of coedge {}",
                    sources.profile.product_label, coedge.id
                )));
            }
            let trimmed = sources.take()?;
            sources.coedge_use_curves.insert(
                coedge.id.clone(),
                UseCurvePlan {
                    trimmed,
                    curve,
                    parameters,
                },
            );
            continue;
        }
        let mut uses = coedge.pcurves.iter();
        let Some(use_) = uses.next() else {
            continue;
        };
        if uses.next().is_some() {
            return Err(CodecError::NotImplemented(format!(
                "{} cannot write multiple parameter-space curves on coedge {}: a FIN states \
                 one curve reference",
                sources.profile.product_label, coedge.id
            )));
        }
        let pcurve = fin_intervals
            .pcurve(use_)
            .ok_or_else(|| CodecError::malformed("XT transmit coedge names a missing pcurve"))?;
        let surface_id = loop_surface
            .get(&coedge.owner_loop)
            .ok_or_else(|| CodecError::malformed("XT transmit loop names no face surface"))?
            .clone();
        let surface = *surfaces
            .get(&surface_id)
            .ok_or_else(|| CodecError::malformed("XT transmit face names a missing surface"))?;
        let unit_class = support_pcurve_unit_class(&sources.owners, &surfaces, &surface.geometry);
        let stated = use_interval(use_, Some(pcurve));
        if let Some(carrier) = sources.pcurve_carriers.get(&pcurve.id) {
            if carrier.unit_class != unit_class {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write pcurve {} on surfaces with different parameter units",
                    sources.profile.product_label, pcurve.id
                )));
            }
        } else {
            let extent = extents
                .get(&pcurve.id)
                .copied()
                .or_else(|| crate::xt::carrier::pcurves::pcurve_parameter_range(&pcurve.geometry))
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "{} cannot write pcurve {}: its ends reach the ends of its edges \
                         over no interval",
                        sources.profile.product_label, pcurve.id
                    ))
                })?;
            let carrier =
                build_pcurve_carrier(&pcurve.geometry, &pcurve.id, unit_class, extent, sources)?;
            sources.pcurve_carriers.insert(pcurve.id.clone(), carrier);
        }
        let (main, parameters, domain) = sources
            .pcurve_carriers
            .get(&pcurve.id)
            .map(|carrier| {
                (
                    carrier.main,
                    carrier.parameters,
                    [
                        carrier.knots.first().copied(),
                        carrier.knots.last().copied(),
                    ],
                )
            })
            .ok_or_else(|| CodecError::malformed("XT transmit pcurve has no carrier"))?;
        // A derived interval that is the whole carrier domain states no trim.
        let stated = stated.or_else(|| {
            derived
                .get(&coedge.id)
                .copied()
                .filter(|interval| interval.map(|value| Some(parameters.written(value))) != domain)
        });
        let basis = if let Some(interval) = stated {
            let xmt = sources.take()?;
            sources.trimmed_curves.push(TrimmedCurvePlan {
                xmt,
                basis: main,
                endpoints: interval.map(|value| parameters.written(value)),
            });
            xmt
        } else {
            main
        };
        let xmt = sources.take()?;
        let tolerance = pcurve
            .metadata
            .fit_tolerance()
            .map_or(0.0, |tolerance| metres(tolerance.get(), sources.profile));
        sources.surface_curves.push(SurfaceCurvePlan {
            xmt,
            surface: surface_id,
            basis,
            tolerance,
        });
        sources.coedge_pcurves.insert(coedge.id.clone(), xmt);
    }
    Ok(())
}

/// Allocate one `TRIMMED_CURVE` for each edge that bounds a B-spline,
/// intersection, line, circle, or ellipse carrier. The decoder reads an
/// untrimmed edge on these carriers with no interval, or with the full
/// B-spline or chart domain. The parameters are in the native unit of the
/// basis: knot and chart parameters unscaled, a line distance in metres, and
/// a circle or ellipse angle in radians.
fn allocate_edge_trims(sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for edge in &sources.ir.geometry.edges {
        let cadmpeg_ir::topology::EdgeCarrier::Bounded(curve, interval) = &edge.carrier else {
            continue;
        };
        let endpoints = interval.endpoints();
        let endpoints = match sources.curve_plans.get(curve) {
            Some(CurvePlan::Nurbs(_) | CurvePlan::Intersection(_)) => endpoints,
            Some(CurvePlan::Analytic { kind: kind::LINE }) if sources.profile.line_edge_trims => {
                endpoints.map(|endpoint| metres(endpoint, sources.profile))
            }
            Some(CurvePlan::Analytic {
                kind: kind::CIRCLE | kind::ELLIPSE,
            }) => endpoints,
            _ => continue,
        };
        let basis = need(&sources.indices.curves, curve, "curve")?;
        let xmt = sources.take()?;
        sources.edge_trims.insert(
            edge.id.clone(),
            TrimmedCurvePlan {
                xmt,
                basis,
                endpoints,
            },
        );
    }
    Ok(())
}

/// The surface-curve plan of a procedural parametric surface curve.
///
/// The plan states one `SP_CURVE` record over the B-spline parameter-space curve
/// of the first support side. The shared decoder reads an edge `SP_CURVE` back as
/// a parametric surface curve over the full knot range of that B-spline, so the
/// plan covers a construction whose second side is empty, whose first side
/// states a B-spline on a solved surface with no explicit interval, and whose
/// interval is that full knot range.
fn surface_curve_plan(
    sources: &mut Sources<'_>,
    geometry: &CurveGeometry,
) -> Result<Option<CurvePlan>, CodecError> {
    let CurveGeometry::Procedural {
        construction,
        cache: None,
    } = geometry
    else {
        return Ok(None);
    };
    let Some(procedural) = sources.owners.procedural_curves.get(construction) else {
        return Ok(None);
    };
    let ProceduralCurveDefinition::SurfaceCurve {
        family:
            SurfaceCurveFamily::Parametric {
                context,
                tail: None,
            },
        ..
    } = procedural.definition()
    else {
        return Ok(None);
    };
    let [side, other] = context.sides();
    if other.surface.is_some() || other.pcurve.is_some() {
        return Ok(None);
    }
    let (Some(surface_id), Some(pcurve)) = (&side.surface, &side.pcurve) else {
        return Ok(None);
    };
    if pcurve.parameter_range.is_some() {
        return Ok(None);
    }
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        return Ok(None);
    };
    let knots = nurbs.knots().as_slice();
    let (Some(first), Some(last)) = (knots.first(), knots.last()) else {
        return Ok(None);
    };
    let interval = [*first, *last];
    // The reader takes the TRIMMED_CURVE interval as stated, also where it
    // leaves the B-curve domain, so the interval is written as decoded.
    let range = context.parameter_range().endpoints();
    if !sources.surface_plans.contains_key(surface_id) {
        return Ok(None);
    }
    let Some(surface) = sources
        .owners
        .surfaces_by_id
        .get(surface_id)
        .map(|surface| &surface.geometry)
    else {
        return Ok(None);
    };
    let unit_class =
        support_pcurve_unit_class(&sources.owners, &sources.owners.surfaces_by_id, surface);
    let basis = build_pcurve_carrier(
        &pcurve.geometry,
        construction,
        unit_class,
        interval,
        sources,
    )?;
    let trim = if range == interval {
        None
    } else {
        Some((
            sources.take()?,
            range.map(|value| basis.parameters.written(value)),
        ))
    };
    Ok(Some(CurvePlan::SurfaceCurve {
        surface: surface_id.clone(),
        basis,
        trim,
    }))
}

/// One admitted serialized parameter-space curve.
struct SerializedPcurve {
    degree: u32,
    rational: bool,
    periodic: bool,
    poles: Vec<f64>,
    multiplicities: Vec<u16>,
    knots: Vec<f64>,
    unit_class: PcurveUnits,
}

/// Build one serialized parameter-space curve record set.
fn build_pcurve_carrier(
    geometry: &PcurveGeometry,
    id: &dyn std::fmt::Display,
    unit_class: PcurveUnits,
    extent: [f64; 2],
    sources: &mut Sources<'_>,
) -> Result<PcurveCarrier, CodecError> {
    let mut parameters = PcurveParameters::Same;
    let serialized = match geometry {
        PcurveGeometry::Line(line) => {
            let origin = line.origin().as_raw();
            let direction = line.direction().as_raw();
            if extent[0] >= extent[1] {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write the line parameter-space curve {} over an empty interval",
                    sources.profile.product_label, id
                )));
            }
            let at = |parameter: f64| {
                [
                    origin.u + direction.u * parameter,
                    origin.v + direction.v * parameter,
                ]
            };
            let serialized_origin =
                serialized_pcurve_uv(unit_class, sources.profile, at(extent[0]));
            let serialized_end = serialized_pcurve_uv(unit_class, sources.profile, at(extent[1]));
            SerializedPcurve {
                degree: 1,
                rational: false,
                periodic: false,
                poles: vec![
                    serialized_origin[0],
                    serialized_origin[1],
                    serialized_end[0],
                    serialized_end[1],
                ],
                multiplicities: vec![2, 2],
                knots: extent.to_vec(),
                unit_class,
            }
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let rational = nurbs.weights().is_some();
            let mut poles = Vec::new();
            for (index, point) in nurbs.pole_rows().points().into_iter().enumerate() {
                let raw = point.get();
                if rational {
                    let weight = nurbs
                        .weights()
                        .and_then(|weights| weights.get(index).copied())
                        .map(cadmpeg_ir::scalar::NonZeroReal::get)
                        .ok_or_else(|| {
                            CodecError::malformed("XT transmit pcurve weight lane is short")
                        })?;
                    poles.extend(serialized_pcurve_pole(
                        unit_class,
                        sources.profile,
                        [raw.u, raw.v],
                        weight,
                    ));
                    poles.push(weight);
                } else {
                    poles.extend(serialized_pcurve_uv(
                        unit_class,
                        sources.profile,
                        [raw.u, raw.v],
                    ));
                }
            }
            let unique = unique_knots(nurbs.knots().as_slice())?;
            SerializedPcurve {
                degree: nurbs.degree(),
                rational,
                periodic: nurbs.periodic(),
                poles,
                multiplicities: unique
                    .iter()
                    .map(|(_, multiplicity)| *multiplicity)
                    .collect(),
                knots: unique.iter().map(|(knot, _)| *knot).collect(),
                unit_class,
            }
        }
        PcurveGeometry::Parabola(parabola) => {
            if extent[0] >= extent[1] {
                return Err(CodecError::NotImplemented(format!(
                    "{} cannot write the parabola parameter-space curve {} over an empty interval",
                    sources.profile.product_label, id
                )));
            }
            let vertex = parabola.vertex().as_raw();
            let x_axis = parabola.x_axis().as_raw();
            let y_axis = parabola.y_axis().as_raw();
            let mut poles = Vec::with_capacity(6);
            for ir_point in parabola_poles(
                [vertex.u, vertex.v],
                [[x_axis.u, x_axis.v], [y_axis.u, y_axis.v]],
                parabola.focal_distance().get(),
                extent,
            ) {
                poles.extend(serialized_pcurve_uv(unit_class, sources.profile, ir_point));
            }
            SerializedPcurve {
                degree: 2,
                rational: false,
                periodic: false,
                poles,
                multiplicities: vec![3, 3],
                knots: extent.to_vec(),
                unit_class,
            }
        }
        harmonic @ (PcurveGeometry::Circle(_)
        | PcurveGeometry::Ellipse(_)
        | PcurveGeometry::Harmonic(_)) => {
            let (center, axes) = harmonic_pcurve_axes(harmonic)
                .ok_or_else(|| CodecError::malformed("XT transmit harmonic pcurve has no axes"))?;
            let quarter = std::f64::consts::FRAC_PI_2;
            let start = (extent[0] / quarter).floor() * quarter;
            let span = ((extent[1] - start) / quarter).ceil();
            let arcs = (HARMONIC_TURN_ARCS..=HARMONIC_MAXIMUM_ARCS)
                .find(|arcs| span <= f64::from(*arcs))
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "{} cannot write the harmonic parameter-space curve {} over more than \
                         two turns",
                        sources.profile.product_label, id
                    ))
                })?;
            parameters = PcurveParameters::QuarterArcs { start, arcs };
            let mut poles = Vec::with_capacity(6 * usize::from(arcs) + 3);
            for (ir_point, weight) in quarter_arc_poles(center, axes, start, arcs) {
                poles.extend(serialized_pcurve_pole(
                    unit_class,
                    sources.profile,
                    ir_point,
                    weight,
                ));
                poles.push(weight);
            }
            let multiplicities = (0..=arcs)
                .map(|index| {
                    if index == 0 || index == arcs {
                        3_u16
                    } else {
                        2
                    }
                })
                .collect();
            let knots = (0..=arcs)
                .map(|index| start + quarter * f64::from(index))
                .collect();
            SerializedPcurve {
                degree: 2,
                rational: true,
                periodic: false,
                poles,
                multiplicities,
                knots,
                unit_class,
            }
        }
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "{} cannot write the analytic parameter-space curve {} as a reference B-spline",
                sources.profile.product_label, id
            )));
        }
    };
    let main = sources.take()?;
    let descriptor = sources.take()?;
    let data = sources.take()?;
    let vertices = sources.take()?;
    let mult = sources.take()?;
    let knots = sources.take()?;
    Ok(PcurveCarrier {
        main,
        ids: NurbsIds {
            descriptor,
            data,
            vertices,
            arrays: [mult, knots, 0, 0],
        },
        degree: serialized.degree,
        rational: serialized.rational,
        periodic: serialized.periodic,
        poles: serialized.poles,
        multiplicities: serialized.multiplicities,
        knots: serialized.knots,
        unit_class: serialized.unit_class,
        parameters,
    })
}

/// The serialized parameter units of one parameter-space curve.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PcurveUnits {
    /// The unit class: the lane order and the lanes stated in metres.
    class: u8,
    /// The factor from the neutral `v` parameter to the written `v`
    /// parameter. A linear sweep with a sweep vector of length `L` is written
    /// with the unit direction, so its written `v` is `L` times the neutral
    /// `v`; every other surface keeps its `v`.
    v_scale: f64,
}

impl PcurveUnits {
    /// The units of `class` with the neutral `v` parameter.
    const fn of(class: u8) -> Self {
        Self {
            class,
            v_scale: 1.0,
        }
    }
}

/// The pcurve units of `surface`, with a linear sweep of `ir` stated in
/// the units of its sweep and section parameters, an axis revolution of `ir`
/// stated as the profile parameter and then the angle, and an offset stated
/// in the units of its recursive support in `surfaces`.
fn support_pcurve_unit_class(
    owners: &Owners<'_>,
    surfaces: &BTreeMap<&SurfaceId, &cadmpeg_ir::geometry::Surface>,
    surface: &SurfaceGeometry,
) -> PcurveUnits {
    let definitions = |id: &ProceduralSurfaceId| owners.definitions.get(id).copied();
    let surface_of = |id: &SurfaceId| surfaces.get(id).map(|surface| &surface.geometry);
    let surface =
        crate::xt::carrier::offset::parameterization_support(surface, &definitions, &surface_of)
            .unwrap_or(surface);
    let definition = match surface {
        SurfaceGeometry::Procedural { construction, .. } => definitions(construction),
        SurfaceGeometry::Solved(_) => None,
    };
    let line = |id: &CurveId| owners.lines.get(id).copied().unwrap_or(false);
    let (class, v_scale) = match definition {
        Some(ProceduralSurfaceDefinition::LinearSweep(sweep)) => (
            u8::from(!line(sweep.directrix())),
            restated_sweep_length(sweep).unwrap_or(1.0),
        ),
        Some(ProceduralSurfaceDefinition::AxisRevolution(rev)) => {
            (if line(rev.directrix()) { 3 } else { 4 }, 1.0)
        }
        _ => (pcurve_unit_class(surface).class, 1.0),
    };
    PcurveUnits { class, v_scale }
}

fn pcurve_unit_class(surface: &SurfaceGeometry) -> PcurveUnits {
    PcurveUnits::of(match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => 0,
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_),
        ) => 1,
        _ => 2,
    })
}

/// The `INTERSECTION_DATA` values of the complete support lanes of `chart`, each
/// in the pcurve parameter order and units of its support surface.
/// The edge curve and face surface of each coedge without a pcurve.
fn unattached_coedge_supports(ir: &CadIr) -> BTreeSet<(&CurveId, &SurfaceId)> {
    let model = &ir.geometry;
    let face_surfaces: BTreeMap<_, _> = model
        .faces
        .iter()
        .map(|face| (&face.id, &face.surface))
        .collect();
    let loop_surfaces: BTreeMap<_, _> = model
        .loops
        .iter()
        .filter_map(|loop_| Some((&loop_.id, *face_surfaces.get(&loop_.face)?)))
        .collect();
    let edge_curves: BTreeMap<_, _> = model
        .edges
        .iter()
        .filter_map(|edge| Some((&edge.id, edge.curve()?)))
        .collect();
    model
        .coedges
        .iter()
        .filter(|coedge| coedge.pcurves.is_empty())
        .filter_map(|coedge| {
            Some((
                *edge_curves.get(&coedge.edge)?,
                *loop_surfaces.get(&coedge.owner_loop)?,
            ))
        })
        .collect()
}

fn support_lane_values(
    sources: &Sources<'_>,
    chart: &intersection::Chart,
    lanes: [Option<&[Point2]>; 2],
) -> Option<(u8, Vec<f64>)> {
    let lanes = [0, 1].map(|side| {
        let lane = lanes[side]?;
        let surface = sources
            .owners
            .surfaces_by_id
            .get(chart.supports[side].as_ref()?)?;
        let unit_class = support_pcurve_unit_class(
            &sources.owners,
            &sources.owners.surfaces_by_id,
            &surface.geometry,
        );
        Some(
            lane.iter()
                .map(|point| serialized_pcurve_uv(unit_class, sources.profile, [point.u, point.v]))
                .collect(),
        )
    });
    intersection::support_values(lanes)
}

/// Convert one neutral parameter pair into the serialized parameter units of
/// `unit_class`. Classes 3 and 4 state the profile parameter first and the
/// angle second; class 3 states the profile parameter in metres.
fn serialized_pcurve_uv(
    unit_class: PcurveUnits,
    profile: &EmitterProfile<'_>,
    uv: [f64; 2],
) -> [f64; 2] {
    let uv = [uv[0], uv[1] * unit_class.v_scale];
    pcurve_lanes(unit_class.class).map(|(lane, in_metres)| {
        if in_metres {
            metres(uv[lane], profile)
        } else {
            uv[lane]
        }
    })
}

/// The homogeneous serialized lanes of the neutral parameter pair `uv` with
/// `weight`, in the units of `unit_class`.
fn serialized_pcurve_pole(
    unit_class: PcurveUnits,
    profile: &EmitterProfile<'_>,
    uv: [f64; 2],
    weight: f64,
) -> [f64; 2] {
    let uv = [uv[0], uv[1] * unit_class.v_scale];
    pcurve_lanes(unit_class.class).map(|(lane, in_metres)| {
        if in_metres {
            super::length::weighted_metres(uv[lane], weight, profile.length_scale)
        } else {
            super::length::weighted(uv[lane], weight)
        }
    })
}

/// The neutral lane that each serialized lane of `unit_class` states, and
/// whether it states that lane in metres.
fn pcurve_lanes(unit_class: u8) -> [(usize, bool); 2] {
    match unit_class {
        0 => [(0, true), (1, true)],
        1 => [(0, false), (1, true)],
        3 => [(1, true), (0, false)],
        4 => [(1, false), (0, false)],
        _ => [(0, false), (1, false)],
    }
}

/// Write one parameter-space B-spline with its descriptor, data, and value
/// records.
fn write_pcurve_carrier(out: &mut Sink, carrier: &PcurveCarrier) -> Result<(), CodecError> {
    let stride = if carrier.rational { 3 } else { 2 };
    let count = u32::try_from(carrier.poles.len() / stride)
        .map_err(|_| CodecError::malformed("XT pcurve pole count does not fit u32"))?;
    let knot_pairs: Vec<(f64, u16)> = carrier
        .knots
        .iter()
        .copied()
        .zip(carrier.multiplicities.iter().copied())
        .collect();
    let distinct = u32::try_from(knot_pairs.len())
        .map_err(|_| CodecError::malformed("XT pcurve knot count does not fit u32"))?;
    node(out, kind::B_CURVE, carrier.main, |f| {
        f.u32(carrier.main);
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(b'+');
        f.ptr(carrier.ids.descriptor)?;
        f.ptr(carrier.ids.data)?;
        Ok(())
    })?;
    node(out, kind::CURVE_DATA, carrier.ids.data, |f| {
        f.byte(0);
        f.ptr(1)?;
        Ok(())
    })?;
    node(out, kind::NURBS_CURVE, carrier.ids.descriptor, |f| {
        f.short(i16::try_from(carrier.degree).map_err(|_| {
            CodecError::malformed("XT pcurve degree does not fit the native short field")
        })?);
        f.u32(count);
        f.short(carrier.vertex_dim());
        f.u32(distinct);
        f.byte(1);
        f.byte(u8::from(carrier.periodic));
        f.byte(0);
        f.byte(u8::from(carrier.rational));
        f.byte(0);
        f.ptr(carrier.ids.vertices)?;
        f.ptr(carrier.ids.arrays[0])?;
        f.ptr(carrier.ids.arrays[1])?;
        Ok(())
    })?;
    write_real_array(out, carrier.ids.vertices, &carrier.poles)?;
    write_mult_array(out, carrier.ids.arrays[0], &knot_pairs)?;
    write_knot_array(out, carrier.ids.arrays[1], &knot_pairs)?;
    Ok(())
}

/// Write the parameter-space curve, trimmed-curve, and surface-curve records.
fn write_pcurve_families(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for carrier in sources.pcurve_carriers.values() {
        write_pcurve_carrier(out, carrier)?;
    }
    for trimmed in sources
        .trimmed_curves
        .iter()
        .chain(sources.edge_trims.values())
    {
        node(out, kind::TRIMMED_CURVE, trimmed.xmt, |f| {
            f.u32(trimmed.xmt);
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.byte(b'+');
            f.ptr(trimmed.basis)?;
            f.vector([0.0; 3]);
            f.vector([0.0; 3]);
            f.real(trimmed.endpoints[0]);
            f.real(trimmed.endpoints[1]);
            Ok(())
        })?;
    }
    for plan in sources.coedge_use_curves.values() {
        node(out, kind::TRIMMED_CURVE, plan.trimmed, |f| {
            f.u32(plan.trimmed);
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.byte(b'+');
            f.ptr(plan.curve)?;
            f.vector([0.0; 3]);
            f.vector([0.0; 3]);
            f.real(plan.parameters[0]);
            f.real(plan.parameters[1]);
            Ok(())
        })?;
    }
    for surface_curve in &sources.surface_curves {
        let surface = need(&sources.indices.surfaces, &surface_curve.surface, "surface")?;
        node(out, kind::SP_CURVE, surface_curve.xmt, |f| {
            f.u32(surface_curve.xmt);
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.byte(b'+');
            f.ptr(surface)?;
            f.ptr(surface_curve.basis)?;
            f.ptr(1)?;
            f.real(surface_curve.tolerance);
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the POINT records.
fn write_points(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for point in &sources.ir.geometry.points {
        let xmt = need(&sources.indices.points, &point.id, "point")?;
        let owner = sources
            .owners
            .points
            .get(&point.id)
            .map(|vertex| need(&sources.indices.vertices, vertex, "vertex"))
            .transpose()?
            .unwrap_or(1);
        let position = point.position().get();
        node(out, kind::POINT, xmt, |f| {
            f.u32(xmt);
            f.ptr(1)?;
            f.ptr(owner)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.vector([
                metres(position.x, sources.profile),
                metres(position.y, sources.profile),
                metres(position.z, sources.profile),
            ]);
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the VERTEX records.
fn write_vertices(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut free_next: BTreeMap<&VertexId, &VertexId> = BTreeMap::new();
    let mut free_previous: BTreeMap<&VertexId, &VertexId> = BTreeMap::new();
    for shell in &sources.ir.geometry.shells {
        let vertices: Vec<&VertexId> = shell.free_vertices().collect();
        for pair in vertices.windows(2) {
            if let [first, second] = pair {
                free_next.insert(first, second);
                free_previous.insert(second, first);
            }
        }
    }
    let edges = &sources.owners.edges;
    let mut first_coedges: BTreeMap<&VertexId, &CoedgeId> = BTreeMap::new();
    for coedge in &sources.ir.geometry.coedges {
        if let Some(edge) = edges.get(&coedge.edge) {
            for vertex in edge.vertices() {
                first_coedges.entry(vertex).or_insert(&coedge.id);
            }
        }
    }
    for vertex in &sources.ir.geometry.vertices {
        let xmt = need(&sources.indices.vertices, &vertex.id, "vertex")?;
        let point = need(&sources.indices.points, &vertex.point, "point")?;
        let halfedge = first_coedges
            .get(&vertex.id)
            .map(|coedge| need(&sources.fins.coedges, coedge, "coedge fin"))
            .transpose()?
            .unwrap_or(1);
        let tolerance = vertex
            .tolerance
            .map_or(0.0, |value| metres(value.get(), sources.profile));
        let previous = free_previous
            .get(&vertex.id)
            .map(|previous| need(&sources.indices.vertices, previous, "vertex"))
            .transpose()?
            .unwrap_or(1);
        let next = free_next
            .get(&vertex.id)
            .map(|next| need(&sources.indices.vertices, next, "vertex"))
            .transpose()?
            .unwrap_or(1);
        node(out, kind::VERTEX, xmt, |f| {
            f.u32(xmt);
            f.ptr(1)?;
            f.ptr(halfedge)?;
            f.ptr(previous)?;
            f.ptr(next)?;
            f.ptr(point)?;
            f.real(tolerance);
            f.ptr(1)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the FIN records.
fn write_fins(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut rings: BTreeMap<LoopId, Vec<u32>> = BTreeMap::new();
    for loop_ in &sources.ir.geometry.loops {
        let Some(LoopBoundary::Ring(ring)) = Some(&loop_.boundary) else {
            continue;
        };
        let mut fins = Vec::new();
        for coedge_id in ring.coedges() {
            fins.push(need(&sources.fins.coedges, coedge_id, "coedge fin")?);
        }
        rings.insert(loop_.id.clone(), fins);
    }
    let mut ring_steps: BTreeMap<u32, (Option<u32>, Option<u32>)> = BTreeMap::new();
    for fins in rings.values() {
        for (at, fin) in fins.iter().enumerate() {
            ring_steps.entry(*fin).or_insert((
                fins.get((at + 1) % fins.len()).copied(),
                fins.get((at + fins.len() - 1) % fins.len()).copied(),
            ));
        }
    }
    for coedge in &sources.ir.geometry.coedges {
        let xmt = need(&sources.fins.coedges, &coedge.id, "coedge fin")?;
        let loop_xmt = need(&sources.indices.loops, &coedge.owner_loop, "loop")?;
        let step = ring_steps.get(&xmt).copied();
        let (forward, backward) = step.unwrap_or((Some(xmt), Some(xmt)));
        let edge = *sources
            .owners
            .edges
            .get(&coedge.edge)
            .ok_or_else(|| CodecError::malformed("XT transmit coedge has no edge"))?;
        let edge_xmt = need(&sources.indices.edges, &edge.id, "edge")?;
        let fins = need_fins(&sources.fins.edges, &edge.id)?;
        let other = if fins.ends == xmt {
            fins.starts
        } else {
            fins.ends
        };
        let vertex = match coedge.sense {
            Sense::Forward => need(&sources.indices.vertices, &edge_ends(edge)?.end, "vertex")?,
            Sense::Reversed => need(&sources.indices.vertices, &edge_ends(edge)?.start, "vertex")?,
        };
        let curve = sources
            .coedge_use_curves
            .get(&coedge.id)
            .map(|plan| plan.trimmed)
            .or_else(|| sources.coedge_pcurves.get(&coedge.id).copied())
            .unwrap_or(1);
        node(out, kind::FIN, xmt, |f| {
            f.ptr(1)?;
            f.ptr(loop_xmt)?;
            f.ptr(forward.unwrap_or(1))?;
            f.ptr(backward.unwrap_or(1))?;
            f.ptr(vertex)?;
            f.ptr(other)?;
            f.ptr(edge_xmt)?;
            f.ptr(curve)?;
            f.ptr(1)?;
            f.sense(coedge.sense);
            Ok(())
        })?;
    }
    for loop_ in &sources.ir.geometry.loops {
        let LoopBoundary::Vertex { vertex, .. } = &loop_.boundary else {
            continue;
        };
        let fin = need(&sources.fins.vertex_loops, &loop_.id, "vertex-loop fin")?;
        let loop_xmt = need(&sources.indices.loops, &loop_.id, "loop")?;
        let vertex_xmt = need(&sources.indices.vertices, vertex, "vertex")?;
        node(out, kind::FIN, fin, |f| {
            f.ptr(1)?;
            f.ptr(loop_xmt)?;
            f.ptr(fin)?;
            f.ptr(fin)?;
            f.ptr(vertex_xmt)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.sense(Sense::Forward);
            Ok(())
        })?;
    }
    let mut use_senses: BTreeMap<&EdgeId, Vec<Sense>> = BTreeMap::new();
    for coedge in &sources.ir.geometry.coedges {
        use_senses
            .entry(&coedge.edge)
            .or_default()
            .push(coedge.sense);
    }
    let coedge_fins: std::collections::BTreeSet<u32> =
        sources.fins.coedges.values().copied().collect();
    for edge in &sources.ir.geometry.edges {
        let fins = need_fins(&sources.fins.edges, &edge.id)?;
        let edge_xmt = need(&sources.indices.edges, &edge.id, "edge")?;
        let has_coedge_ends = coedge_fins.contains(&fins.ends);
        let has_coedge_starts = coedge_fins.contains(&fins.starts);
        if !has_coedge_ends {
            let end = need(&sources.indices.vertices, &edge_ends(edge)?.end, "vertex")?;
            node(out, kind::FIN, fins.ends, |f| {
                f.ptr(1)?;
                f.ptr(1)?;
                f.ptr(fins.ends)?;
                f.ptr(fins.ends)?;
                f.ptr(end)?;
                f.ptr(fins.starts)?;
                f.ptr(edge_xmt)?;
                f.ptr(1)?;
                f.ptr(1)?;
                f.sense(Sense::Forward);
                Ok(())
            })?;
        }
        if !has_coedge_starts {
            // The partner of a single coedge runs the other way and ends where
            // the coedge begins, so the reader starts the coedge there.
            let ends = edge_ends(edge)?;
            let (vertex, sense) = match use_senses.get(&edge.id).map(Vec::as_slice) {
                Some([Sense::Reversed]) => (&ends.end, Sense::Forward),
                Some([Sense::Forward]) => (&ends.start, Sense::Reversed),
                _ => (&ends.start, Sense::Forward),
            };
            let vertex = need(&sources.indices.vertices, vertex, "vertex")?;
            node(out, kind::FIN, fins.starts, |f| {
                f.ptr(1)?;
                f.ptr(1)?;
                f.ptr(fins.starts)?;
                f.ptr(fins.starts)?;
                f.ptr(vertex)?;
                f.ptr(fins.ends)?;
                f.ptr(edge_xmt)?;
                f.ptr(1)?;
                f.ptr(1)?;
                f.sense(sense);
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// The vertices of one edge; the transmit form states a vertex at each end.
fn edge_ends(
    edge: &cadmpeg_ir::topology::Edge,
) -> Result<&cadmpeg_ir::topology::EdgeEnds, CodecError> {
    edge.ends.as_ref().ok_or_else(|| {
        CodecError::NotImplemented(format!("cannot write the vertex-free XT edge {}", edge.id))
    })
}

/// Write the EDGE records.
fn write_edges(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut wire_next: BTreeMap<EdgeId, EdgeId> = BTreeMap::new();
    let mut wire_previous: BTreeMap<EdgeId, EdgeId> = BTreeMap::new();
    for shell in &sources.ir.geometry.shells {
        let edges: Vec<&EdgeId> = shell.wire_edges().collect();
        for pair in edges.windows(2) {
            if let [first, second] = pair {
                wire_next.insert((*first).clone(), (*second).clone());
                wire_previous.insert((*second).clone(), (*first).clone());
            }
        }
    }
    for edge in &sources.ir.geometry.edges {
        let xmt = need(&sources.indices.edges, &edge.id, "edge")?;
        let fins = need_fins(&sources.fins.edges, &edge.id)?;
        let curve = match (&edge.carrier, sources.edge_trims.get(&edge.id)) {
            (_, Some(trimmed)) => trimmed.xmt,
            (
                cadmpeg_ir::topology::EdgeCarrier::Curve(curve)
                | cadmpeg_ir::topology::EdgeCarrier::Bounded(curve, _),
                None,
            ) => need(&sources.indices.curves, curve, "curve")?,
            _ => 1,
        };
        let tolerance = edge
            .tolerance
            .map_or(0.0, |value| metres(value.get(), sources.profile));
        let previous = wire_previous
            .get(&edge.id)
            .map(|previous| need(&sources.indices.edges, previous, "edge"))
            .transpose()?
            .unwrap_or(1);
        let next = wire_next
            .get(&edge.id)
            .map(|next| need(&sources.indices.edges, next, "edge"))
            .transpose()?
            .unwrap_or(1);
        node(out, kind::EDGE, xmt, |f| {
            f.u32(xmt);
            f.ptr(1)?;
            f.real(tolerance);
            f.ptr(fins.ends)?;
            f.ptr(previous)?;
            f.ptr(next)?;
            f.ptr(curve)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the LOOP records.
fn write_loops(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut next_loop: BTreeMap<LoopId, LoopId> = BTreeMap::new();
    for face in &sources.ir.geometry.faces {
        let loops = face.loops.stated().cloned().collect::<Vec<_>>();
        for pair in loops.windows(2) {
            if let [first, second] = pair {
                next_loop.insert(first.clone(), second.clone());
            }
        }
    }
    for loop_ in &sources.ir.geometry.loops {
        let xmt = need(&sources.indices.loops, &loop_.id, "loop")?;
        let face = need(&sources.indices.faces, &loop_.face, "face")?;
        let first = match &loop_.boundary {
            LoopBoundary::Ring(ring) => ring
                .coedges()
                .first()
                .map(|coedge| need(&sources.fins.coedges, coedge, "coedge fin"))
                .transpose()?
                .unwrap_or(1),
            LoopBoundary::Vertex { .. } => {
                need(&sources.fins.vertex_loops, &loop_.id, "vertex-loop fin")?
            }
        };
        let next = next_loop
            .get(&loop_.id)
            .map(|next| need(&sources.indices.loops, next, "loop"))
            .transpose()?
            .unwrap_or(1);
        node(out, kind::LOOP, xmt, |f| {
            f.u32(xmt);
            f.ptr(1)?;
            f.ptr(first)?;
            f.ptr(face)?;
            f.ptr(next)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// The FACE sense against the sense-oriented normal of its written surface
/// record. The record normal is opposite the model normal `∂u × ∂v` over a
/// `SPUN_SURF` and its offsets, whose headers state the forward sense, and
/// over an offset whose header repeats the `-` sense of its `B_SURFACE`.
fn serialized_face_sense(face: &Face, reversed_normals: &BTreeSet<SurfaceId>) -> Sense {
    match (face.sense, reversed_normals.contains(&face.surface)) {
        (Sense::Forward, true) => Sense::Reversed,
        (Sense::Reversed, true) => Sense::Forward,
        (sense, false) => sense,
    }
}

/// Write the FACE records.
fn write_faces(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut next_face: BTreeMap<FaceId, FaceId> = BTreeMap::new();
    let child_lists = sources.ir.geometry.child_lists();
    for shell in &sources.ir.geometry.shells {
        let faces = child_lists.stated_shell_faces(&shell.id);
        for pair in faces.windows(2) {
            if let [first, second] = pair {
                next_face.insert(first.id.clone(), second.id.clone());
            }
        }
    }
    let reversed_normals: BTreeSet<SurfaceId> =
        crate::xt::carrier::offset::transposed_surfaces(sources.ir)
            .into_iter()
            .chain(sources.reversed_nurbs_offsets.iter().cloned())
            .collect();
    for face in &sources.ir.geometry.faces {
        let xmt = need(&sources.indices.faces, &face.id, "face")?;
        let shell = need(&sources.indices.shells, &face.shell, "shell")?;
        let surface = need(&sources.indices.surfaces, &face.surface, "surface")?;
        let first_loop = face
            .loops
            .stated()
            .next()
            .map(|loop_id| need(&sources.indices.loops, loop_id, "loop"))
            .transpose()?
            .unwrap_or(1);
        let next = next_face
            .get(&face.id)
            .map(|next| need(&sources.indices.faces, next, "face"))
            .transpose()?
            .unwrap_or(1);
        let attribute = sources
            .indices
            .face_attributes
            .get(&face.id)
            .copied()
            .unwrap_or(1);
        let tolerance = face
            .tolerance
            .map_or(0.0, |value| metres(value.get(), sources.profile));
        node(out, kind::FACE, xmt, |f| {
            f.u32(xmt);
            f.ptr(attribute)?;
            f.real(tolerance);
            f.ptr(next)?;
            f.ptr(1)?;
            f.ptr(first_loop)?;
            f.ptr(shell)?;
            f.ptr(surface)?;
            f.sense(serialized_face_sense(face, &reversed_normals));
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the SHELL records.
///
/// A body-shape shell states a null shell chain: the reference reader admits a
/// shell as a body boundary only when `next_shell` is null. A wire shell states
/// its wireframe-edge chain through `edge` and keeps `next_shell` null too.
fn write_shells(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let mut shell_body: BTreeMap<ShellId, BodyId> = BTreeMap::new();
    for body in &sources.ir.geometry.bodies {
        for region in &sources.ir.geometry.regions {
            if region.body != body.id {
                continue;
            }
            for shell in region.stated_shells() {
                shell_body.insert(shell.clone(), body.id.clone());
            }
        }
    }
    for shell in &sources.ir.geometry.shells {
        let xmt = need(&sources.indices.shells, &shell.id, "shell")?;
        let body = shell_body
            .get(&shell.id)
            .map(|body| need(&sources.indices.bodies, body, "body"))
            .transpose()?
            .unwrap_or(1);
        let region = need(&sources.indices.regions, &shell.region, "region")?;
        let face = sources
            .ir
            .geometry
            .stated_shell_faces(&shell.id)
            .next()
            .map(|face| need(&sources.indices.faces, &face.id, "face"))
            .transpose()?
            .unwrap_or(1);
        let edge = shell
            .wire_edges()
            .next()
            .map(|edge| need(&sources.indices.edges, edge, "edge"))
            .transpose()?
            .unwrap_or(1);
        let vertex = shell
            .free_vertices()
            .next()
            .map(|vertex| need(&sources.indices.vertices, vertex, "vertex"))
            .transpose()?
            .unwrap_or(1);
        node(out, kind::SHELL, xmt, |f| {
            f.u32(xmt);
            f.ptr(1)?;
            f.ptr(body)?;
            f.ptr(1)?;
            f.ptr(face)?;
            f.ptr(edge)?;
            f.ptr(vertex)?;
            f.ptr(region)?;
            f.ptr(1)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the REGION records.
fn write_regions(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for region in &sources.ir.geometry.regions {
        let xmt = need(&sources.indices.regions, &region.id, "region")?;
        let body = need(&sources.indices.bodies, &region.body, "body")?;
        let first_shell = region
            .stated_shells()
            .next()
            .map(|shell| need(&sources.indices.shells, shell, "shell"))
            .transpose()?
            .unwrap_or(1);
        node(out, kind::REGION, xmt, |f| {
            f.u32(xmt);
            f.ptr(1)?;
            f.ptr(body)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(first_shell)?;
            f.byte(b'S');
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the BODY records.
fn write_bodies(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let highest = sources
        .indices
        .next
        .checked_sub(1)
        .ok_or_else(|| CodecError::malformed("XT transmit stream holds no node identity"))?;
    for body in &sources.ir.geometry.bodies {
        let xmt = need(&sources.indices.bodies, &body.id, "body")?;
        let first_region = sources
            .ir
            .geometry
            .stated_body_regions(&body.id)
            .next()
            .map(|region| need(&sources.indices.regions, &region.id, "region"))
            .transpose()?
            .unwrap_or(1);
        let first_shell = sources
            .ir
            .geometry
            .stated_body_regions(&body.id)
            .find_map(|region| region.stated_shells().next())
            .map(|shell| need(&sources.indices.shells, shell, "shell"))
            .transpose()?
            .unwrap_or(1);
        let body_type = match body.kind {
            BodyKind::Solid => 1,
            BodyKind::Wire => 2,
            BodyKind::Sheet => 3,
            BodyKind::General => 6,
        };
        let ref_instance = sources.parts_indices.body_instance(&body.id);
        node(out, kind::BODY, xmt, |f| {
            f.u32(highest);
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.real(sources.profile.body_resolution_size);
            f.real(sources.profile.body_linear_resolution);
            f.ptr(ref_instance)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.byte(0);
            f.ptr(1)?;
            f.byte(body_type);
            f.byte(0);
            f.ptr(first_shell)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(first_region)?;
            f.ptr(1)?;
            f.ptr(1)?;
            Ok(())
        })?;
    }
    Ok(())
}

/// Write the surface carrier records.
fn write_surfaces(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for surface in &sources.ir.geometry.surfaces {
        let xmt = need(&sources.indices.surfaces, &surface.id, "surface")?;
        let owner = surface_owner(sources, &surface.id)?;
        let plan = sources
            .surface_plans
            .get(&surface.id)
            .cloned()
            .ok_or_else(|| CodecError::malformed("XT transmit surface has no carrier plan"))?;
        match (&surface.geometry, plan) {
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
                SurfacePlan::Analytic { kind: kind::PLANE },
            ) => {
                let origin = plane.origin().get();
                let normal = plane.frame().axis().as_raw();
                let x_axis = plane.frame().reference().as_raw();
                analytic_surface(out, kind::PLANE, xmt, owner, |f| {
                    f.vector(metres_vec(origin, sources.profile));
                    f.vector([normal.x, normal.y, normal.z]);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)),
                SurfacePlan::Analytic {
                    kind: kind::CYLINDER,
                },
            ) => {
                let origin = cylinder.origin().get();
                let axis = cylinder.frame().axis().as_raw();
                let x_axis = cylinder.frame().reference().as_raw();
                let radius = metres(cylinder.radius().get(), sources.profile);
                analytic_surface(out, kind::CYLINDER, xmt, owner, |f| {
                    f.vector(metres_vec(origin, sources.profile));
                    f.vector([axis.x, axis.y, axis.z]);
                    f.real(radius);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)),
                SurfacePlan::Analytic { kind: kind::CONE },
            ) => {
                let origin = cone.origin().get();
                let axis = cone.frame().axis().as_raw();
                let x_axis = cone.frame().reference().as_raw();
                let radius = metres(cone.radius().get(), sources.profile);
                let [sine, cosine] = super::angle::cone_half_angle_fields(cone.half_angle().get());
                analytic_surface(out, kind::CONE, xmt, owner, |f| {
                    f.vector(metres_vec(origin, sources.profile));
                    f.vector([axis.x, axis.y, axis.z]);
                    f.real(radius);
                    f.real(sine);
                    f.real(cosine);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)),
                SurfacePlan::Analytic { kind: kind::SPHERE },
            ) => {
                let centre = sphere.center().get();
                let axis = sphere.frame().axis().as_raw();
                let x_axis = sphere.frame().reference().as_raw();
                // A sphere of negative radius has its natural normal toward
                // its centre: the record states the magnitude and the
                // reversed sense.
                let signed = sphere.radius().get();
                let radius = metres(signed.abs(), sources.profile);
                let sense = if signed < 0.0 {
                    Sense::Reversed
                } else {
                    Sense::Forward
                };
                sensed_surface(out, kind::SPHERE, xmt, owner, sense, |f| {
                    f.vector(metres_vec(centre, sources.profile));
                    f.real(radius);
                    f.vector([axis.x, axis.y, axis.z]);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)),
                SurfacePlan::Analytic { kind: kind::TORUS },
            ) => {
                let centre = torus.center().get();
                let axis = torus.frame().axis().as_raw();
                let x_axis = torus.frame().reference().as_raw();
                let major = metres(torus.major_radius().get(), sources.profile);
                let major = if torus.parameter_frame_reversed() {
                    -major
                } else {
                    major
                };
                // The tube of a negative minor radius is the same tube, its
                // normal pointing out of it, so the record states the
                // magnitude.
                let minor = metres(torus.minor_radius().get().abs(), sources.profile);
                analytic_surface(out, kind::TORUS, xmt, owner, |f| {
                    f.vector(metres_vec(centre, sources.profile));
                    f.vector([axis.x, axis.y, axis.z]);
                    f.real(major);
                    f.real(minor);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
                SurfacePlan::Nurbs(ids),
            ) => {
                write_nurbs_surface(out, sources, surface, xmt, owner, nurbs, ids)?;
            }
            (SurfaceGeometry::Procedural { .. }, SurfacePlan::Blend(plan)) => {
                let supports = [
                    need(&sources.indices.surfaces, &plan.supports[0], "surface")?,
                    need(&sources.indices.surfaces, &plan.supports[1], "surface")?,
                ];
                let spine = need(&sources.indices.curves, &plan.spine, "curve")?;
                let range = plan.range.map(|offset| metres(offset, sources.profile));
                analytic_surface(out, kind::BLEND_SURF, xmt, owner, |f| {
                    f.byte(ROLLING_BALL_SUBTYPE);
                    f.ptr(supports[0])?;
                    f.ptr(supports[1])?;
                    f.ptr(spine)?;
                    f.real(range[0]);
                    f.real(range[1]);
                    f.real(CIRCULAR_THUMB_WEIGHT);
                    f.real(CIRCULAR_THUMB_WEIGHT);
                    for _ in 0..4 {
                        f.ptr(1)?;
                    }
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)),
                SurfacePlan::Mesh(plan),
            ) => {
                mesh::write(out, sources.profile, xmt, owner, polygonal, &plan)?;
            }
            (SurfaceGeometry::Procedural { .. }, SurfacePlan::Swept { section, sweep }) => {
                let section = need(&sources.indices.curves, &section, "curve")?;
                analytic_surface(out, kind::SWEPT_SURF, xmt, owner, |f| {
                    f.ptr(section)?;
                    f.vector(sweep);
                    f.real(NULL_REAL);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Procedural { .. },
                SurfacePlan::Spun {
                    profile,
                    base,
                    axis,
                },
            ) => {
                let profile = need(&sources.indices.curves, &profile, "curve")?;
                let x_axis = *axis.derived_reference().as_raw();
                let axis = *axis.as_raw();
                analytic_surface(out, kind::SPUN_SURF, xmt, owner, |f| {
                    f.ptr(profile)?;
                    f.vector(metres_vec(base, sources.profile));
                    f.vector([axis.x, axis.y, axis.z]);
                    f.vector([NULL_REAL; 3]);
                    f.vector([NULL_REAL; 3]);
                    f.real(NULL_REAL);
                    f.real(NULL_REAL);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    f.real(NULL_REAL);
                    Ok(())
                })?;
            }
            (
                SurfaceGeometry::Procedural { .. },
                SurfacePlan::Offset {
                    support,
                    distance,
                    sense,
                },
            ) => {
                let support = need(&sources.indices.surfaces, &support, "surface")?;
                let distance = metres(distance, sources.profile);
                sensed_surface(out, kind::OFFSET_SURF, xmt, owner, sense, |f| {
                    f.byte(UNCHECKED_OFFSET);
                    f.byte(0);
                    f.ptr(support)?;
                    f.real(distance);
                    f.real(NULL_REAL);
                    Ok(())
                })?;
            }
            _ => {
                return Err(CodecError::malformed(
                    "XT transmit surface and carrier plan disagree",
                ));
            }
        }
    }
    Ok(())
}

/// The blend definition of the procedural surface `construction`.
fn blend_definition<'a>(
    owners: &Owners<'a>,
    construction: &ProceduralSurfaceId,
) -> Option<&'a BlendSurfacePayload> {
    owners
        .definitions
        .get(construction)
        .copied()
        .and_then(|procedural| match procedural {
            ProceduralSurfaceDefinition::Blend(blend) => Some(blend),
            _ => None,
        })
}

/// The `BLEND_SURF` fields of the blend `construction` that carries `surface`.
///
/// A `BLEND_SURF` states a constant-radius circular rolling ball on two support
/// surfaces about a spine. Its signed range at each support is the radius
/// magnitude with the sign of that support's offset side, and the first range
/// is the signed radius, so a radius whose sign disagrees with the first side
/// is stated with that side's sign. A zero radius states the zero-radius canal
/// of an edge, and each range is a signed zero.
fn blend_plan(
    sources: &Sources<'_>,
    surface: &SurfaceId,
    construction: &ProceduralSurfaceId,
) -> Result<BlendPlan, CodecError> {
    let refuse = |reason: &str| {
        CodecError::NotImplemented(format!(
            "{} cannot write the rolling-ball blend of surface {surface} as a BLEND_SURF: {reason}",
            sources.profile.product_label
        ))
    };
    let blend = blend_definition(&sources.owners, construction)
        .ok_or_else(|| refuse("the construction is not a blend"))?;
    let BlendRadiusLaw::Constant { signed_radius } = blend.radius() else {
        return Err(refuse("the radius law is not constant"));
    };
    if *blend.cross_section() != BlendCrossSection::Circular {
        return Err(refuse("the cross-section is not circular"));
    }
    let [Some(first), Some(second)] = blend.supports() else {
        return Err(refuse("the model states no surface for a support"));
    };
    let spine = blend
        .spine()
        .clone()
        .ok_or_else(|| refuse("the model states no spine"))?;
    let radius = signed_radius.get();
    let side = |support: &BlendSupport| {
        if support.reversed {
            -radius.abs()
        } else {
            radius.abs()
        }
    };
    Ok(BlendPlan {
        supports: [first.surface.clone(), second.surface.clone()],
        spine,
        range: [side(first), side(second)],
    })
}

/// The written family of the cacheless procedural `surface` over
/// `construction`.
fn procedural_surface_plan(
    sources: &Sources<'_>,
    surface: &cadmpeg_ir::geometry::Surface,
    construction: &ProceduralSurfaceId,
) -> Result<SurfacePlan, CodecError> {
    let definition = sources.owners.definitions.get(construction).copied();
    match definition {
        Some(ProceduralSurfaceDefinition::Blend(_)) => Ok(SurfacePlan::Blend(blend_plan(
            sources,
            &surface.id,
            construction,
        )?)),
        Some(ProceduralSurfaceDefinition::LinearSweep(sweep)) => {
            swept_plan(sources, &surface.id, sweep)
        }
        Some(ProceduralSurfaceDefinition::AxisRevolution(revolution)) => {
            spun_plan(sources, &surface.id, revolution)
        }
        Some(ProceduralSurfaceDefinition::Offset(offset)) => {
            offset_plan(sources, &surface.id, offset)
        }
        _ => Err(CodecError::NotImplemented(format!(
            "{} cannot write the {} XT surface carrier of surface {}",
            sources.profile.product_label,
            describe::surface_kind(sources.ir, &surface.geometry),
            surface.id
        ))),
    }
}

/// The refusal of a derived surface whose construction `record` cannot state.
fn derived_refusal(
    sources: &Sources<'_>,
    surface: &SurfaceId,
    record: &str,
    reason: &str,
) -> CodecError {
    CodecError::NotImplemented(format!(
        "{} cannot write surface {surface} as a {record}: {reason}",
        sources.profile.product_label
    ))
}

/// Whether the model states the curve carrier `id`.
fn states_curve(sources: &Sources<'_>, id: &CurveId) -> bool {
    sources
        .ir
        .geometry
        .curves
        .iter()
        .any(|curve| &curve.id == id)
}

/// The length of the sweep vector of `sweep`, when it is not a unit vector.
///
/// A `SWEPT_SURF` states a unit sweep direction. The sweep `C(u) + v·D` with
/// `|D| = L` is the sweep `C(u) + (L·v)·D/L`, so the writer states `D/L` and
/// writes `L·v` for every `v` parameter on the surface.
pub(super) fn restated_sweep_length(sweep: &LinearSweepSurfaceConstruction) -> Option<f64> {
    cadmpeg_ir::units::SumSquaresUnitVector3::new(sweep.direction().get())
        .is_none()
        .then(|| sweep.direction().norm())
}

/// The `SWEPT_SURF` fields of a linear sweep, with the unit direction of its
/// sweep vector.
fn swept_plan(
    sources: &Sources<'_>,
    surface: &SurfaceId,
    sweep: &LinearSweepSurfaceConstruction,
) -> Result<SurfacePlan, CodecError> {
    if !states_curve(sources, sweep.directrix()) {
        return Err(derived_refusal(
            sources,
            surface,
            "SWEPT_SURF",
            "the model states no section curve",
        ));
    }
    let direction = sweep.direction().get();
    let length = restated_sweep_length(sweep).unwrap_or(1.0);
    Ok(SurfacePlan::Swept {
        section: sweep.directrix().clone(),
        sweep: [
            direction.x / length,
            direction.y / length,
            direction.z / length,
        ],
    })
}

/// The `SPUN_SURF` fields of a full axis revolution.
fn spun_plan(
    sources: &Sources<'_>,
    surface: &SurfaceId,
    revolution: &AxisRevolutionSurfaceConstruction,
) -> Result<SurfacePlan, CodecError> {
    if !states_curve(sources, revolution.directrix()) {
        return Err(derived_refusal(
            sources,
            surface,
            "SPUN_SURF",
            "the model states no profile curve",
        ));
    }
    Ok(SurfacePlan::Spun {
        profile: revolution.directrix().clone(),
        base: revolution.axis_origin().get(),
        axis: revolution.axis_direction(),
    })
}

/// The `OFFSET_SURF` fields of an offset. The record offsets along the
/// support's sense-oriented normal with the support's parameterization, so a
/// construction that states parameter senses, a revision form, or legacy
/// extension flags has no record. The record continues a B-spline support
/// linearly outside its knot rectangle. A construction that ends its support
/// at the support domain has the same points inside that domain, and on every
/// support other than a B-spline, so the record states it with the linear
/// continuation.
fn offset_plan(
    sources: &Sources<'_>,
    surface: &SurfaceId,
    offset: &OffsetSurfaceConstruction,
) -> Result<SurfacePlan, CodecError> {
    let refuse = |reason: &str| derived_refusal(sources, surface, "OFFSET_SURF", reason);
    if !sources
        .ir
        .geometry
        .surfaces
        .iter()
        .any(|candidate| &candidate.id == offset.support())
    {
        return Err(refuse("the model states no support surface"));
    }
    if let Some(reason) = offset_refusal(offset) {
        return Err(refuse(reason));
    }
    let distance = offset.distance().get();
    let sense = if sources.reversed_nurbs_offsets.contains(surface) {
        Sense::Reversed
    } else {
        Sense::Forward
    };
    Ok(SurfacePlan::Offset {
        support: offset.support().clone(),
        distance: distance
            * crate::xt::carrier::offset::serialized_offset_distance_factor(
                sources.ir,
                offset.support(),
            ),
        sense,
    })
}

/// The reason an `OFFSET_SURF` cannot state `offset`, or `None` when it can.
fn offset_refusal(offset: &OffsetSurfaceConstruction) -> Option<&'static str> {
    match offset.asm() {
        None => None,
        Some(OffsetAsm::Legacy { .. }) => Some("the construction states a parameter sense"),
        Some(OffsetAsm::Revision { .. }) => Some("the construction states an extension form"),
    }
}

/// Write one fixed analytic surface record with its common header.
fn analytic_surface(
    out: &mut Sink,
    kind: u16,
    xmt: u32,
    owner: u32,
    values: impl FnOnce(&mut Fields<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    sensed_surface(out, kind, xmt, owner, Sense::Forward, values)
}

/// Write one surface record whose common header states `sense`.
fn sensed_surface(
    out: &mut Sink,
    kind: u16,
    xmt: u32,
    owner: u32,
    sense: Sense,
    values: impl FnOnce(&mut Fields<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    node(out, kind, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.sense(sense);
        values(f)
    })
}

/// Write the curve carrier records.
fn write_curves(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    for curve in &sources.ir.geometry.curves {
        let xmt = need(&sources.indices.curves, &curve.id, "curve")?;
        let owner = curve_owner(sources, &curve.id)?;
        let plan = sources
            .curve_plans
            .get(&curve.id)
            .cloned()
            .ok_or_else(|| CodecError::malformed("XT transmit curve has no carrier plan"))?;
        match (&curve.geometry, plan) {
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                CurvePlan::Analytic { kind: kind::LINE },
            ) => {
                let origin = line.origin().get();
                let direction = *line.direction().as_raw();
                analytic_curve(out, kind::LINE, xmt, owner, |f| {
                    f.vector(metres_vec(origin, sources.profile));
                    f.vector([direction.x, direction.y, direction.z]);
                    Ok(())
                })?;
            }
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
                CurvePlan::Analytic { kind: kind::CIRCLE },
            ) => {
                let centre = circle.center().get();
                let normal = circle.frame().axis().as_raw();
                let x_axis = circle.frame().reference().as_raw();
                let radius = metres(circle.radius().get(), sources.profile);
                analytic_curve(out, kind::CIRCLE, xmt, owner, |f| {
                    f.vector(metres_vec(centre, sources.profile));
                    f.vector([normal.x, normal.y, normal.z]);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    f.real(radius);
                    Ok(())
                })?;
            }
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
                CurvePlan::Analytic {
                    kind: kind::ELLIPSE,
                },
            ) => {
                let centre = ellipse.center().get();
                let normal = ellipse.frame().axis().as_raw();
                let x_axis = ellipse.frame().reference().as_raw();
                let major = metres(ellipse.major_radius().get(), sources.profile);
                let minor = metres(ellipse.minor_radius().get(), sources.profile);
                analytic_curve(out, kind::ELLIPSE, xmt, owner, |f| {
                    f.vector(metres_vec(centre, sources.profile));
                    f.vector([normal.x, normal.y, normal.z]);
                    f.vector([x_axis.x, x_axis.y, x_axis.z]);
                    f.real(major);
                    f.real(minor);
                    Ok(())
                })?;
            }
            (CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)), CurvePlan::Nurbs(ids)) => {
                write_nurbs_curve(out, sources, curve, xmt, owner, nurbs, ids)?;
            }
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline(geometry)),
                CurvePlan::Polyline(plan),
            ) => {
                polyline::write(out, sources.profile, xmt, owner, geometry, &plan)?;
            }
            (CurveGeometry::Procedural { .. }, CurvePlan::Intersection(plan)) => {
                let mut supports = [1; 2];
                for (slot, surface) in supports.iter_mut().zip(&plan.chart.supports) {
                    if let Some(surface) = surface {
                        *slot = need(&sources.indices.surfaces, surface, "surface")?;
                    }
                }
                intersection::write(out, sources.profile, xmt, owner, &plan, supports)?;
            }
            (
                CurveGeometry::Procedural { .. },
                CurvePlan::SurfaceCurve {
                    surface,
                    basis,
                    trim,
                },
            ) => {
                let surface = need(&sources.indices.surfaces, &surface, "surface")?;
                let (surface_curve, surface_curve_owner) = match trim {
                    Some((surface_curve, endpoints)) => {
                        node(out, kind::TRIMMED_CURVE, xmt, |f| {
                            f.u32(xmt);
                            f.ptr(1)?;
                            f.ptr(owner)?;
                            f.ptr(1)?;
                            f.ptr(1)?;
                            f.ptr(1)?;
                            f.byte(b'+');
                            f.ptr(surface_curve)?;
                            f.vector([0.0; 3]);
                            f.vector([0.0; 3]);
                            f.real(endpoints[0]);
                            f.real(endpoints[1]);
                            Ok(())
                        })?;
                        (surface_curve, 1)
                    }
                    None => (xmt, owner),
                };
                node(out, kind::SP_CURVE, surface_curve, |f| {
                    f.u32(surface_curve);
                    f.ptr(1)?;
                    f.ptr(surface_curve_owner)?;
                    f.ptr(1)?;
                    f.ptr(1)?;
                    f.ptr(1)?;
                    f.byte(b'+');
                    f.ptr(surface)?;
                    f.ptr(basis.main)?;
                    f.ptr(1)?;
                    f.real(0.0);
                    Ok(())
                })?;
                write_pcurve_carrier(out, &basis)?;
            }
            _ => {
                return Err(CodecError::malformed(
                    "XT transmit curve and carrier plan disagree",
                ));
            }
        }
    }
    Ok(())
}

/// Write one fixed analytic curve record with its common header.
fn analytic_curve(
    out: &mut Sink,
    kind: u16,
    xmt: u32,
    owner: u32,
    values: impl FnOnce(&mut Fields<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    node(out, kind, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(b'+');
        values(f)
    })
}

/// Write one B-spline surface with its descriptor, data, and value records.
fn write_nurbs_surface(
    out: &mut Sink,
    sources: &mut Sources<'_>,
    surface: &cadmpeg_ir::geometry::Surface,
    xmt: u32,
    owner: u32,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    ids: NurbsIds,
) -> Result<(), CodecError> {
    let NurbsIds {
        descriptor,
        data,
        vertices,
        arrays: [u_mult, v_mult, u_knots, v_knots],
    } = ids;
    let u_degree = i16::try_from(nurbs.u_degree()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{} cannot write the NURBS surface {} u degree in the native short field",
            sources.profile.product_label, surface.id
        ))
    })?;
    let v_degree = i16::try_from(nurbs.v_degree()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{} cannot write the NURBS surface {} v degree in the native short field",
            sources.profile.product_label, surface.id
        ))
    })?;
    let u_count = u32::try_from(nurbs.u_count())
        .map_err(|_| CodecError::malformed("XT NURBS surface u pole count does not fit u32"))?;
    let v_count = u32::try_from(nurbs.v_count())
        .map_err(|_| CodecError::malformed("XT NURBS surface v pole count does not fit u32"))?;
    let u_unique = unique_knots(nurbs.u_knots().as_slice())?;
    let v_unique = unique_knots(nurbs.v_knots().as_slice())?;
    let u_distinct = u32::try_from(u_unique.len())
        .map_err(|_| CodecError::malformed("XT distinct u knot count does not fit u32"))?;
    let v_distinct = u32::try_from(v_unique.len())
        .map_err(|_| CodecError::malformed("XT distinct v knot count does not fit u32"))?;
    let rational = nurbs.weights().is_some();
    let poles = homogeneous_surface_poles(nurbs, sources.profile);
    let sense = if nurbs.normal_reversed() { b'-' } else { b'+' };
    node(out, kind::B_SURFACE, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(sense);
        f.ptr(descriptor)?;
        f.ptr(data)?;
        Ok(())
    })?;
    node(out, kind::SURFACE_DATA, data, |f| {
        f.bytes(&[0; 64]);
        f.byte(0);
        f.bytes(&[0; 12]);
        for _ in 0..4 {
            f.ptr(1)?;
        }
        Ok(())
    })?;
    node(out, kind::NURBS_SURF, descriptor, |f| {
        f.byte(u8::from(nurbs.u_periodic()));
        f.byte(u8::from(nurbs.v_periodic()));
        f.short(u_degree);
        f.short(v_degree);
        f.u32(u_count);
        f.u32(v_count);
        f.byte(1);
        f.byte(1);
        f.u32(u_distinct);
        f.u32(v_distinct);
        f.byte(u8::from(rational));
        f.byte(0);
        f.byte(0);
        f.byte(0x0c);
        f.short(if rational { 4 } else { 3 });
        f.ptr(vertices)?;
        f.ptr(u_mult)?;
        f.ptr(v_mult)?;
        f.ptr(u_knots)?;
        f.ptr(v_knots)?;
        Ok(())
    })?;
    write_real_array(out, vertices, &poles)?;
    write_mult_array(out, u_mult, &u_unique)?;
    write_mult_array(out, v_mult, &v_unique)?;
    write_knot_array(out, u_knots, &u_unique)?;
    write_knot_array(out, v_knots, &v_unique)?;
    Ok(())
}

/// Write one B-spline curve with its descriptor, data, and value records.
fn write_nurbs_curve(
    out: &mut Sink,
    sources: &mut Sources<'_>,
    curve: &cadmpeg_ir::geometry::Curve,
    xmt: u32,
    owner: u32,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    ids: NurbsIds,
) -> Result<(), CodecError> {
    let NurbsIds {
        descriptor,
        data,
        vertices,
        arrays: [mult, knots, _, _],
    } = ids;
    let degree = i16::try_from(nurbs.degree()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{} cannot write the NURBS curve {} degree in the native short field",
            sources.profile.product_label, curve.id
        ))
    })?;
    let count = u32::try_from(nurbs.pole_count())
        .map_err(|_| CodecError::malformed("XT NURBS curve pole count does not fit u32"))?;
    let unique = unique_knots(nurbs.knots().as_slice())?;
    let distinct = u32::try_from(unique.len())
        .map_err(|_| CodecError::malformed("XT distinct knot count does not fit u32"))?;
    let rational = nurbs.weights().is_some();
    let poles = homogeneous_curve_poles(nurbs, sources.profile);
    node(out, kind::B_CURVE, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.ptr(owner)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.ptr(1)?;
        f.byte(b'+');
        f.ptr(descriptor)?;
        f.ptr(data)?;
        Ok(())
    })?;
    node(out, kind::CURVE_DATA, data, |f| {
        f.byte(0);
        f.ptr(1)?;
        Ok(())
    })?;
    node(out, kind::NURBS_CURVE, descriptor, |f| {
        f.short(degree);
        f.u32(count);
        f.short(if rational { 4 } else { 3 });
        f.u32(distinct);
        f.byte(1);
        f.byte(u8::from(nurbs.periodic()));
        f.byte(0);
        f.byte(u8::from(rational));
        f.byte(0);
        f.ptr(vertices)?;
        f.ptr(mult)?;
        f.ptr(knots)?;
        Ok(())
    })?;
    write_real_array(out, vertices, &poles)?;
    write_mult_array(out, mult, &unique)?;
    write_knot_array(out, knots, &unique)?;
    Ok(())
}

/// The owning face of one surface carrier.
fn surface_owner(sources: &Sources<'_>, id: &SurfaceId) -> Result<u32, CodecError> {
    sources
        .owners
        .surfaces
        .get(id)
        .map(|face| need(&sources.indices.faces, face, "face"))
        .transpose()
        .map(|owner| owner.unwrap_or(1))
}

/// The owning edge of one curve carrier.
fn curve_owner(sources: &Sources<'_>, id: &CurveId) -> Result<u32, CodecError> {
    sources
        .owners
        .curves
        .get(id)
        .map(|edge| need(&sources.indices.edges, edge, "edge"))
        .transpose()
        .map(|owner| owner.unwrap_or(1))
}

/// Scale one finite point to the model metre unit.
fn metres_vec(value: cadmpeg_ir::math::Point3, profile: &EmitterProfile<'_>) -> [f64; 3] {
    [
        metres(value.x, profile),
        metres(value.y, profile),
        metres(value.z, profile),
    ]
}

/// The homogeneous metre coordinates of `value` with `weight`.
fn weighted_metres_vec(
    value: cadmpeg_ir::math::Point3,
    weight: f64,
    profile: &EmitterProfile<'_>,
) -> [f64; 3] {
    [value.x, value.y, value.z]
        .map(|coordinate| super::length::weighted_metres(coordinate, weight, profile.length_scale))
}

/// Collapse a knot vector into its distinct values and multiplicities.
fn unique_knots(knots: &[f64]) -> Result<Vec<(f64, u16)>, CodecError> {
    let mut unique: Vec<(f64, u16)> = Vec::new();
    for &knot in knots {
        if let Some((previous, multiplicity)) = unique.last_mut() {
            if *previous == knot {
                *multiplicity = multiplicity
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("XT knot multiplicity overflows"))?;
                continue;
            }
        }
        unique.push((knot, 1));
    }
    Ok(unique)
}

/// Expand a curve's poles into the homogeneous layout its descriptor states.
fn homogeneous_curve_poles(
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    profile: &EmitterProfile<'_>,
) -> Vec<f64> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoles3;
    let mut out = Vec::new();
    match nurbs.pole_rows() {
        NurbsPoles3::Polynomial { points } => {
            for point in points {
                let point = point.get();
                out.extend(metres_vec(point, profile));
            }
        }
        NurbsPoles3::Rational { points } => {
            for pole in points {
                let point = pole.point.get();
                let weight = pole.weight.get();
                out.extend(weighted_metres_vec(point, weight, profile));
                out.push(weight);
            }
        }
    }
    out
}

/// Expand a surface's poles into the homogeneous layout its descriptor states.
fn homogeneous_surface_poles(
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    profile: &EmitterProfile<'_>,
) -> Vec<f64> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;
    let mut out = Vec::new();
    match nurbs.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            for point in rows.iter().flatten() {
                let point = point.get();
                out.extend(metres_vec(point, profile));
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for pole in rows.iter().flatten() {
                let point = pole.point.get();
                let weight = pole.weight.get();
                out.extend(weighted_metres_vec(point, weight, profile));
                out.push(weight);
            }
        }
    }
    out
}

/// Write one variable-length real array record.
fn write_real_array(out: &mut Sink, xmt: u32, values: &[f64]) -> Result<(), CodecError> {
    let count = u32::try_from(values.len())
        .map_err(|_| CodecError::malformed("XT real array length does not fit u32"))?;
    node_with_count(out, kind::BSPLINE_VERTICES, Some(count), xmt, |f| {
        for value in values {
            f.real(*value);
        }
        Ok(())
    })
}

/// Write one variable-length knot-multiplicity array record.
fn write_mult_array(out: &mut Sink, xmt: u32, values: &[(f64, u16)]) -> Result<(), CodecError> {
    let count = u32::try_from(values.len())
        .map_err(|_| CodecError::malformed("XT multiplicity array length does not fit u32"))?;
    let mut shorts = Vec::with_capacity(values.len());
    for (_, multiplicity) in values {
        shorts.push(i16::try_from(*multiplicity).map_err(|_| {
            CodecError::malformed("XT knot multiplicity exceeds the native short field")
        })?);
    }
    node_with_count(out, kind::KNOT_MULT, Some(count), xmt, |f| {
        for multiplicity in &shorts {
            f.short(*multiplicity);
        }
        Ok(())
    })
}

/// Write one variable-length distinct-knot array record.
fn write_knot_array(out: &mut Sink, xmt: u32, values: &[(f64, u16)]) -> Result<(), CodecError> {
    let count = u32::try_from(values.len())
        .map_err(|_| CodecError::malformed("XT knot array length does not fit u32"))?;
    node_with_count(out, kind::KNOT_SET, Some(count), xmt, |f| {
        for (knot, _) in values {
            f.real(*knot);
        }
        Ok(())
    })
}

/// Write the face-colour attribute family records.
///
/// One type-79 identifier names the profile's colour class, one type-80
/// declaration states the class name, the profile's type identifier, and one
/// real field, and each coloured face states a type-81 instance whose single field names a
/// type-83 real lane of red, green, and blue.
fn write_colour_attributes(out: &mut Sink, sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let (Some(identifier), Some(definition)) = (
        sources.indices.colour_identifier,
        sources.indices.colour_definition,
    ) else {
        return Ok(());
    };
    let family = sources.profile.color_attribute_family.as_bytes();
    let length = u32::try_from(family.len())
        .map_err(|_| CodecError::malformed("XT colour family name exceeds u32"))?;
    node_with_count(out, kind::ATT_DEF_ID, Some(length), identifier, |f| {
        f.bytes(family);
        Ok(())
    })?;
    node_with_count(out, kind::ATTRIB_DEF, Some(1), definition, |f| {
        f.ptr(1)?;
        f.ptr(identifier)?;
        f.u32(sources.profile.color_attribute_code);
        f.bytes(&[0; 8]);
        f.ptr(1)?;
        f.bytes(&[0; 14]);
        f.bytes(&[2]);
        Ok(())
    })?;
    for face in &sources.ir.geometry.faces {
        let (Some(attribute), Some(values)) = (
            sources.indices.face_attributes.get(&face.id).copied(),
            sources.indices.face_colour_values.get(&face.id).copied(),
        ) else {
            continue;
        };
        let Some(color) = face.color else {
            continue;
        };
        let owner = need(&sources.indices.faces, &face.id, "face")?;
        node_with_count(out, kind::ATTRIBUTE, Some(1), attribute, |f| {
            f.u32(attribute);
            f.ptr(definition)?;
            f.ptr(owner)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.ptr(values)?;
            Ok(())
        })?;
        node_with_count(out, kind::REAL_VALUES, Some(3), values, |f| {
            f.real(color.r());
            f.real(color.g());
            f.real(color.b());
            Ok(())
        })?;
    }
    Ok(())
}

/// Write one untyped byte run.
impl Fields<'_> {
    fn bytes(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }
}

mod assembly;
mod declaration;
pub(super) mod intersection;
mod mesh;
mod pcurve_extent;
mod polyline;

#[cfg(test)]
mod tests;
