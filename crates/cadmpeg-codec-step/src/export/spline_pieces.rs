// SPDX-License-Identifier: Apache-2.0
//! Splines whose pieces do not meet. No STEP record states such a spline, but
//! one states each of its pieces, so an edge, a face, or a parameter-space
//! curve use that lies on one piece takes that piece as its carrier, over the
//! same parameters. What passes from one piece to the next keeps the spline,
//! and the writer reports it.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission::Write;
use cadmpeg_ir::eval::{decode, finite_or_refusal, nurbs_surface_parameter_and_point_near_point};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PcurveId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Coedge, Edge, EdgeCarrier, Face, Loop, PcurveUse};
use cadmpeg_ir::units::{binding_allowance, FinitePoint3};
use cadmpeg_ir::CadIr;
use cadmpeg_lower::point_uses::span_samples;

use super::face_emit::support_of;
use super::{states_construction, will_emit_procedural_curve, FastMap};
use crate::geometry::{curve_pieces, pcurve_pieces, surface_pieces};

const PARAMETER_ROUNDING: f64 = 1.0e-12;

/// The one of `pieces` that holds `range`.
fn holding(pieces: &[[f64; 2]], [from, to]: [f64; 2]) -> Option<usize> {
    let (low, high) = (from.min(to), from.max(to));
    pieces.iter().position(|[start, end]| {
        let slack = PARAMETER_ROUNDING * start.abs().max(end.abs()).max(1.0);
        start - slack <= low && high <= end + slack
    })
}

fn by_id<'a, T>(records: &'a [T], id: impl Fn(&'a T) -> &'a str) -> FastMap<&'a str, &'a T> {
    records.iter().map(|record| (id(record), record)).collect()
}

/// The parameters of the pieces in one direction.
type Pieces = Vec<[f64; 2]>;

struct Broken<'a> {
    curves: FastMap<&'a str, (&'a Curve, Pieces)>,
    pcurves: FastMap<&'a str, (&'a Pcurve, Pieces)>,
    surfaces: FastMap<&'a str, (&'a NurbsSurface, [Pieces; 2])>,
}

impl<'a> Broken<'a> {
    fn of(geometry: &'a Topology) -> Self {
        let curves = geometry.curves.iter().filter_map(|curve| {
            let Some(SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry.solved() else {
                return None;
            };
            Some((curve.id.as_str(), (curve, curve_pieces(nurbs)?)))
        });
        let pcurves = geometry.pcurves.iter().filter_map(|pcurve| {
            let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
                return None;
            };
            Some((pcurve.id.as_str(), (pcurve, pcurve_pieces(nurbs)?)))
        });
        let surfaces = geometry.surfaces.iter().filter_map(|surface| {
            let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface.geometry.solved() else {
                return None;
            };
            Some((surface.id.as_str(), (nurbs, surface_pieces(nurbs)?)))
        });
        Self {
            curves: curves.collect(),
            pcurves: pcurves.collect(),
            surfaces: surfaces.collect(),
        }
    }
}

/// `ir` with each use of one piece of a broken spline on a carrier of its own.
pub(crate) fn uses_on_pieces<'ir>(
    ctx: &DecodeContext<'_>,
    ir: Cow<'ir, CadIr>,
) -> Result<Cow<'ir, CadIr>, ResourceLimit> {
    let broken = Broken::of(&ir.geometry);
    if broken.curves.is_empty() && broken.pcurves.is_empty() && broken.surfaces.is_empty() {
        return Ok(ir);
    }
    let edges = edge_pieces(&ir.geometry, &broken);
    let uses = pcurve_use_pieces(&ir.geometry, &broken);
    let faces = if broken.surfaces.is_empty() {
        Vec::new()
    } else {
        Boundaries::new(ctx, &ir, &broken).face_pieces()?
    };
    if edges.is_empty() && uses.is_empty() && faces.is_empty() {
        return Ok(ir);
    }
    let mut curves = BTreeMap::new();
    let mut pcurves = BTreeMap::new();
    let mut surfaces = BTreeMap::new();
    let mut edge_carriers = Vec::new();
    for (edge, curve, piece) in edges {
        if let Some(id) = piece_of_curve(&broken, &mut curves, curve, piece) {
            edge_carriers.push((edge, id));
        }
    }
    let mut use_carriers = Vec::new();
    for (coedge, use_, pcurve, piece) in uses {
        if let Some(id) = piece_of_pcurve(&broken, &mut pcurves, pcurve, piece) {
            use_carriers.push((coedge, use_, id));
        }
    }
    let mut face_carriers = Vec::new();
    for (face, surface, patch) in faces {
        if let Some(id) = patch_of_surface(&broken, &mut surfaces, surface, patch) {
            face_carriers.push((face, id));
        }
    }
    let curves: Vec<_> = curves.into_values().collect();
    let pcurves: Vec<_> = pcurves.into_values().collect();
    let surfaces: Vec<_> = surfaces.into_values().collect();
    let mut result = ir.into_owned();
    let geometry = &mut result.geometry;
    for (edge, id) in edge_carriers {
        let carrier = &mut geometry.edges[edge].carrier;
        if let EdgeCarrier::Bounded(curve, _) = carrier {
            *curve = id;
        }
    }
    for (coedge, use_, id) in use_carriers {
        geometry.coedges[coedge].pcurves[use_].pcurve = id;
    }
    for (face, id) in face_carriers {
        geometry.faces[face].surface = id;
    }
    geometry.curves.extend(curves);
    geometry.pcurves.extend(pcurves);
    geometry.surfaces.extend(surfaces);
    Ok(Cow::Owned(result))
}

