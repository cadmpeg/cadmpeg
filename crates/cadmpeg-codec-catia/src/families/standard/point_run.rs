// SPDX-License-Identifier: Apache-2.0
//! Solid whose edges are counted tables of inline point runs.
//!
//! The tables follow the largest FBB run, close on the standard delimiter, and
//! are followed by the counted vertex table. A single kind-`0x01` table with
//! one plane record per face is the planar solid. One or two tables of kinds
//! `0x01` and `0x02` emit an analytic solid when the unique surface chain, the
//! two-face bind, and the face loops close. When the display triangles name
//! the two faces of every edge, they give the loops of each run instead.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use cadmpeg_core::convert::{f32_from_f64, f64_from_index};
use cadmpeg_core::decode::{DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    derive_reference_direction, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{AnnotationBuilder, CadIr, Exactness};

use crate::face_family::FaceFamilies;
use crate::families::standard::fbb::{self, FbbFaceRun, EDGE_DELIMITER};
use crate::families::standard::records::{surface_prefixes, AnalyticSurfaceKind};
use crate::families::FamilyOutput;
use crate::layout::analytic_surface_cone as analytic_cone;
use crate::layout::analytic_surface_cylinder as analytic_cylinder;
use crate::layout::analytic_surface_plane as analytic_plane;
use crate::layout::analytic_surface_sphere as analytic_sphere;
use crate::layout::analytic_surface_torus as analytic_torus;
use crate::layout::fbb_face_row as fbb_row;
use crate::loss::CatiaLossCode;
use crate::math::unit_vector;

#[path = "point_run_analytic.rs"]
mod analytic;
mod freeform;
mod mesh;

pub(crate) use analytic::on_surface;

/// A point is on a plane when its distance is at most this many binary32 ulps
/// of the larger of 1 and the absolute coordinates of the point and the origin.
const PLANE_POINT_ULPS: f64 = 1.0;
/// Fitted handle points, and a centroid sitting on a face, stay within this
/// many binary32 ulps of the plane.
const COPLANAR_ULPS: f64 = 8.0;
/// A triple is collinear when its cross product is at most this fraction of
/// the product of the two edge lengths, or of 1 when that product is smaller.
const COLLINEAR_CROSS: f64 = 1.0e-8;
/// A face polygon is rejected when its Newell vector is this close to
/// perpendicular to the outward normal, relative to the vector's length.
const NEWELL_PARALLEL: f64 = 1.0e-6;
/// `03 <n> 01` plus two binary32 points. Shorter rows are not edges.
pub(super) const MIN_ROW_BYTES: usize = 3 + 2 * 12;
const VERTEX_RECORD_BYTES: usize = 15;
const POINT_BYTES: usize = 12;

pub(crate) struct Plane {
    pub(crate) origin: [f64; 3],
    pub(crate) normal: [f64; 3],
}

struct Spine {
    face_start: usize,
    face_count: usize,
    rows: Vec<Vec<[f64; 3]>>,
    vertices: Vec<[f64; 3]>,
}

struct Solid {
    vertices: Vec<[f64; 3]>,
    /// Start and end vertex of each point-run row, in table order.
    ends: Vec<(usize, usize)>,
    planes: Vec<Plane>,
    /// One oriented ring per face: edge index and whether the coedge follows
    /// the row from its stored start to its stored end.
    rings: Vec<Vec<(usize, bool)>>,
}

/// Face-run start and face count of a parsed point-run spine.
pub(crate) struct DisplaySpine {
    pub(crate) face_start: usize,
    pub(crate) face_count: usize,
    /// The counted vertex table after the point-run table.
    pub(crate) vertices: Vec<[f64; 3]>,
}

/// Face run of a parsed point-run spine, or `None` when `main` is not that spine.
pub(crate) fn display_spine(main: &[u8]) -> Option<DisplaySpine> {
    if let Some(spine) = parse_spine(main) {
        return Some(DisplaySpine {
            face_start: spine.face_start,
            face_count: spine.face_count,
            vertices: spine.vertices,
        });
    }
    analytic::display_spine(main)
}

/// The vertex rows of every point-run spine of `main`.
pub(crate) fn stored_vertices(main: &[u8]) -> Vec<[f64; 3]> {
    crate::container::fbb_run_ranges(main)
        .into_iter()
        .filter_map(|range| {
            let run = FbbFaceRun::try_new(range.start, range.len() / fbb_row::LEN)?;
            analytic::parse_tables(main, &run)
        })
        .flat_map(|tables| tables.vertices)
        .collect()
}

/// The point-run solids of one stream pair, decoded at their first use.
#[derive(Default)]
pub(crate) struct PointRunSolid(OnceLock<Option<PointRunModel>>);

impl PointRunSolid {
    /// Whether the stream pair `brep` holds point-run solids that close.
    /// `main` is its first stream.
    pub(crate) fn closes(&self, brep: &[u8], main: &[u8]) -> bool {
        matches!(self.model(brep, main), Ok(Some(_)))
    }

    /// The solids of the stream pair `brep` whose first stream is `main`.
    pub(super) fn model(
        &self,
        brep: &[u8],
        main: &[u8],
    ) -> Result<Option<&PointRunModel>, CodecError> {
        if let Some(model) = self.0.get() {
            return Ok(model.as_ref());
        }
        let model = match brep.strip_prefix(main) {
            Some(surfaces) => decode(main, surfaces)?,
            None => None,
        };
        Ok(self.0.get_or_init(|| model).as_ref())
    }
}

/// Decoded point-run solids and the content that their entities do not hold.
#[derive(Clone)]
pub(super) struct PointRunModel {
    ir: CadIr,
    face_families: FaceFamilies,
    freeform: Vec<freeform::FreeformFace>,
    /// Whether a freeform core stores `ff ff` after its tag.
    assumed_freeform_core: bool,
    /// Edges that a polyline carries.
    sampled_edges: usize,
    /// The ordinals of the faces whose cone comes from the display vertices.
    fitted_cones: Vec<usize>,
}

impl PointRunModel {
    /// The route output, with a loss for the content that did not transfer.
    pub(super) fn into_output(self) -> Result<FamilyOutput, CodecError> {
        let Self {
            ir,
            face_families,
            freeform,
            assumed_freeform_core,
            sampled_edges,
            fitted_cones,
        } = self;
        let mut annotations = AnnotationBuilder::new();
        let mut report = DecodeBody::new(DecodeTransfer::at(DecodeDepth::Design, true));
        if !freeform.is_empty() {
            report.losses.push(
                CatiaLossCode::GeometryFaceLocalFreeformNotTransferred.note(format!(
                    "{} faces of a point-run solid name a freeform carrier by its tag; their loops transfer without the surface.",
                    freeform.len()
                )),
            );
        }
        if assumed_freeform_core {
            report.losses.push(CatiaLossCode::GeometryFreeformCoreMidBytesAssumed.note(
            "A face-local freeform roster core stores `ff ff` after the tag; the decoder admits the core under the `00 00` bounds and sense layout.",
        ));
        }
        if sampled_edges != 0 {
            report.losses.push(CatiaLossCode::GeometryPointRunEdgeSampled.note(format!(
            "{sampled_edges} edges of a point-run solid have a freeform curve that the store holds as samples; each edge is the polyline through its samples."
        )));
        }
        if !fitted_cones.is_empty() {
            report.losses.push(CatiaLossCode::GeometryPointRunConeFitted.note(format!(
                "{} cones of a point-run solid store no half angle; the display vertices of each face give its radius and half angle.",
                fitted_cones.len()
            )));
        }
        for ordinal in fitted_cones {
            let surface = point_run_id::<SurfaceId>("surface", ordinal)?;
            annotations.exactness(&surface, Exactness::Derived);
        }
        Ok(FamilyOutput {
            ir,
            report,
            annotations: annotations.build(),
            unknowns: Vec::new(),
            given_up: Vec::new(),
            admitted_model_entities: 0,
            face_families,
        })
    }
}

/// Decode the point-run solids, or `None` when this store does not close.
pub(super) fn decode(main: &[u8], surfaces: &[u8]) -> Result<Option<PointRunModel>, CodecError> {
    if let Some(model) = mesh::decode(main, surfaces)? {
        return Ok(Some(model));
    }
    Ok(
        decode_ir(main, surfaces)?.map(|(ir, face_families)| PointRunModel {
            ir,
            face_families,
            freeform: Vec::new(),
            assumed_freeform_core: false,
            sampled_edges: 0,
            fitted_cones: Vec::new(),
        }),
    )
}

fn decode_ir(main: &[u8], surfaces: &[u8]) -> Result<Option<(CadIr, FaceFamilies)>, CodecError> {
    if let Some(solid) = assemble(main, surfaces) {
        return emit(&solid);
    }
    analytic::decode(main, surfaces)
}

fn assemble(main: &[u8], surfaces: &[u8]) -> Option<Solid> {
    let spine = parse_spine(main)?;
    let chain = plane_chain(surfaces, spine.face_count)?;
    let trims = fbb::parse_trim_chain(main, spine.face_start, spine.face_count, 1)?;
    if trims.len() != spine.face_count {
        return None;
    }
    let frame_planes = planes_from_frames(&trims, surfaces, &chain);
    if let Some(planes) = frame_planes {
        if let Some(solid) = close(&spine, planes) {
            return Some(solid);
        }
    }
    let handle_planes = planes_from_handles(&trims, &spine.vertices)?;
    close(&spine, handle_planes)
}

fn parse_spine(main: &[u8]) -> Option<Spine> {
    let run = fbb::largest_fbb_run(main)?;
    let face_count = run.face_count();
    if face_count == 0 {
        return None;
    }
    let mut position = run.after_faces();
    if main.get(position..position.checked_add(2)?) != Some(&[0x01, 0x01]) {
        return None;
    }
    position = position.checked_add(2)?;
    let count = parse_count(main, &mut position)?;
    let rest = main.get(position..)?;
    if count == 0 || count > rest.len() / MIN_ROW_BYTES || rest.first() != Some(&0x03) {
        return None;
    }
    let mut rows = Vec::with_capacity(count);
    for _ in 0..count {
        let (points, next) = parse_point_row(main, position)?;
        rows.push(points);
        position = next;
    }
    let mut delimiters = 0usize;
    while main.get(position..)?.starts_with(&EDGE_DELIMITER) {
        position = position.checked_add(EDGE_DELIMITER.len())?;
        delimiters = delimiters.checked_add(1)?;
    }
    if delimiters == 0 || main.get(position..position.checked_add(2)?) != Some(&[0x01, 0x06]) {
        return None;
    }
    let (vertices, next) = parse_vertices(main, position)?;
    if vertices.is_empty() {
        return None;
    }
    if matches!(
        main.get(next..next.checked_add(2)?),
        Some(&[0x01, 0x01] | &[0x01, 0x02])
    ) {
        return None;
    }
    Some(Spine {
        face_start: run.face_start(),
        face_count,
        rows,
        vertices,
    })
}

/// The `count()` at `position`: one byte, or `ff` and a `u32`.
pub(crate) fn parse_count(bytes: &[u8], position: &mut usize) -> Option<usize> {
    let first = *bytes.get(*position)?;
    *position = position.checked_add(1)?;
    if first != 0xff {
        return Some(usize::from(first));
    }
    let value = View::u32_le_at(bytes, *position)?;
    *position = position.checked_add(4)?;
    usize::try_from(value).ok()
}

pub(super) fn parse_point_row(bytes: &[u8], mut position: usize) -> Option<(Vec<[f64; 3]>, usize)> {
    if bytes.get(position) != Some(&0x03) {
        return None;
    }
    let count = usize::from(*bytes.get(position.checked_add(1)?)?);
    if bytes.get(position.checked_add(2)?) != Some(&0x01) || count < 2 {
        return None;
    }
    position = position.checked_add(3)?;
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        points.push(read_point(bytes, position)?);
        position = position.checked_add(POINT_BYTES)?;
    }
    Some((points, position))
}

