// SPDX-License-Identifier: Apache-2.0
//! Splines for the surfaces and the curves that a document states only by
//! their construction, for a target that has no form for a construction.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::approximation::Approximator;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::helix_nurbs::{helix_nurbs, helix_surface_nurbs};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::scalar::interpolate;
use cadmpeg_ir::scalar::UnitVector3;

/// `ir` with a fitted spline for each surface of a face and each curve of an
/// edge that has a construction and no solved form, or only a polyline of its
/// intersection. The carrier keeps its construction, and one that does not fit
/// stays as it is.
#[must_use]
pub fn solved<'ir>(ctx: &DecodeContext<'_>, ir: &'ir CadIr) -> Cow<'ir, CadIr> {
    solved_where(ctx, ir, |_| true)
}

/// [`solved`] for the surfaces that `is_wanted` accepts, and for each curve.
pub fn solved_where<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    is_wanted: impl Fn(&cadmpeg_ir::geometry::Surface) -> bool,
) -> Cow<'ir, CadIr> {
    let geometry = &ir.geometry;
    let faces: BTreeSet<_> = geometry
        .faces
        .iter()
        .map(|face| face.surface.as_str())
        .collect();
    let edges: BTreeSet<_> = geometry
        .edges
        .iter()
        .filter_map(|edge| Some(edge.curve()?.as_str()))
        .collect();
    let tolerance = ir.tolerances.linear;
    let surface_helices: BTreeMap<_, _> = geometry
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Helix { construction } => {
                Some((&procedural.id, construction))
            }
            _ => None,
        })
        .collect();
    let curve_helices: BTreeMap<_, _> = geometry
        .procedural_curves
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralCurveDefinition::Helix(helix) => Some((&procedural.id, helix)),
            _ => None,
        })
        .collect();
    let index = ModelIndex::new_model_only(ir);
    let mut fits = Approximator::new(ir, ctx);
    let mut surfaces = BTreeMap::new();
    for surface in &geometry.surfaces {
        let id = surface.id.as_str();
        if surface.geometry.solved().is_none() && faces.contains(id) && is_wanted(surface) {
            let helix = surface
                .geometry
                .procedural_construction()
                .and_then(|construction| surface_helices.get(construction))
                .and_then(|helix| helix_surface_nurbs(helix, tolerance).ok())
                .map(SolvedSurfaceGeometry::Nurbs);
            if let Some(fit) = helix
                .or_else(|| fits.surface(id))
                .or_else(|| extruded(ctx, ir, &index, surface))
            {
                surfaces.insert(id.to_owned(), fit);
            }
        }
    }
    let mut curves = BTreeMap::new();
    for curve in &geometry.curves {
        let id = curve.id.as_str();
        if !edges.contains(id) || curve.geometry.procedural_construction().is_none() {
            continue;
        }
        let fit = match curve.geometry.solved() {
            None => curve
                .geometry
                .procedural_construction()
                .and_then(|construction| curve_helices.get(construction))
                .and_then(|helix| helix_nurbs(helix, tolerance).ok())
                .map(|fit| SolvedCurveGeometry::Nurbs(fit.curve))
                .or_else(|| fits.exact_intersection(id))
                .or_else(|| fits.curve(id)),
            Some(SolvedCurveGeometry::Nurbs(nurbs)) if nurbs.degree() == 1 => {
                fits.exact_intersection(id)
            }
            Some(_) => None,
        };
        if let Some(fit) = fit {
            curves.insert(id.to_owned(), fit);
        }
    }
    if surfaces.is_empty() && curves.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut ir = ir.clone();
    let geometry = &mut ir.geometry;
    for surface in &mut geometry.surfaces {
        if let Some(fit) = surfaces.remove(surface.id.as_str()) {
            match &mut surface.geometry {
                SurfaceGeometry::Procedural { cache, .. } => *cache = Some(fit),
                SurfaceGeometry::Solved(solved) => *solved = fit,
            }
        }
    }
    for curve in &mut geometry.curves {
        if let Some(fit) = curves.remove(curve.id.as_str()) {
            match &mut curve.geometry {
                CurveGeometry::Procedural { cache, .. } => *cache = Some(fit),
                CurveGeometry::Solved(solved) => *solved = fit,
            }
        }
    }
    Cow::Owned(ir)
}

/// How far the spline of a sweep reaches past the edges of its faces, as a part
/// of the length that they span.
const SWEEP_MARGIN: f64 = 0.01;

/// The exact spline of a surface that sweeps a spline along a straight line, as
/// far as the edges of its faces need it.
fn extruded(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    index: &ModelIndex<'_>,
    surface: &Surface,
) -> Option<SolvedSurfaceGeometry> {
    const SAMPLES: u32 = 16;
    let construction = surface.geometry.procedural_construction()?;
    let procedural = (ir.geometry.procedural_surfaces.iter())
        .find(|procedural| procedural.id == *construction)?;
    let ProceduralSurfaceDefinition::LinearSweep(sweep) = procedural.definition() else {
        return None;
    };
    let directrix = index.curves(sweep.directrix().as_str(), StandardIndex)?;
    let Some(SolvedCurveGeometry::Nurbs(directrix)) = directrix.geometry.solved() else {
        return None;
    };
    let faces: BTreeSet<_> = (ir.geometry.faces.iter())
        .filter(|face| face.surface == surface.id)
        .map(|face| &face.id)
        .collect();
    let loops: BTreeSet<_> = (ir.geometry.loops.iter())
        .filter(|loop_| faces.contains(&loop_.face))
        .map(|loop_| &loop_.id)
        .collect();
    let mut points = Vec::new();
    for coedge in &ir.geometry.coedges {
        if !loops.contains(&coedge.owner_loop) {
            continue;
        }
        let edge = index.edges(coedge.edge.as_str(), StandardIndex)?;
        for vertex in edge.vertices() {
            points.push(index.vertex_position(vertex.as_str())?.0);
        }
        // An edge without a range is a line between its vertices.
        let Some(range) = edge.param_range() else {
            continue;
        };
        let [start, end] = range.get();
        for sample in 0..=SAMPLES {
            let at = interpolate(start, end, f64::from(sample) / f64::from(SAMPLES))?;
            let admission = EvaluationAdmission::Write(ctx);
            let point = cadmpeg_ir::eval::model_curve_point_by_id(
                admission,
                index,
                edge.curve()?,
                at.get(),
            );
            match finite_or_refusal(point) {
                Ok(point) => points.push(point?.get()),
                Err(_limit) => return None,
            }
        }
    }
    let direction = sweep.direction().get();
    let length = sweep.direction().norm();
    let [low, high] = directrix.sweep_window(UnitVector3::normalized(direction)?, &points)?;
    let margin = (high - low) * SWEEP_MARGIN;
    let range = [(low - margin) / length, (high + margin) / length];
    NurbsSurface::extruded(directrix, direction, range)
        .ok()
        .map(SolvedSurfaceGeometry::Nurbs)
}

#[cfg(test)]
mod tests;