/// The slot of a face, the broken spline under it, and the patch it lies on.
type FacePatch<'a> = (usize, &'a str, [usize; 2]);

type Made<'a, P, T> = BTreeMap<(&'a str, P), T>;

fn piece_of_curve<'a>(
    broken: &Broken<'a>,
    made: &mut Made<'a, usize, Curve>,
    id: &'a str,
    piece: usize,
) -> Option<CurveId> {
    if let Some(curve) = made.get(&(id, piece)) {
        return Some(curve.id.clone());
    }
    let (curve, pieces) = broken.curves.get(id)?;
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry.solved() else {
        return None;
    };
    let part = nurbs.restricted(pieces[piece], PARAMETER_ROUNDING).ok()?;
    let new = CurveId::mint(format!("{id}:piece.{piece}")).ok()?;
    let curve = Curve {
        id: new.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(part)),
        parameter_range: None,
        source_object: curve.source_object.clone(),
    };
    made.insert((id, piece), curve);
    Some(new)
}

fn piece_of_pcurve<'a>(
    broken: &Broken<'a>,
    made: &mut Made<'a, usize, Pcurve>,
    id: &'a str,
    piece: usize,
) -> Option<PcurveId> {
    if let Some(pcurve) = made.get(&(id, piece)) {
        return Some(pcurve.id.clone());
    }
    let (pcurve, pieces) = broken.pcurves.get(id)?;
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        return None;
    };
    let nurbs = nurbs.restricted(pieces[piece], PARAMETER_ROUNDING).ok()?;
    let new = PcurveId::mint(format!("{id}:piece.{piece}")).ok()?;
    let pcurve = Pcurve {
        id: new.clone(),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: pcurve.metadata.clone(),
    };
    made.insert((id, piece), pcurve);
    Some(new)
}

fn patch_of_surface<'a>(
    broken: &Broken<'a>,
    made: &mut Made<'a, [usize; 2], Surface>,
    id: &'a str,
    patch: [usize; 2],
) -> Option<SurfaceId> {
    if let Some(surface) = made.get(&(id, patch)) {
        return Some(surface.id.clone());
    }
    let (nurbs, pieces) = broken.surfaces.get(id)?;
    let [u, v] = patch;
    let new = SurfaceId::mint(format!("{id}:piece.{u}.{v}")).ok()?;
    let part = restricted_to(nurbs, pieces, patch)?;
    let surface = Surface {
        id: new.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(part)),
        source_object: None,
    };
    made.insert((id, patch), surface);
    Some(new)
}

/// The part of `nurbs` over one patch. A direction in one piece keeps its knots.
fn restricted_to(
    nurbs: &NurbsSurface,
    [us, vs]: &[Vec<[f64; 2]>; 2],
    [u, v]: [usize; 2],
) -> Option<NurbsSurface> {
    let range = |pieces: &[[f64; 2]], piece: usize| (pieces.len() > 1).then(|| pieces[piece]);
    nurbs
        .restricted(range(us, u), range(vs, v), PARAMETER_ROUNDING)
        .ok()
}

fn edge_pieces<'a>(geometry: &'a Topology, broken: &Broken<'a>) -> Vec<(usize, &'a str, usize)> {
    if broken.curves.is_empty() {
        return Vec::new();
    }
    let constructions = by_id(&geometry.procedural_curves, |curve| curve.id.as_str());
    let is_stated = |curve: &Curve| {
        let CurveGeometry::Procedural { construction, .. } = &curve.geometry else {
            return false;
        };
        let construction = constructions.get(construction.as_str()).copied();
        construction
            .map(ProceduralCurve::definition)
            .is_some_and(|definition| {
                let source = match definition {
                    ProceduralCurveDefinition::Subset(subset) => subset.source(),
                    ProceduralCurveDefinition::SpatialOffset(offset) => offset.source(),
                    ProceduralCurveDefinition::Replica { source, .. } => source,
                    _ => return false,
                };
                will_emit_procedural_curve(definition)
                    && !broken.curves.contains_key(source.as_str())
            })
    };
    let edges = geometry.edges.iter().enumerate();
    edges
        .filter_map(|(slot, edge)| {
            let id = edge.curve()?.as_str();
            let (curve, pieces) = broken.curves.get(id)?;
            let piece = holding(pieces, edge.param_range()?.get())?;
            (!is_stated(curve)).then_some((slot, id, piece))
        })
        .collect()
}