pub(super) fn parse_vertices(bytes: &[u8], mut position: usize) -> Option<(Vec<[f64; 3]>, usize)> {
    if bytes.get(position..position.checked_add(2)?) != Some(&[0x01, 0x06]) {
        return None;
    }
    position = position.checked_add(2)?;
    let count = parse_count(bytes, &mut position)?;
    let rest = bytes.get(position..)?;
    if count == 0 || count > rest.len() / VERTEX_RECORD_BYTES {
        return None;
    }
    let mut points = Vec::with_capacity(count);
    for _ in 0..count {
        if bytes.get(position..position.checked_add(3)?) != Some(&[0x05, 0x08, 0x01]) {
            return None;
        }
        position = position.checked_add(3)?;
        points.push(read_point(bytes, position)?);
        position = position.checked_add(POINT_BYTES)?;
    }
    Some((points, position))
}

fn read_point(bytes: &[u8], position: usize) -> Option<[f64; 3]> {
    let mut point = [0.0; 3];
    for (axis, coordinate) in point.iter_mut().enumerate() {
        let offset = position.checked_add(axis.checked_mul(4)?)?;
        let value = f64::from(View::f32_le_at(bytes, offset)?);
        if !value.is_finite() {
            return None;
        }
        *coordinate = value;
    }
    Some(point)
}

