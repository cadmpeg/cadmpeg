// SPDX-License-Identifier: Apache-2.0
//! The tessellation of one face.

use std::f64::consts::TAU;

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::ids::{CoedgeId, FaceId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, Face, FaceLoops, LoopBoundary, Sense};

use crate::boundary::{trace, EdgeCache, Sampler, TracedLoop};
use crate::domain::{clockwise_on_open_carrier, regions, reversed, Frame, Node, Region, Ring};
use crate::pcurve::DerivedPcurve;
use crate::plane::{cross, dot, length, scaled, sub, unit, Uv};
use crate::refine::{Limits, Mesh};
use crate::surface::Carrier;
use crate::triangulate::{triangulate, Rings};
use crate::Options;
use cadmpeg_core::decode::WorkBudget;

const JUNCTION_RATIO: f64 = 1e-7;
const FACE_WORK: usize = 1 << 28;
const FOLDED_SHARE: f64 = 1e-3;
const DEGENERATE_AREA_RATIO: f64 = 1e-20;
const ISO_LINE_RATIO: f64 = 1e-9;

/// Why a face has no tessellation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    reason: String,
    misoriented: bool,
}

impl Refusal {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            misoriented: false,
        }
    }

    pub(crate) fn misoriented(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            misoriented: true,
        }
    }

    /// The reason.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

impl std::error::Error for Refusal {}

/// One coedge of a face in the face's parameter plane, in traversal order.
#[derive(Debug, Clone, PartialEq)]
pub struct CoedgeTrace {
    /// The traced coedge.
    pub coedge: CoedgeId,
    /// Parameters on the face's surface. A seam traced twice by one loop
    /// lies a whole period apart in its two uses.
    pub uv: Vec<[f64; 2]>,
    /// The model points of the samples: edge-curve points, or the pole of a
    /// degenerate edge.
    pub points: Vec<Point3>,
    /// The parameters come from the coedge's own pcurve.
    pub from_pcurve: bool,
    /// The pcurve derived to [`crate::Options::pcurve_tolerance`], where the
    /// options state one, the coedge has an edge curve and no pcurve of its
    /// own, and the chords of [`Self::uv`] miss that tolerance.
    pub derived: Option<DerivedPcurve>,
}

/// One coedge of a face as a curve in the parameters of the surface.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundaryTrace {
    /// The traced coedge.
    pub coedge: CoedgeId,
    /// The parameters of the edge curve at the samples, in traversal order. A
    /// degenerate edge has none.
    pub params: Vec<f64>,
    /// The samples on the surface, in traversal order, continuous along the
    /// loop. A degenerate edge has its two ends.
    pub uv: Vec<[f64; 2]>,
    /// The curve that follows the edge curve to
    /// [`crate::Options::pcurve_tolerance`], where the chords of
    /// [`Self::uv`] miss that tolerance.
    pub derived: Option<DerivedPcurve>,
    /// The largest distance found between the edge curve and the surface.
    pub deviation: f64,
}

/// The boundary of `face_id`, one list for each loop, without a mesh.
pub(crate) fn boundary(
    scope: Scope<'_, '_>,
    face_id: &FaceId,
) -> Result<Vec<Vec<BoundaryTrace>>, Refusal> {
    let index = scope.index;
    let face = index
        .faces(face_id.as_str(), StandardIndex)
        .ok_or_else(|| Refusal::new(format!("the face {face_id} is not in the model")))?;
    let work = WorkBudget::new(FACE_WORK);
    let carrier = Carrier::new(index, &work, scope.admission, &face.surface)?;
    let forward = (face.sense != Sense::Reversed) == (carrier.normal_sign > 0.0);
    let sampler = Sampler {
        index,
        work: &work,
        admission: scope.admission,
        chord: scope.options.chord,
        angle: scope.options.angle,
    };
    let loops = match layout(&sampler, scope.edges, &carrier, face, forward) {
        Err(refusal) if refusal.misoriented => {
            layout(&sampler, scope.edges, &carrier, face, !forward).map_err(|_| refusal)?
        }
        laid => laid?,
    }
    .0;
    let tolerance = scope
        .options
        .pcurve_tolerance
        .unwrap_or(scope.options.chord);
    let mut boundary = Vec::with_capacity(loops.len());
    for traced in loops {
        let mut coedges = Vec::with_capacity(traced.coedges.len());
        for coedge in traced.coedges {
            let mut deviation = 0.0_f64;
            let mut derived = None;
            if !coedge.degenerate {
                for (uv, point) in coedge.uv.iter().zip(&coedge.points) {
                    if let Some(on) = carrier.point(*uv)? {
                        deviation = deviation.max(crate::plane::distance(on, *point));
                    }
                }
                // The end samples are the vertices, which can lie off the curve.
                let edge = index.edges(coedge.coedge.edge.as_str(), StandardIndex);
                if let Some(curve) = edge.and_then(Edge::curve) {
                    for (t, uv) in [
                        (coedge.params.first(), coedge.uv.first()),
                        (coedge.params.last(), coedge.uv.last()),
                    ] {
                        let (Some(t), Some(uv)) = (t, uv) else {
                            continue;
                        };
                        if let (Some(at), Some(on)) =
                            (sampler.curve_point(curve, *t)?, carrier.point(*uv)?)
                        {
                            deviation = deviation.max(crate::plane::distance(on, at));
                        }
                    }
                }
                // No curve on the surface is nearer to the edge than the surface is.
                let tolerance = tolerance.max(2.0 * deviation);
                if let Some((curve, off)) =
                    crate::pcurve::derive(&sampler, &carrier, &coedge, tolerance)?
                {
                    deviation = deviation.max(off);
                    derived = Some(curve);
                }
                deviation = deviation.max(tolerance);
            }
            coedges.push(BoundaryTrace {
                coedge: coedge.coedge.id.clone(),
                params: coedge.params,
                uv: coedge.uv,
                derived,
                deviation,
            });
        }
        boundary.push(coedges);
    }
    Ok(boundary)
}