fn pcurve_use_pieces<'a>(
    geometry: &'a Topology,
    broken: &Broken<'a>,
) -> Vec<(usize, usize, &'a str, usize)> {
    let mut found = Vec::new();
    for (slot, coedge) in geometry.coedges.iter().enumerate() {
        for (at, use_) in coedge.pcurves.iter().enumerate() {
            let id = use_.pcurve.as_str();
            let piece = broken
                .pcurves
                .get(id)
                .and_then(|(pcurve, pieces)| holding(pieces, pcurve.range_of(use_)?));
            found.extend(piece.map(|piece| (slot, at, id, piece)));
        }
    }
    found
}

/// The boundaries of the faces on broken surfaces.
struct Boundaries<'a, 'c> {
    ctx: &'c DecodeContext<'c>,
    ir: &'a CadIr,
    broken: &'c Broken<'a>,
    constructions: FastMap<&'a str, &'a ProceduralSurface>,
    loops: FastMap<&'a str, &'a Loop>,
    coedges: FastMap<&'a str, &'a Coedge>,
    edges: FastMap<&'a str, &'a Edge>,
    curves: FastMap<&'a str, &'a Curve>,
    pcurves: FastMap<&'a str, &'a Pcurve>,
    points: FastMap<&'a str, Point3>,
}