fn plane_chain(surfaces: &[u8], face_count: usize) -> Option<Vec<usize>> {
    let mut chains: Vec<Vec<(usize, AnalyticSurfaceKind)>> = Vec::new();
    for prefix in surface_prefixes(surfaces) {
        let start = prefix.pos.checked_sub(analytic_plane::MARKER)?;
        if let Some(chain) = chains.last_mut() {
            if let Some((previous, previous_kind)) = chain.last().copied() {
                if start == previous.checked_add(analytic_len(previous_kind))? {
                    chain.push((start, prefix.kind));
                    continue;
                }
            }
        }
        chains.push(vec![(start, prefix.kind)]);
    }
    let mut matching = chains.into_iter().filter(|chain| {
        chain.len() == face_count
            && chain
                .iter()
                .all(|(_, kind)| *kind == AnalyticSurfaceKind::Plane)
    });
    let chain = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Some(chain.into_iter().map(|(start, _)| start).collect())
}

fn analytic_len(kind: AnalyticSurfaceKind) -> usize {
    match kind {
        AnalyticSurfaceKind::Plane => analytic_plane::LEN,
        AnalyticSurfaceKind::Cylinder => analytic_cylinder::LEN,
        AnalyticSurfaceKind::Cone => analytic_cone::LEN,
        AnalyticSurfaceKind::Sphere => analytic_sphere::LEN,
        AnalyticSurfaceKind::Torus => analytic_torus::LEN,
    }
}

fn planes_from_frames(
    trims: &[crate::families::standard::topology::TrimRecord],
    surfaces: &[u8],
    chain: &[usize],
) -> Option<Vec<Plane>> {
    let mut planes = Vec::with_capacity(trims.len());
    for (trim, &start) in trims.iter().zip(chain) {
        let frame = trim.frame_vector?.get();
        let origin = read_point(surfaces, start.checked_add(analytic_plane::BOUNDS + 24)?)?;
        planes.push(Plane {
            origin,
            normal: unit(frame)?,
        });
    }
    Some(planes)
}

fn planes_from_handles(
    trims: &[crate::families::standard::topology::TrimRecord],
    vertices: &[[f64; 3]],
) -> Option<Vec<Plane>> {
    let mut planes = Vec::with_capacity(trims.len());
    for trim in trims {
        let mut distinct = Vec::new();
        for handle in trim.packet.handles() {
            let index = usize::try_from(*handle).ok()?;
            let point = *vertices.get(index)?;
            if !distinct.contains(&point) {
                distinct.push(point);
            }
        }
        let (origin, normal) = fit_plane(&distinct)?;
        planes.push(Plane { origin, normal });
    }
    Some(planes)
}

fn close(spine: &Spine, mut planes: Vec<Plane>) -> Option<Solid> {
    if planes.len() != spine.face_count {
        return None;
    }
    let mut ends = Vec::with_capacity(spine.rows.len());
    let mut seen_ends = BTreeSet::new();
    let mut incident = Vec::with_capacity(spine.rows.len());
    for row in &spine.rows {
        let start = vertex_index(&spine.vertices, row.first()?)?;
        let end = vertex_index(&spine.vertices, row.last()?)?;
        if start == end || distance(spine.vertices[start], spine.vertices[end]) == 0.0 {
            return None;
        }
        let key = if start < end {
            (start, end)
        } else {
            (end, start)
        };
        if !seen_ends.insert(key) {
            return None;
        }
        incident.push(common_planes(row, &planes)?);
        ends.push((start, end));
    }
    orient_outward(&spine.vertices, &mut planes)?;
    let rings = face_rings(&ends, &incident, &spine.vertices, &planes)?;
    if !endpoint_box_matches(&spine.vertices, &ends) {
        return None;
    }
    Some(Solid {
        vertices: spine.vertices.clone(),
        ends,
        planes,
        rings,
    })
}

pub(super) fn vertex_index(vertices: &[[f64; 3]], point: &[f64; 3]) -> Option<usize> {
    vertices.iter().position(|vertex| vertex == point)
}

/// Planes within one binary32 ulp of every point of the row. A corner of a
/// planar solid lies on three faces; the two faces of the edge are the planes
/// shared by all of its points.
fn common_planes(points: &[[f64; 3]], planes: &[Plane]) -> Option<[usize; 2]> {
    let mut common: Option<Vec<usize>> = None;
    for point in points {
        let hits: Vec<usize> = planes
            .iter()
            .enumerate()
            .filter(|(_, plane)| on_plane(*point, plane))
            .map(|(index, _)| index)
            .collect();
        common = Some(match common {
            None => hits,
            Some(previous) => previous
                .into_iter()
                .filter(|index| hits.contains(index))
                .collect(),
        });
    }
    let common = common?;
    let first = *common.first()?;
    let second = *common.get(1)?;
    (common.len() == 2).then_some([first, second])
}