/// The triangles of one face.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceMesh {
    /// Vertex positions: edge samples on the boundary, surface points
    /// inside.
    pub positions: Vec<Point3>,
    /// Unit normals, oriented with the face.
    pub normals: Vec<Vector3>,
    /// Counterclockwise about the face's oriented normal.
    pub triangles: Vec<[usize; 3]>,
    /// The coedges of every loop, in loop order.
    pub coedges: Vec<CoedgeTrace>,
    /// The largest distance between a boundary sample and the surface.
    pub deviation: f64,
    /// Refinement stopped before its chord or angle limits were verified.
    pub refinement_exhausted: bool,
}

fn ring(traced: &TracedLoop<'_>, left: bool) -> Ring {
    let mut nodes = Vec::new();
    let count = traced.coedges.len();
    for (position, coedge) in traced.coedges.iter().enumerate() {
        let next = traced.coedges[(position + 1) % count].uv.first().copied();
        let samples = coedge.uv.len();
        for (at, (uv, point)) in coedge.uv.iter().zip(&coedge.points).enumerate() {
            let last = at + 1 == samples;
            let jump = last
                && (position + 1 < count || traced.closes_at_pole)
                && next.is_some_and(|next| {
                    let scale = 1.0 + uv[0].abs() + uv[1].abs();
                    (next[0] - uv[0]).abs().max((next[1] - uv[1]).abs()) > JUNCTION_RATIO * scale
                });
            if last && !jump {
                continue;
            }
            nodes.push(Node {
                uv: *uv,
                point: Some(*point),
                open: coedge.degenerate || jump,
            });
        }
    }
    if left {
        return Ring {
            nodes,
            closure: traced.closure,
        };
    }
    Ring {
        nodes: reversed(&nodes),
        closure: [-traced.closure[0], -traced.closure[1]],
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Scope<'t, 'ir> {
    pub(crate) index: &'t ModelIndex<'ir>,
    pub(crate) options: Options,
    pub(crate) admission: EvaluationAdmission<'t, 't>,
    pub(crate) edges: &'t EdgeCache,
}

pub(crate) fn boundary_edges<'ir>(index: &ModelIndex<'ir>, face: &FaceId) -> Vec<&'ir Edge> {
    let Some(face) = index.faces(face.as_str(), StandardIndex) else {
        return Vec::new();
    };
    face.loops
        .boundary()
        .into_iter()
        .flatten()
        .filter_map(|loop_id| index.loops(loop_id.as_str(), StandardIndex))
        .filter_map(|loop_| match &loop_.boundary {
            LoopBoundary::Ring(ring) => Some(ring.coedges()),
            LoopBoundary::Vertex { .. } => None,
        })
        .flatten()
        .filter_map(|coedge| index.coedges(coedge.as_str(), StandardIndex))
        .filter_map(|coedge| index.edges(coedge.edge.as_str(), StandardIndex))
        .collect()
}