impl<'a, 'c> Boundaries<'a, 'c> {
    fn new(ctx: &'c DecodeContext<'c>, ir: &'a CadIr, broken: &'c Broken<'a>) -> Self {
        let geometry = &ir.geometry;
        let constructions = by_id(&geometry.procedural_surfaces, |surface| surface.id.as_str());
        let points = by_id(&geometry.points, |point| point.id.as_str());
        Self {
            ctx,
            ir,
            broken,
            constructions: (geometry.surfaces.iter())
                .filter_map(|surface| {
                    let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
                        return None;
                    };
                    let construction = constructions.get(construction.as_str()).copied()?;
                    Some((surface.id.as_str(), construction))
                })
                .collect(),
            loops: by_id(&geometry.loops, |loop_| loop_.id.as_str()),
            coedges: by_id(&geometry.coedges, |coedge| coedge.id.as_str()),
            edges: by_id(&geometry.edges, |edge| edge.id.as_str()),
            curves: by_id(&geometry.curves, |curve| curve.id.as_str()),
            pcurves: by_id(&geometry.pcurves, |pcurve| pcurve.id.as_str()),
            points: (geometry.vertices.iter())
                .filter_map(|vertex| {
                    let point = points.get(vertex.point.as_str())?;
                    Some((vertex.id.as_str(), point.position().get()))
                })
                .collect(),
        }
    }

    fn face_pieces(&self) -> Result<Vec<FacePatch<'a>>, ResourceLimit> {
        let mut found = Vec::new();
        for (slot, face) in self.ir.geometry.faces.iter().enumerate() {
            let Some(surface) = self.broken_basis(face.surface.as_str()) else {
                continue;
            };
            if let Some(patch) = self.patch_of(face, surface)? {
                found.push((slot, surface, patch));
            }
        }
        Ok(found)
    }

    /// The broken spline, over the parameters of `surface`, that the writer
    /// needs to write it.
    fn broken_basis(&self, surface: &'a str) -> Option<&'a str> {
        let own = || {
            let (id, _) = self.broken.surfaces.get_key_value(surface)?;
            Some(*id)
        };
        let mut part = true;
        let mut support = surface;
        for _ in 0..self.constructions.len() {
            let construction = self.constructions.get(support).copied();
            let definition = construction.map(ProceduralSurface::definition);
            let Some((definition, next)) =
                definition.and_then(|definition| Some((definition, support_of(definition)?)))
            else {
                break;
            };
            part &= matches!(definition, ProceduralSurfaceDefinition::Subset(_));
            support = next.as_str();
            if self.broken.surfaces.contains_key(support) {
                return if part { Some(support) } else { own() };
            }
        }
        let is_stated = self.constructions.get(surface).is_some_and(|construction| {
            states_construction(None, construction.definition(), &self.constructions)
        });
        if is_stated {
            None
        } else {
            own()
        }
    }

    /// The patch of `surface` that `face` lies on, from the parameter-space
    /// curves of its boundary, or else from the points of its edges.
    fn patch_of(&self, face: &Face, surface: &str) -> Result<Option<[usize; 2]>, ResourceLimit> {
        let Some((nurbs, pieces)) = self.broken.surfaces.get(surface) else {
            return Ok(None);
        };
        let loops = face.loops.boundary().into_iter().flatten();
        let loops = loops
            .filter_map(|id| self.loops.get(id.as_str()).copied())
            .collect::<Vec<_>>();
        let coedges = loops
            .iter()
            .flat_map(|loop_| loop_.coedges())
            .filter_map(|id| self.coedges.get(id.as_str()).copied())
            .collect::<Vec<_>>();
        let vertex_uses = loops.iter().flat_map(|loop_| loop_.vertex_pcurves());
        if let Some([us, vs]) = self.parameter_box(&coedges, vertex_uses)? {
            let [u_pieces, v_pieces] = pieces;
            if let (Some(u), Some(v)) = (holding(u_pieces, us), holding(v_pieces, vs)) {
                return Ok(Some([u, v]));
            }
        }
        let edges = coedges
            .iter()
            .filter_map(|coedge| self.edges.get(coedge.edge.as_str()).copied())
            .collect::<Vec<_>>();
        let points = self.boundary_points(&edges)?;
        if points.is_empty() {
            return Ok(None);
        }
        let stated = edges.iter().filter_map(|edge| edge.tolerance);
        let stated = stated.chain(face.tolerance).map(PositiveLength::get);
        let allowance = binding_allowance(self.ir.tolerances.linear, &[stated.reduce(f64::max)]);
        for u in 0..pieces[0].len() {
            for v in 0..pieces[1].len() {
                let Some(patch) = restricted_to(nurbs, pieces, [u, v]) else {
                    continue;
                };
                if self.holds_points(&patch, &points, allowance)? {
                    return Ok(Some([u, v]));
                }
            }
        }
        Ok(None)
    }

    /// The parameters that the boundary runs over. `None` where a part of the
    /// boundary has no parameter-space curve.
    fn parameter_box<'u>(
        &self,
        coedges: &[&'u Coedge],
        vertex_uses: impl Iterator<Item = &'u PcurveUse>,
    ) -> Result<Option<[[f64; 2]; 2]>, ResourceLimit> {
        if coedges.is_empty() || coedges.iter().any(|coedge| coedge.pcurves.is_empty()) {
            return Ok(None);
        }
        let mut found = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        let uses = coedges.iter().flat_map(|coedge| &coedge.pcurves);
        for use_ in uses.chain(vertex_uses) {
            let pcurve = self.pcurves.get(use_.pcurve.as_str());
            let range = pcurve.and_then(|pcurve| pcurve.range_of(use_));
            let Some((pcurve, [from, to])) = pcurve.zip(range) else {
                return Ok(None);
            };
            let knots: &[f64] = match &pcurve.geometry {
                PcurveGeometry::Nurbs { nurbs } => nurbs.knots(),
                _ => &[],
            };
            for at in span_samples([from.min(to), from.max(to)], knots) {
                let uv = decode::pcurve_uv(Write(self.ctx), &pcurve.geometry, at);
                let Some(uv) = finite_or_refusal(uv)? else {
                    return Ok(None);
                };
                for ([low, high], value) in found.iter_mut().zip([uv.get().u, uv.get().v]) {
                    *low = low.min(value);
                    *high = high.max(value);
                }
            }
        }
        Ok(Some(found))
    }

    /// Points of `edges`: the vertices, and samples of the curves.
    fn boundary_points(&self, edges: &[&Edge]) -> Result<Vec<Point3>, ResourceLimit> {
        const PARTS: [f64; 3] = [0.25, 0.5, 0.75];
        let mut points = Vec::new();
        for edge in edges {
            let vertices = edge.vertices();
            points.extend(vertices.filter_map(|id| self.points.get(id.as_str()).copied()));
            let curve = edge.curve().and_then(|id| self.curves.get(id.as_str()));
            let Some((curve, range)) = curve.zip(edge.param_range()) else {
                continue;
            };
            let [from, to] = range.get();
            for part in PARTS {
                let at = part.mul_add(to - from, from);
                let point = decode::curve_point(Write(self.ctx), &curve.geometry, at);
                points.extend(finite_or_refusal(point)?.map(FinitePoint3::get));
            }
        }
        Ok(points)
    }

    fn holds_points(
        &self,
        patch: &NurbsSurface,
        points: &[Point3],
        allowance: f64,
    ) -> Result<bool, ResourceLimit> {
        for &point in points {
            let foot =
                nurbs_surface_parameter_and_point_near_point(Write(self.ctx), patch, point, None)?;
            if foot.is_none_or(|(_, foot)| foot.get().distance(point) > allowance) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