fn orient_outward(vertices: &[[f64; 3]], planes: &mut [Plane]) -> Option<()> {
    let center = centroid(vertices)?;
    for plane in planes {
        let toward = sub(center, plane.origin);
        let gap =
            toward[0] * plane.normal[0] + toward[1] * plane.normal[1] + toward[2] * plane.normal[2];
        if !gap.is_finite() || ulps(gap.abs(), center, plane.origin) <= COPLANAR_ULPS {
            return None;
        }
        if gap > 0.0 {
            plane.normal = [-plane.normal[0], -plane.normal[1], -plane.normal[2]];
        }
    }
    Some(())
}

fn face_rings(
    ends: &[(usize, usize)],
    incident: &[[usize; 2]],
    vertices: &[[f64; 3]],
    planes: &[Plane],
) -> Option<Vec<Vec<(usize, bool)>>> {
    let mut rings = Vec::with_capacity(planes.len());
    let mut senses: Vec<Vec<bool>> = vec![Vec::new(); ends.len()];
    for (face, plane) in planes.iter().enumerate() {
        let mut adjacent: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for (edge, faces) in incident.iter().enumerate() {
            if !faces.contains(&face) {
                continue;
            }
            let (start, end) = ends[edge];
            adjacent.entry(start).or_default().push((edge, end));
            adjacent.entry(end).or_default().push((edge, start));
        }
        if adjacent.is_empty() || adjacent.values().any(|links| links.len() != 2) {
            return None;
        }
        let start = *adjacent.keys().next()?;
        let mut choices = adjacent.get(&start)?.clone();
        choices.sort_by_key(|(edge, _)| *edge);
        let (mut edge, mut next) = *choices.first()?;
        let mut previous = start;
        let mut ring = Vec::new();
        let mut polygon = vec![*vertices.get(start)?];
        let mut seen = BTreeSet::new();
        loop {
            if !seen.insert(edge) {
                return None;
            }
            ring.push((edge, ends[edge].0 == previous));
            if next == start {
                break;
            }
            polygon.push(*vertices.get(next)?);
            let links = adjacent.get(&next)?;
            let step = links.iter().find(|(candidate, _)| *candidate != edge)?;
            previous = next;
            edge = step.0;
            next = step.1;
            if seen.len() > adjacent.len() {
                return None;
            }
        }
        if seen.len() != adjacent.len() {
            return None;
        }
        let newell = polygon_normal(&polygon)?;
        let length = distance(newell, [0.0, 0.0, 0.0]);
        let alignment =
            newell[0] * plane.normal[0] + newell[1] * plane.normal[1] + newell[2] * plane.normal[2];
        if !alignment.is_finite() || alignment.abs() <= NEWELL_PARALLEL * length {
            return None;
        }
        if alignment < 0.0 {
            ring.reverse();
            for step in &mut ring {
                step.1 = !step.1;
            }
        }
        for (edge, forward) in &ring {
            senses.get_mut(*edge)?.push(*forward);
        }
        rings.push(ring);
    }
    if senses
        .iter()
        .any(|pair| pair.len() != 2 || pair.first().copied() == pair.get(1).copied())
    {
        return None;
    }
    Some(rings)
}

pub(super) fn polygon_normal(ring: &[[f64; 3]]) -> Option<[f64; 3]> {
    if ring.len() < 3 {
        return None;
    }
    let mut normal = [0.0; 3];
    for (index, current) in ring.iter().enumerate() {
        let next = if index + 1 == ring.len() {
            ring.first()?
        } else {
            ring.get(index.checked_add(1)?)?
        };
        normal[0] += (current[1] - next[1]) * (current[2] + next[2]);
        normal[1] += (current[2] - next[2]) * (current[0] + next[0]);
        normal[2] += (current[0] - next[0]) * (current[1] + next[1]);
    }
    (normal.iter().all(|component| component.is_finite()) && distance(normal, [0.0; 3]) != 0.0)
        .then_some(normal)
}

pub(super) fn endpoint_box_matches(vertices: &[[f64; 3]], ends: &[(usize, usize)]) -> bool {
    let mut used = Vec::new();
    for (start, end) in ends {
        if let (Some(start), Some(end)) = (vertices.get(*start), vertices.get(*end)) {
            used.push(*start);
            used.push(*end);
        }
    }
    match (component_bounds(vertices), component_bounds(&used)) {
        (Some(all), Some(endpoints)) => all == endpoints,
        _ => false,
    }
}

pub(super) fn component_bounds(points: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    let mut minimum = [f64::INFINITY; 3];
    let mut maximum = [f64::NEG_INFINITY; 3];
    if points.is_empty() {
        return None;
    }
    for point in points {
        for axis in 0..3 {
            let value = *point.get(axis)?;
            if !value.is_finite() {
                return None;
            }
            minimum[axis] = minimum[axis].min(value);
            maximum[axis] = maximum[axis].max(value);
        }
    }
    Some((minimum, maximum))
}

pub(super) fn fit_plane(points: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    let origin = *points.first()?;
    let mut normal = None;
    for (left_index, left) in points.iter().enumerate().skip(1) {
        for right in points.iter().skip(left_index.checked_add(1)?) {
            let left_edge = sub(*left, origin);
            let right_edge = sub(*right, origin);
            let product = cross(left_edge, right_edge);
            let scale = 1.0_f64.max(distance(left_edge, [0.0; 3]) * distance(right_edge, [0.0; 3]));
            if distance(product, [0.0; 3]) <= COLLINEAR_CROSS * scale {
                continue;
            }
            normal = unit(product);
            break;
        }
        if normal.is_some() {
            break;
        }
    }
    let normal = normal?;
    for point in points {
        let gap = (point[0] - origin[0]) * normal[0]
            + (point[1] - origin[1]) * normal[1]
            + (point[2] - origin[2]) * normal[2];
        if ulps(gap.abs(), *point, origin) > COPLANAR_ULPS {
            return None;
        }
    }
    Some((origin, normal))
}

/// Whether `point` lies on `plane` within one binary32 ulp of the larger of
/// 1 and the absolute coordinates of the point and the plane origin (§5.2).
pub(crate) fn on_plane(point: [f64; 3], plane: &Plane) -> bool {
    let gap = (point[0] - plane.origin[0]) * plane.normal[0]
        + (point[1] - plane.origin[1]) * plane.normal[1]
        + (point[2] - plane.origin[2]) * plane.normal[2];
    ulps(gap.abs(), point, plane.origin) <= PLANE_POINT_ULPS
}