pub(crate) fn tessellate(scope: Scope<'_, '_>, face_id: &FaceId) -> Result<FaceMesh, Refusal> {
    tessellate_within(scope, face_id, FACE_WORK)
}

pub(crate) fn tessellate_within(
    scope: Scope<'_, '_>,
    face_id: &FaceId,
    limit: usize,
) -> Result<FaceMesh, Refusal> {
    let index = scope.index;
    let options = scope.options;
    let face = index
        .faces(face_id.as_str(), StandardIndex)
        .ok_or_else(|| Refusal::new(format!("the face {face_id} is not in the model")))?;
    let work = WorkBudget::new(limit);
    let carrier = Carrier::new(index, &work, scope.admission, &face.surface)?;
    let sense = if face.sense == Sense::Reversed {
        -1.0
    } else {
        1.0
    };
    let mut orientation = sense * carrier.normal_sign;
    let sampler = Sampler {
        index,
        work: &work,
        admission: scope.admission,
        chord: options.chord,
        angle: options.angle,
    };
    let (traced_loops, regions) =
        match layout(&sampler, scope.edges, &carrier, face, orientation > 0.0) {
            Err(refusal) if refusal.misoriented => {
                let laid = layout(&sampler, scope.edges, &carrier, face, orientation < 0.0)
                    .map_err(|_| refusal)?;
                orientation = -orientation;
                laid
            }
            laid => laid?,
        };
    let mut mesh = Mesh {
        uv: Vec::new(),
        points: Vec::new(),
        normals: Vec::new(),
        scales: Vec::new(),
        triangles: Vec::new(),
        anisotropy: [1.0, 1.0],
    };
    let mut planar = carrier.planar();
    let mut fan = false;
    let single = regions.len() == 1;
    let mut fixed = Vec::new();
    let mut facets = Vec::new();
    for region in regions {
        let mut rings_by_index = Vec::new();
        for nodes in std::iter::once(&region.outer).chain(&region.holes) {
            let start = mesh.uv.len();
            for (at, node) in nodes.iter().enumerate() {
                let sample = carrier
                    .vertex_sample(node.uv, node.point)?
                    .ok_or_else(|| Refusal::new("a domain corner has no surface point"))?;
                if planar
                    && carrier
                        .point(node.uv)?
                        .is_none_or(|on| crate::plane::distance(on, sample.point) > options.chord)
                {
                    planar = false;
                }
                mesh.uv.push(node.uv);
                mesh.points.push(sample.point);
                mesh.normals.push(sample.normal);
                mesh.scales.push(sample.scales);
                fixed.push((!node.open).then_some(start + (at + 1) % nodes.len()));
            }
            let ring: Vec<_> = (start..mesh.uv.len()).collect();
            rings_by_index.push(ring);
        }
        let outer = rings_by_index.remove(0);
        if single
            && rings_by_index.is_empty()
            && carrier.apex.is_some()
            && carrier.axially_symmetric()
        {
            if let Some(sectors) = cone_fan(&carrier, &mut mesh, options)? {
                facets = sectors;
                fixed.resize(mesh.uv.len(), None);
                fan = true;
                continue;
            }
        }
        let triangles = triangulate(Rings {
            points: &mesh.uv,
            outer,
            holes: rings_by_index,
        })?;
        facets.extend(triangles);
    }
    mesh.triangles = crate::refine::adjacency(facets, &fixed)?;
    let limits = Limits {
        chord: options.chord,
        angle: options.angle,
        max_vertices: options.max_vertices,
    };
    let grid = if fan {
        None
    } else {
        mesh.grid(&carrier, &limits)?
    };
    let unrefined = mesh.stretched().then(|| mesh.clone());
    mesh.flip()?;
    let mut refinement_exhausted =
        !fan && !planar && mesh.refine(&carrier, &limits, grid.as_ref())?;
    if let Some(original) = unrefined.filter(|_| mesh.folded()) {
        mesh = original;
        mesh.anisotropy = [1.0, 1.0];
        mesh.flip()?;
        refinement_exhausted = mesh.refine(&carrier, &limits, grid.as_ref())?;
    }
    if (work.exhausted() || work.remaining() == 0) && mesh.folded_share() > FOLDED_SHARE {
        return Err(Refusal::new(
            "the face's evaluation work ran out and left its mesh folded",
        ));
    }
    let mut coedges = Vec::new();
    let mut deviation = 0.0_f64;
    for traced in traced_loops {
        for coedge in traced.coedges {
            refinement_exhausted |= coedge.refinement_exhausted;
            let derived = match options.pcurve_tolerance {
                Some(tolerance) if !coedge.from_pcurve && !coedge.degenerate => {
                    crate::pcurve::derive(&sampler, &carrier, &coedge, tolerance)?
                }
                _ => None,
            };
            if !coedge.degenerate {
                for (uv, point) in coedge.uv.iter().zip(&coedge.points) {
                    if carrier
                        .point(*uv)?
                        .is_some_and(|on| crate::plane::distance(on, *point) <= deviation)
                    {
                        continue;
                    }
                    if let Some((gap, _)) = carrier.deviation(*point, *uv)? {
                        deviation = deviation.max(gap);
                    }
                }
            }
            let derived = derived.map(|(derived, off)| {
                deviation = deviation.max(off);
                derived
            });
            coedges.push(CoedgeTrace {
                coedge: coedge.coedge.id.clone(),
                uv: coedge.uv,
                points: coedge.points,
                from_pcurve: coedge.from_pcurve,
                derived,
            });
        }
    }
    Ok(finish(
        &carrier,
        mesh,
        orientation,
        coedges,
        deviation,
        refinement_exhausted,
    ))
}

