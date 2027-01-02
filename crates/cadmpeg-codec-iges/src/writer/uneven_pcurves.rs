// SPDX-License-Identifier: Apache-2.0
//! Edges without the parameter curves that run at another pace than the edge.
//!
//! A parameter curve can have the shape of its edge and other points at the
//! same parameters: a spline that states an arc is up to 3 % of its radius
//! ahead of a circle. A reader that compares the two point by point fits such a
//! curve anew and changes the area of the face. On a plane, a cylinder, a cone,
//! a sphere or a torus the parameters follow from the edge, so a file does not
//! need to state them.
//!
//! A seam and an edge that runs around such a surface keep them, because they
//! tell the sides of the seam apart, and so does the face of a sheet, whose
//! boundary can be stated by them alone. A curve that ends at another place
//! than its edge is wrong and not uneven, so the checks of the writer see it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{
    decode::pcurve_uv, finite_or_refusal, model_curve_point_by_id, model_surface_point,
};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::scalar::interpolate;
use cadmpeg_ir::topology::owners::loops_from_faces;
use cadmpeg_ir::topology::{BodyKind, Coedge, Edge, PcurveUse};
use cadmpeg_ir::CadIr;
use cadmpeg_lower::use_intervals::finite_domain;

/// The widest distance in millimeters between an edge and its parameter curve
/// at one parameter.
// resource-cap: MAX_DISTANCE_MM = N
const MAX_DISTANCE_MM: f64 = 1e-6;
/// The widest distance in millimeters between their ends.
// resource-cap: MAX_END_DISTANCE_MM = N
const MAX_END_DISTANCE_MM: f64 = 1e-2;
/// The compared places, as parts of the edge, beside the knots of the
/// parameter curve.
const PLACES: [f64; 7] = [0.0, 0.13, 0.31, 0.5, 0.71, 0.89, 1.0];

struct Comparison<'a, 'c, 'ir> {
    ctx: &'a DecodeContext<'c>,
    index: &'a ModelIndex<'ir>,
    pcurves: BTreeMap<&'ir str, &'ir cadmpeg_ir::geometry::pcurve::Pcurve>,
}

impl Comparison<'_, '_, '_> {
    /// Whether the parameter curve of `pcurve_use` has the ends of `edge` and
    /// does not keep pace with it between them, in either direction. What
    /// cannot be compared stays as it is.
    fn is_uneven(
        &self,
        surface: &SurfaceGeometry,
        edge: &Edge,
        pcurve_use: &PcurveUse,
    ) -> Result<bool, ResourceLimit> {
        let admission = EvaluationAdmission::Write(self.ctx);
        let (Some(curve), Some(range), Some(pcurve)) = (
            edge.curve(),
            edge.param_range(),
            self.pcurves.get(pcurve_use.pcurve.as_str()),
        ) else {
            return Ok(false);
        };
        let [start, end] = range.get();
        // A curve without a stated range is used over its own domain, and one
        // without a domain has the parameters of the edge.
        let [first, last] = (pcurve.stated_range_of(pcurve_use))
            .or_else(|| finite_domain(&pcurve.geometry))
            .unwrap_or([start, end]);
        let mut ends = [true; 2];
        let mut paces = [true; 2];
        // A spline can leave its edge at a knot between two places. Each knot is
        // a place in both directions.
        let knots = (pcurve.geometry)
            .breaks_between(first.min(last), first.max(last))
            .map(|knot| (knot - first) / (last - first));
        for place in PLACES
            .into_iter()
            .chain(knots.flat_map(|share| [share, 1.0 - share]))
        {
            let Some(at) = interpolate(start, end, place) else {
                return Ok(false);
            };
            let point = model_curve_point_by_id(admission, self.index, curve, at.get());
            let Some(point) = finite_or_refusal(point)? else {
                return Ok(false);
            };
            let is_end = place <= 0.0 || place >= 1.0;
            for (way, place) in [place, 1.0 - place].into_iter().enumerate() {
                let Some(at) = interpolate(first, last, place) else {
                    return Ok(false);
                };
                let uv = pcurve_uv(admission, &pcurve.geometry, at.get());
                let Some(uv) = finite_or_refusal(uv)? else {
                    return Ok(false);
                };
                let uv = uv.get();
                let on = model_surface_point(admission, self.index, surface, uv.u, uv.v);
                let Some(on) = finite_or_refusal(on)? else {
                    return Ok(false);
                };
                let distance = on.get().distance(point.get());
                if is_end {
                    ends[way] &= distance <= MAX_END_DISTANCE_MM;
                } else {
                    paces[way] &= distance <= MAX_DISTANCE_MM;
                }
            }
        }
        Ok(ends.contains(&true) && !paces.contains(&true))
    }
}