fn f32_ulp(value: f64) -> f64 {
    let Some(magnitude) = f32_from_f64(value.abs()) else {
        return f64::INFINITY;
    };
    let Ok(exponent) = u8::try_from((magnitude.to_bits() >> 23) & 0xff) else {
        return f64::INFINITY;
    };
    if exponent == 0 {
        return f64::from(f32::from_bits(1));
    }
    let unbiased = i32::from(exponent) - 127 - 23;
    2.0_f64.powi(unbiased)
}

fn ulps(distance: f64, point: [f64; 3], anchor: [f64; 3]) -> f64 {
    let mut scale = 1.0_f64;
    for coordinate in point.into_iter().chain(anchor) {
        scale = scale.max(coordinate.abs());
    }
    distance / f32_ulp(scale)
}

pub(super) fn centroid(vertices: &[[f64; 3]]) -> Option<[f64; 3]> {
    let count = f64_from_index(vertices.len())?;
    if count == 0.0 {
        return None;
    }
    let mut sum = [0.0; 3];
    for vertex in vertices {
        for (axis, coordinate) in vertex.iter().enumerate() {
            sum[axis] += coordinate;
        }
    }
    let center = [sum[0] / count, sum[1] / count, sum[2] / count];
    center
        .iter()
        .all(|coordinate| coordinate.is_finite())
        .then_some(center)
}

pub(super) fn unit(value: [f64; 3]) -> Option<[f64; 3]> {
    let direction = unit_vector(value)?;
    let raw = direction.as_raw();
    Some([raw.x, raw.y, raw.z])
}

pub(super) fn sub(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
}

pub(super) fn cross(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [
        left[1] * right[2] - left[2] * right[1],
        left[2] * right[0] - left[0] * right[2],
        left[0] * right[1] - left[1] * right[0],
    ]
}

pub(super) fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
}

type Triangle = [[f64; 3]; 3];

/// Twice the area vector of `triangle`.
fn area_vector([a, b, c]: &Triangle) -> [f64; 3] {
    cross(sub(*b, *a), sub(*c, *a))
}

pub(super) fn distance(left: [f64; 3], right: [f64; 3]) -> f64 {
    (left[0] - right[0])
        .hypot(left[1] - right[1])
        .hypot(left[2] - right[2])
}

pub(super) fn point_run_id<T>(kind: &str, key: impl std::fmt::Display) -> Result<T, CodecError>
where
    T: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>,
{
    T::try_from(format!("catia:point_run:{kind}#{key}")).map_err(CodecError::malformed)
}