fn cone_fan(
    carrier: &Carrier<'_, '_>,
    mesh: &mut Mesh,
    options: Options,
) -> Result<Option<Vec<[usize; 3]>>, Refusal> {
    use cadmpeg_ir::compare::floats_agree;
    let Some(apex) = carrier.apex else {
        return Ok(None);
    };
    let n = mesh.uv.len();
    if n < 5 || n > options.max_vertices / 2 {
        return Ok(None);
    }
    let base = n - 2;
    let level = mesh.uv[0][1];
    if !mesh.uv[base..].iter().all(|uv| floats_agree(uv[1], apex))
        || !mesh.uv[..base].iter().all(|uv| floats_agree(uv[1], level))
        || !floats_agree((mesh.uv[base - 1][0] - mesh.uv[0][0]).abs(), TAU)
        || !floats_agree(mesh.uv[base][0], mesh.uv[base - 1][0])
        || !floats_agree(mesh.uv[base + 1][0], mesh.uv[0][0])
    {
        return Ok(None);
    }
    let mut sectors = Vec::with_capacity(base - 1);
    for i in 0..base - 1 {
        let j = i + 1;
        let (a, b) = (mesh.uv[i], mesh.uv[j]);
        let (Some(first), Some(second)) = (mesh.normals[i], mesh.normals[j]) else {
            return Ok(None);
        };
        let Some(middle) = carrier.point(crate::plane::midpoint(a, b))? else {
            return Ok(None);
        };
        if (b[0] - a[0]) * (apex - level) <= 0.0
            || (b[0] - a[0]).abs() > std::f64::consts::PI
            || crate::plane::angle(first, second) > options.angle
            || crate::plane::distance(middle, crate::plane::mid3(mesh.points[i], mesh.points[j]))
                > options.chord
        {
            return Ok(None);
        }
        sectors.push([i, j, base + i]);
    }
    let tip = mesh.points[base];
    mesh.uv.truncate(base);
    mesh.points.truncate(base);
    mesh.normals.truncate(base);
    mesh.scales.truncate(base);
    for &[i, j, _] in &sectors {
        mesh.uv.push([mesh.uv[i][0].midpoint(mesh.uv[j][0]), apex]);
        mesh.points.push(tip);
        mesh.scales.push([0.0, mesh.scales[i][1]]);
        mesh.normals.push(None);
    }
    Ok(Some(sectors))
}