const fn has_parameters_of_its_points(surface: &SolvedSurfaceGeometry) -> bool {
    matches!(
        surface,
        SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_)
    )
}

pub(super) fn without_uneven_pcurves<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<Cow<'ir, CadIr>, ResourceLimit> {
    let geometry = &ir.geometry;
    let index = ModelIndex::new_model_only(ir);
    let surfaces: BTreeMap<_, _> = geometry
        .surfaces
        .iter()
        .filter(|surface| (surface.geometry.solved()).is_some_and(has_parameters_of_its_points))
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let solids: BTreeSet<_> = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect();
    let regions: BTreeSet<_> = geometry
        .regions
        .iter()
        .filter(|region| solids.contains(&region.body))
        .map(|region| &region.id)
        .collect();
    let shells: BTreeSet<_> = geometry
        .shells
        .iter()
        .filter(|shell| regions.contains(&shell.region))
        .map(|shell| &shell.id)
        .collect();
    let faces: HashMap<_, _, FastBuildHasher> = geometry
        .faces
        .iter()
        .filter(|face| shells.contains(&face.shell))
        .filter_map(|face| Some((&face.id, (&face.id, *surfaces.get(&face.surface)?))))
        .collect();
    let loops = loops_from_faces(&faces, &geometry.loops);
    let lines: BTreeSet<_> = geometry
        .curves
        .iter()
        .filter(|curve| matches!(curve.geometry.solved(), Some(SolvedCurveGeometry::Line(_))))
        .map(|curve| &curve.id)
        .collect();
    let edges: BTreeMap<_, _> = geometry
        .edges
        .iter()
        .filter(|edge| edge.curve().is_some_and(|curve| !lines.contains(curve)))
        .map(|edge| (&edge.id, edge))
        .collect();
    let mut uses_on_face = BTreeMap::<_, u32>::new();
    let place = |coedge: &'ir Coedge| {
        let (face, surface) = *loops.get(&coedge.owner_loop)?;
        Some(((face, &coedge.edge), surface))
    };
    for (key, _) in geometry.coedges.iter().filter_map(place) {
        *uses_on_face.entry(key).or_default() += 1;
    }
    let comparison = Comparison {
        ctx,
        index: &index,
        pcurves: geometry
            .pcurves
            .iter()
            .map(|pcurve| (pcurve.id.as_str(), pcurve))
            .collect(),
    };
    let mut uneven = Vec::new();
    for (at, coedge) in geometry.coedges.iter().enumerate() {
        let (Some((key, surface)), Some(edge)) = (place(coedge), edges.get(&coedge.edge)) else {
            continue;
        };
        // Several parameter curves state the parts of one edge.
        let [pcurve_use] = coedge.pcurves.as_slice() else {
            continue;
        };
        let is_closed = (edge.ends.as_ref()).is_some_and(|ends| ends.start == ends.end);
        let is_plane = matches!(surface.solved(), Some(SolvedSurfaceGeometry::Plane(_)));
        if uses_on_face.get(&key) == Some(&1)
            && (is_plane || !is_closed)
            && comparison.is_uneven(surface, edge, pcurve_use)?
        {
            uneven.push(at);
        }
    }
    if uneven.is_empty() {
        return Ok(Cow::Borrowed(ir));
    }
    let mut ir = ir.clone();
    let geometry = &mut ir.geometry;
    let mut dropped = BTreeSet::new();
    for at in uneven {
        let uses = std::mem::take(&mut geometry.coedges[at].pcurves);
        dropped.extend(uses.into_iter().map(|pcurve_use| pcurve_use.pcurve));
    }
    for coedge in &geometry.coedges {
        for pcurve_use in &coedge.pcurves {
            dropped.remove(&pcurve_use.pcurve);
        }
    }
    geometry
        .pcurves
        .retain(|pcurve| !dropped.contains(&pcurve.id));
    Ok(Cow::Owned(ir))
}