fn emit(solid: &Solid) -> Result<Option<(CadIr, FaceFamilies)>, CodecError> {
    let mut ir = CadIr::empty();
    let mut face_families = FaceFamilies::default();
    for (index, point) in solid.vertices.iter().enumerate() {
        let Some(position) = FinitePoint3::new(Point3::new(point[0], point[1], point[2])) else {
            return Ok(None);
        };
        let point_id = point_run_id::<PointId>("point", index)?;
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), position, None));
        ir.geometry.vertices.push(Vertex {
            id: point_run_id::<VertexId>("vertex", index)?,
            point: point_id,
            tolerance: None,
        });
    }
    for (index, (start, end)) in solid.ends.iter().enumerate() {
        let Some(origin) = solid.vertices.get(*start).copied() else {
            return Ok(None);
        };
        let Some(target) = solid.vertices.get(*end).copied() else {
            return Ok(None);
        };
        let direction = sub(target, origin);
        let length = distance(direction, [0.0; 3]);
        let Some(direction) = unit(direction) else {
            return Ok(None);
        };
        let curve_id = point_run_id::<CurveId>("curve", index)?;
        let Ok(line) = LineCurve::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(direction[0], direction[1], direction[2]),
        ) else {
            return Ok(None);
        };
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            source_object: None,
        });
        let Ok(carrier) = EdgeCarrier::new(Some(curve_id), Some([0.0, length])) else {
            return Ok(None);
        };
        ir.geometry.edges.push(Edge {
            id: point_run_id::<EdgeId>("edge", index)?,
            carrier,
            ends: Some(EdgeEnds::new(
                point_run_id::<VertexId>("vertex", *start)?,
                point_run_id::<VertexId>("vertex", *end)?,
            )),
            tolerance: None,
        });
    }
    let shell_id = point_run_id::<ShellId>("shell", 0usize)?;
    let mut partners: BTreeMap<usize, Vec<CoedgeId>> = BTreeMap::new();
    for (face, (plane, ring)) in solid.planes.iter().zip(&solid.rings).enumerate() {
        let Some(normal) = unit(plane.normal) else {
            return Ok(None);
        };
        let normal = Vector3::new(normal[0], normal[1], normal[2]);
        let Ok(surface) = PlaneSurface::try_new(
            Point3::new(plane.origin[0], plane.origin[1], plane.origin[2]),
            normal,
            derive_reference_direction(normal),
        ) else {
            return Ok(None);
        };
        let surface_id = point_run_id::<SurfaceId>("surface", face)?;
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(surface)),
            source_object: None,
        });
        let loop_id = point_run_id::<LoopId>("loop", face)?;
        let face_id = point_run_id::<FaceId>("face", face)?;
        let mut coedge_ids = Vec::with_capacity(ring.len());
        for ordinal in 0..ring.len() {
            coedge_ids.push(point_run_id::<CoedgeId>(
                "coedge",
                format!("{face}:{ordinal}"),
            )?);
        }
        let Ok(boundary) = LoopRing::new(coedge_ids.clone(), Vec::new()) else {
            return Ok(None);
        };
        for (ordinal, (edge, forward)) in ring.iter().enumerate() {
            let Some(coedge_id) = coedge_ids.get(ordinal).cloned() else {
                return Ok(None);
            };
            ir.geometry.coedges.push(Coedge {
                id: coedge_id.clone(),
                owner_loop: loop_id.clone(),
                edge: point_run_id::<EdgeId>("edge", *edge)?,
                radial_next: coedge_id.clone(),
                sense: if *forward {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                pcurves: Vec::new(),
                use_curve: None,
            });
            partners.entry(*edge).or_default().push(coedge_id);
        }
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(boundary),
        });
        face_families.record_point_run(face_id.clone(), face)?;
        ir.geometry.faces.push(Face {
            id: face_id,
            shell: shell_id.clone(),
            surface: surface_id,
            sense: Sense::Forward,
            loops: FaceLoops::classified(loop_id, Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let partner_of: BTreeMap<String, CoedgeId> = partners
        .values()
        .filter_map(|coedges| {
            let first = coedges.first()?;
            let second = coedges.get(1)?;
            Some([
                (first.as_str().to_owned(), second.clone()),
                (second.as_str().to_owned(), first.clone()),
            ])
        })
        .flatten()
        .collect();
    for coedge in &mut ir.geometry.coedges {
        if let Some(partner) = partner_of.get(coedge.id.as_str()) {
            coedge.radial_next = partner.clone();
        }
    }
    let region_id = point_run_id::<RegionId>("region", 0usize)?;
    let body_id = point_run_id::<BodyId>("body", 0usize)?;
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body {
        id: body_id,
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    Ok(Some((ir, face_families)))
}

#[cfg(test)]
mod tests {
    use super::decode_ir;
    use cadmpeg_ir::topology::Sense;

    const CORNERS: [[f32; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
        [0.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 10.0, 10.0],
        [0.0, 10.0, 10.0],
    ];
    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    fn le_f32(value: f32, out: &mut Vec<u8>) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn point_row(start: [f32; 3], end: [f32; 3], out: &mut Vec<u8>) {
        out.extend_from_slice(&[0x03, 0x02, 0x01]);
        for corner in [start, end] {
            for coordinate in corner {
                le_f32(coordinate, out);
            }
        }
    }

    fn vertex(corner: [f32; 3], out: &mut Vec<u8>) {
        out.extend_from_slice(&[0x05, 0x08, 0x01]);
        for coordinate in corner {
            le_f32(coordinate, out);
        }
    }

    fn plane_record(tag: u32, center: [f32; 3]) -> Vec<u8> {
        let mut record = vec![0; analytic_plane_len()];
        record[..4].copy_from_slice(&tag.to_le_bytes());
        record[4] = 0x02;
        record[5] = 0x00;
        record[6] = 0x33;
        record[7] = 0x32;
        record[48] = 0x01;
        let mut cursor = 32;
        for coordinate in center {
            record[cursor..cursor + 4].copy_from_slice(&coordinate.to_le_bytes());
            cursor += 4;
        }
        record
    }

    fn analytic_plane_len() -> usize {
        crate::layout::analytic_surface_plane::LEN
    }

    fn frame_trim(normal: [f32; 3]) -> Vec<u8> {
        let mut record = vec![0x01, 0x4a, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00];
        for coordinate in normal {
            le_f32(coordinate, &mut record);
        }
        record.push(0x04);
        record.extend_from_slice(&[0, 0, 0, 0]);
        record
    }

    fn handle_trim(handles: [u8; 4]) -> Vec<u8> {
        let mut record = vec![0x01, 0x42, 0x01, 0xff, 0x04, 0x00, 0x00, 0x00, 0x04];
        record.extend_from_slice(&handles);
        record
    }

    fn cube_tables(second_kind: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0x01, 0x01, 0x0c]);
        for (start, end) in EDGES {
            point_row(CORNERS[start], CORNERS[end], &mut bytes);
        }
        bytes.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        if second_kind {
            bytes.extend_from_slice(&[0x01, 0x02, 0x01]);
            point_row(CORNERS[0], CORNERS[1], &mut bytes);
            bytes.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        }
        bytes.extend_from_slice(&[0x01, 0x06, 0x08]);
        for corner in CORNERS {
            vertex(corner, &mut bytes);
        }
        bytes
    }

    fn fbb_rows() -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..6 {
            bytes.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        bytes
    }

    fn plane_chain(count: usize) -> Vec<u8> {
        let centers = [
            [5.0, 5.0, 0.0],
            [5.0, 5.0, 10.0],
            [5.0, 0.0, 5.0],
            [10.0, 5.0, 5.0],
            [5.0, 10.0, 5.0],
            [0.0, 5.0, 5.0],
        ];
        let mut bytes = Vec::new();
        for (index, center) in centers.into_iter().take(count).enumerate() {
            let tag = u32::try_from(index).unwrap_or(0).saturating_add(1);
            bytes.extend(plane_record(tag, center));
        }
        bytes
    }

    fn store(trims: &[u8], plane_count: usize, second_kind: bool) -> (Vec<u8>, Vec<u8>) {
        let mut main = Vec::new();
        main.extend_from_slice(trims);
        main.extend(fbb_rows());
        main.extend(cube_tables(second_kind));
        (main, plane_chain(plane_count))
    }

    fn assert_closed_cube(main: &[u8], surfaces: &[u8]) {
        let Some((mut ir, _)) = decode_ir(main, surfaces).expect("point-run decode") else {
            panic!("planar cube did not close");
        };
        assert_eq!(ir.geometry.faces.len(), 6);
        assert_eq!(ir.geometry.edges.len(), 12);
        assert_eq!(ir.geometry.vertices.len(), 8);
        assert_eq!(ir.geometry.coedges.len(), 24);
        cadmpeg_ir::examples::add_document_root(&mut ir);
        ir.finalize();
        let report = cadmpeg_ir::validate_neutral(&ir).expect("neutral validation");
        assert!(report.is_ok(), "{:?}", report.findings);
        assert_eq!(report.error_count(), 0);
        assert_eq!(report.warning_count(), 0);
        for edge in &ir.geometry.edges {
            let coedges: Vec<_> = ir
                .geometry
                .coedges
                .iter()
                .filter(|coedge| coedge.edge == edge.id)
                .collect();
            assert_eq!(coedges.len(), 2);
            assert_ne!(coedges[0].sense, coedges[1].sense);
            assert_eq!(coedges[0].radial_next, coedges[1].id);
            assert_eq!(coedges[1].radial_next, coedges[0].id);
            assert!(matches!(coedges[0].sense, Sense::Forward | Sense::Reversed));
        }
        let mut minimum = [f64::INFINITY; 3];
        let mut maximum = [f64::NEG_INFINITY; 3];
        for point in &ir.geometry.points {
            let position = point.position().get();
            for (axis, coordinate) in [position.x, position.y, position.z].into_iter().enumerate() {
                minimum[axis] = minimum[axis].min(coordinate);
                maximum[axis] = maximum[axis].max(coordinate);
            }
        }
        assert_eq!(minimum, [0.0, 0.0, 0.0]);
        assert_eq!(maximum, [10.0, 10.0, 10.0]);
    }

    #[test]
    fn frame_planes_emit_a_closed_cube() {
        let frames = [
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
        ];
        let mut trims = Vec::new();
        for frame in frames {
            trims.extend(frame_trim(frame));
        }
        let (main, surfaces) = store(&trims, 6, false);
        assert_closed_cube(&main, &surfaces);
    }

    #[test]
    fn handle_planes_emit_a_closed_cube() {
        let faces = [
            [0, 1, 2, 3],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [0, 3, 7, 4],
        ];
        let mut trims = Vec::new();
        for face in faces {
            trims.extend(handle_trim(face));
        }
        let (main, surfaces) = store(&trims, 6, false);
        assert_closed_cube(&main, &surfaces);
    }

    #[test]
    fn a_nested_catpart_decodes_the_point_run_solid() {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        let faces = [
            [0, 1, 2, 3],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [0, 3, 7, 4],
        ];
        let mut trims = Vec::new();
        for face in faces {
            trims.extend(handle_trim(face));
        }
        let (main, surfaces) = store(&trims, 6, false);
        let file =
            crate::test_support::test_container::standard_catpart_from_streams(&main, &surfaces);
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(ctx, file.clone())
        })
        .expect("scan the container");
        assert_eq!(scan.variant, crate::variant::Variant::StandardNested);
        let decoded = crate::CatiaCodec
            .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
            .expect("decode");
        let geometry = &decoded.ir().geometry;
        assert_eq!(geometry.faces.len(), 6);
        assert_eq!(geometry.edges.len(), 12);
        assert_eq!(geometry.vertices.len(), 8);
    }

    #[test]
    fn a_second_point_run_table_is_not_the_solid() {
        let mut trims = Vec::new();
        trims.extend(frame_trim([0.0, 0.0, 1.0]));
        let (main, surfaces) = store(&trims, 6, true);
        assert!(decode_ir(&main, &surfaces).expect("decode").is_none());
    }

    fn write_bounds(record: &mut [u8], at: usize, center: [f32; 3], half: [f32; 3], radius: f32) {
        let values = [
            center[0], center[1], center[2], half[0], half[1], half[2], center[0], center[1],
            center[2], radius,
        ];
        for (index, value) in values.into_iter().enumerate() {
            let start = at + index * 4;
            record[start..start + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    fn be_f32(value: f32, record: &mut [u8], at: usize) {
        record[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn cylinder_record(
        tag: u32,
        origin: [f32; 3],
        radius: f32,
        center: [f32; 3],
        half: [f32; 3],
    ) -> Vec<u8> {
        let mut record = vec![0; crate::layout::analytic_surface_cylinder::LEN];
        record[..4].copy_from_slice(&tag.to_le_bytes());
        record[4] = 0x1a;
        record[5] = 0x00;
        record[6] = 0x33;
        record[7] = 0x33;
        be_f32(origin[0], &mut record, 8);
        be_f32(origin[1], &mut record, 12);
        be_f32(origin[2], &mut record, 16);
        be_f32(0.0, &mut record, 20);
        be_f32(0.0, &mut record, 24);
        be_f32(radius, &mut record, 28);
        write_bounds(&mut record, 32, center, half, 20.0);
        record[72] = 0x01;
        record
    }

    fn plane_record_bounded(tag: u32, center: [f32; 3], half: [f32; 3], sign: u8) -> Vec<u8> {
        let mut record = vec![0; analytic_plane_len()];
        record[..4].copy_from_slice(&tag.to_le_bytes());
        record[4] = 0x02;
        record[5] = 0x00;
        record[6] = 0x33;
        record[7] = 0x32;
        write_bounds(&mut record, 8, center, half, 20.0);
        record[48] = sign;
        record
    }

    fn sphere_record(tag: u32, radius: f32) -> Vec<u8> {
        let mut record = vec![0; crate::layout::analytic_surface_sphere::LEN];
        record[..4].copy_from_slice(&tag.to_le_bytes());
        record[4] = 0x12;
        record[5] = 0x00;
        record[6] = 0x33;
        record[7] = 0x35;
        be_f32(0.0, &mut record, 8);
        be_f32(0.0, &mut record, 12);
        be_f32(0.0, &mut record, 16);
        be_f32(radius, &mut record, 20);
        write_bounds(
            &mut record,
            24,
            [0.0, 0.0, 0.0],
            [radius, radius, radius],
            radius,
        );
        record[64] = 0x01;
        record
    }

    fn sample_circle_arc(
        z: f32,
        start: f32,
        end: f32,
        first: [f32; 3],
        last: [f32; 3],
        n: u8,
        out: &mut Vec<u8>,
    ) {
        out.extend_from_slice(&[0x03, n, 0x01]);
        let count = usize::from(n);
        for index in 0..count {
            let point = if index == 0 {
                first
            } else if index + 1 == count {
                last
            } else {
                let t = f32::from(u8::try_from(index).expect("sample index"))
                    / f32::from(n.saturating_sub(1));
                let angle = start + (end - start) * t;
                [10.0 * angle.cos(), 10.0 * angle.sin(), z]
            };
            for coordinate in point {
                le_f32(coordinate, out);
            }
        }
    }

    #[test]
    fn two_tables_emit_a_closed_cylinder() {
        let verts = [
            [10.0, 0.0, 0.0],
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 4.0],
            [-10.0, 0.0, 4.0],
        ];
        let mut main = Vec::new();
        for _ in 0..4 {
            main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend_from_slice(&[0x01, 0x01, 0x04]);
        sample_circle_arc(
            0.0,
            0.0,
            std::f32::consts::PI,
            verts[0],
            verts[1],
            5,
            &mut main,
        );
        sample_circle_arc(
            0.0,
            std::f32::consts::PI,
            std::f32::consts::TAU,
            verts[1],
            verts[0],
            5,
            &mut main,
        );
        sample_circle_arc(
            4.0,
            0.0,
            std::f32::consts::PI,
            verts[2],
            verts[3],
            5,
            &mut main,
        );
        sample_circle_arc(
            4.0,
            std::f32::consts::PI,
            std::f32::consts::TAU,
            verts[3],
            verts[2],
            5,
            &mut main,
        );
        main.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        main.extend_from_slice(&[0x01, 0x02, 0x02]);
        point_row(verts[0], verts[2], &mut main);
        point_row(verts[1], verts[3], &mut main);
        main.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        main.extend_from_slice(&[0x01, 0x06, 0x04]);
        for corner in verts {
            vertex(corner, &mut main);
        }
        let mut surfaces = Vec::new();
        surfaces.extend(cylinder_record(
            1,
            [0.0, 0.0, 0.0],
            10.0,
            [0.0, 5.0, 2.0],
            [10.0, 5.0, 2.0],
        ));
        surfaces.extend(cylinder_record(
            2,
            [0.0, 0.0, 0.0],
            10.0,
            [0.0, -5.0, 2.0],
            [10.0, 5.0, 2.0],
        ));
        surfaces.extend(plane_record_bounded(
            3,
            [0.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            0xff,
        ));
        surfaces.extend(plane_record_bounded(
            4,
            [0.0, 0.0, 4.0],
            [10.0, 10.0, 0.0],
            0x01,
        ));
        let Some((mut ir, _)) = decode_ir(&main, &surfaces).expect("point-run decode") else {
            panic!("cylinder did not close");
        };
        assert_eq!(ir.geometry.faces.len(), 4);
        assert_eq!(ir.geometry.edges.len(), 6);
        assert_eq!(ir.geometry.vertices.len(), 4);
        cadmpeg_ir::examples::add_document_root(&mut ir);
        ir.finalize();
        let report = cadmpeg_ir::validate_neutral(&ir).expect("neutral validation");
        assert!(report.is_ok(), "{:?}", report.findings);
    }

    #[test]
    fn a_kind_02_table_emits_a_closed_sphere() {
        let verts = [[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0]];
        let mut main = Vec::new();
        for _ in 0..2 {
            main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend_from_slice(&[0x01, 0x02, 0x02]);
        sample_circle_arc(
            0.0,
            0.0,
            std::f32::consts::PI,
            verts[0],
            verts[1],
            5,
            &mut main,
        );
        sample_circle_arc(
            0.0,
            0.0,
            -std::f32::consts::PI,
            verts[0],
            verts[1],
            5,
            &mut main,
        );
        main.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        main.extend_from_slice(&[0x01, 0x06, 0x02]);
        for corner in verts {
            vertex(corner, &mut main);
        }
        let mut surfaces = sphere_record(1, 10.0);
        surfaces.extend(sphere_record(2, 10.0));
        let Some((ir, _)) = decode_ir(&main, &surfaces).expect("point-run decode") else {
            panic!("sphere did not close");
        };
        assert_eq!(ir.geometry.faces.len(), 2);
        assert_eq!(ir.geometry.edges.len(), 2);
        assert_eq!(ir.geometry.vertices.len(), 2);
    }

    #[test]
    fn a_nine_sample_sphere_row_emits_a_closed_sphere() {
        let verts = [[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0]];
        let mut main = Vec::new();
        for _ in 0..2 {
            main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0x01, 0x02, 0x03, 0x04]);
        }
        main.extend_from_slice(&[0x01, 0x02, 0x02]);
        sample_circle_arc(
            0.0,
            0.0,
            std::f32::consts::PI,
            verts[0],
            verts[1],
            9,
            &mut main,
        );
        sample_circle_arc(
            0.0,
            0.0,
            -std::f32::consts::PI,
            verts[0],
            verts[1],
            9,
            &mut main,
        );
        main.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        main.extend_from_slice(&[0x01, 0x06, 0x02]);
        for corner in verts {
            vertex(corner, &mut main);
        }
        let mut surfaces = sphere_record(1, 10.0);
        surfaces.extend(sphere_record(2, 10.0));
        let Some((ir, _)) = decode_ir(&main, &surfaces).expect("point-run decode") else {
            panic!("sphere did not close");
        };
        assert_eq!(ir.geometry.faces.len(), 2);
        assert_eq!(ir.geometry.edges.len(), 2);
    }

    #[test]
    fn a_short_plane_chain_is_not_the_solid() {
        let frames = [
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
        ];
        let mut trims = Vec::new();
        for frame in frames {
            trims.extend(frame_trim(frame));
        }
        let (main, surfaces) = store(&trims, 5, false);
        assert!(decode_ir(&main, &surfaces).expect("decode").is_none());
    }

    #[test]
    fn non_coplanar_handles_without_frames_do_not_close() {
        let faces = [
            [0, 1, 2, 6],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [0, 3, 7, 4],
        ];
        let mut trims = Vec::new();
        for face in faces {
            trims.extend(handle_trim(face));
        }
        let (main, surfaces) = store(&trims, 6, false);
        assert!(decode_ir(&main, &surfaces).expect("decode").is_none());
    }

    #[test]
    fn a_handle_row_is_not_a_point_run() {
        let mut main = fbb_rows();
        main.extend_from_slice(&[0x01, 0x01, 0x01, 0x02, 0x02, 0x00, 0x01]);
        main.extend_from_slice(&crate::families::standard::fbb::EDGE_DELIMITER);
        main.extend_from_slice(&[0x01, 0x06, 0x01]);
        vertex(CORNERS[0], &mut main);
        assert!(decode_ir(&main, &plane_chain(6)).expect("decode").is_none());
    }
}