fn layout<'ir>(
    sampler: &Sampler<'_, 'ir>,
    cache: &EdgeCache,
    carrier: &Carrier<'_, 'ir>,
    face: &'ir Face,
    left: bool,
) -> Result<(Vec<TracedLoop<'ir>>, Vec<Region>), Refusal> {
    let index = sampler.index;
    let mut traced_loops = Vec::new();
    let mut declared_outer = None;
    let mut poles: Vec<(Uv, Option<Point3>)> = Vec::new();
    let boundary = face.loops.boundary().ok_or_else(|| {
        Refusal::new(format!(
            "the face {} does not state its boundary in full, so its extent is not stated",
            face.id
        ))
    })?;
    for loop_id in boundary {
        let loop_ = index
            .loops(loop_id.as_str(), StandardIndex)
            .ok_or_else(|| Refusal::new(format!("the loop {loop_id} is not in the model")))?;
        match &loop_.boundary {
            LoopBoundary::Vertex { vertex, .. } => {
                let vertex = index
                    .vertices(vertex.as_str(), StandardIndex)
                    .and_then(|vertex| index.points(vertex.point.as_str(), StandardIndex));
                if let Some(point) = vertex {
                    let point = point.position().get();
                    if let Some(uv) = carrier.invert(point, None)? {
                        poles.push((uv, Some(point)));
                    }
                }
            }
            LoopBoundary::Ring(ring) => {
                let coedges = ring
                    .coedges()
                    .iter()
                    .map(|id| {
                        index.coedges(id.as_str(), StandardIndex).ok_or_else(|| {
                            Refusal::new(format!("the coedge {id} is not in the model"))
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if matches!(&face.loops, FaceLoops::Classified { outer, .. } if outer == loop_id) {
                    declared_outer = Some(traced_loops.len());
                }
                traced_loops.push(trace(sampler, cache, carrier, &coedges, left)?);
            }
        }
    }
    if let Some(apex) = carrier.apex {
        poles.push(([0.0, apex], carrier.point([0.0, apex])?));
    }
    for &circle in &carrier.pole_circles {
        let point = carrier.point([0.0, circle])?;
        for turn in [-TAU, 0.0, TAU] {
            poles.push(([0.0, circle + turn], point));
        }
    }
    let frame = Frame {
        periods: carrier.periods,
        domain: carrier
            .domain
            .filter(|_| carrier.pole_circles.is_empty() || traced_loops.is_empty()),
        poles,
        narrow: sampler.chord,
    };
    let rings: Vec<Ring> = traced_loops
        .iter()
        .map(|traced| ring(traced, left))
        .collect();
    if let Some(outer) = declared_outer.and_then(|at| rings.get(at)) {
        if clockwise_on_open_carrier(outer, &frame)? {
            return Err(Refusal::misoriented(
                "the declared outer loop runs clockwise around the face",
            ));
        }
    }
    Ok((traced_loops, regions(rings, &frame)?))
}

fn on_iso_line(uv: &[Uv], scales: &[[f64; 2]], corners: [usize; 3]) -> bool {
    let mut spread = [0.0_f64; 2];
    for (axis, width) in spread.iter_mut().enumerate() {
        let metric = corners
            .iter()
            .map(|corner| scales[*corner][axis])
            .sum::<f64>()
            / 3.0;
        let values = corners.map(|corner| uv[corner][axis] * metric);
        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        *width = high - low;
    }
    (0..2).any(|axis| spread[axis] <= ISO_LINE_RATIO * spread[1 - axis])
}

fn finish(
    carrier: &Carrier<'_, '_>,
    mesh: Mesh,
    orientation: f64,
    coedges: Vec<CoedgeTrace>,
    deviation: f64,
    refinement_exhausted: bool,
) -> FaceMesh {
    let smallest = DEGENERATE_AREA_RATIO * carrier.size * carrier.size;
    let mut triangles = Vec::new();
    let mut accumulated: Vec<Vector3> = vec![Vector3::new(0.0, 0.0, 0.0); mesh.points.len()];
    for [a, b, c] in mesh.triangles.into_iter().map(crate::refine::Tri::corners) {
        let (pa, pb, pc) = (mesh.points[a], mesh.points[b], mesh.points[c]);
        let normal = cross(sub(pb, pa), sub(pc, pa));
        if length(normal) <= smallest || on_iso_line(&mesh.uv, &mesh.scales, [a, b, c]) {
            continue;
        }
        let triangle = if orientation > 0.0 {
            [a, b, c]
        } else {
            [a, c, b]
        };
        let facing = scaled(normal, orientation);
        for corner in [a, b, c] {
            let sum = accumulated[corner];
            accumulated[corner] =
                Vector3::new(sum.x + facing.x, sum.y + facing.y, sum.z + facing.z);
        }
        triangles.push(triangle);
    }
    let normals = mesh
        .normals
        .iter()
        .zip(&accumulated)
        .map(|(surface, sum)| {
            let fallback = unit(*sum).unwrap_or(Vector3::new(0.0, 0.0, 1.0));
            match *surface {
                Some(normal) => {
                    let oriented = scaled(normal, orientation);
                    if dot(oriented, fallback) < 0.0 && length(*sum) > 0.0 {
                        scaled(oriented, -1.0)
                    } else {
                        oriented
                    }
                }
                None => fallback,
            }
        })
        .collect();
    FaceMesh {
        positions: mesh.points,
        normals,
        triangles,
        coedges,
        deviation,
        refinement_exhausted,
    }
}

#[cfg(test)]
mod tests;
