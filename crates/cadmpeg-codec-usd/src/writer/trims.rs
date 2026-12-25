// SPDX-License-Identifier: Apache-2.0
//! The trim curves of a face written as a `NurbsPatch` prim (spec §14.1).

use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::topology::{Face, FaceBoundary, LoopBoundary, PcurveUse, Sense};

use super::records::{pcurve_nurbs, use_range};
use super::text::{real, tuple};
use super::Writer;
use crate::brep::nurbs::Nurbs;
use crate::brep::patch::{reversed_loop, winding};

/// The parameter-space curve of a pcurve use, in the direction of its coedge.
fn use_curve(
    index: &ModelIndex<'_>,
    use_: &PcurveUse,
    sense: Sense,
    edge_range: Option<[f64; 2]>,
) -> Option<Nurbs<2>> {
    let pcurve = index.pcurves(use_.pcurve.as_str(), StandardIndex)?;
    let range = use_range(use_, pcurve, sense, edge_range);
    pcurve_nurbs(&pcurve.geometry, range)
}

/// The loops of `face` as closed chains of parameter-space curves, the
/// outer loop first: counterclockwise when outer and clockwise when
/// inner. `None` when the face does not classify its loops, or when a
/// coedge or pole has no parameter-space curve.
pub(super) fn trim_loops_of(index: &ModelIndex<'_>, face: &Face) -> Option<Vec<Vec<Nurbs<2>>>> {
    let boundary = face.loops.boundary()?;
    if matches!(boundary, FaceBoundary::Unspecified(_)) {
        return None;
    }
    let mut loops = Vec::new();
    for (position, loop_id) in boundary.iter().enumerate() {
        let loop_ = index.loops(loop_id.as_str(), StandardIndex)?;
        let LoopBoundary::Ring(ring) = &loop_.boundary else {
            return None;
        };
        let mut curves = Vec::new();
        for coedge_id in ring.coedges() {
            let coedge = index.coedges(coedge_id.as_str(), StandardIndex)?;
            let edge = index.edges(coedge.edge.as_str(), StandardIndex)?;
            let edge_range = edge
                .carrier
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get);
            curves.push(use_curve(
                index,
                coedge.pcurves.first()?,
                coedge.sense,
                edge_range,
            )?);
            for pole in ring
                .vertex_uses()
                .iter()
                .filter(|pole| pole.after == *coedge_id)
            {
                curves.push(use_curve(
                    index,
                    pole.pcurves.first()?,
                    Sense::Forward,
                    None,
                )?);
            }
        }
        let counterclockwise = winding(&curves) > 0.0;
        if counterclockwise != (position == 0) {
            curves = reversed_loop(&curves)?;
        }
        loops.push(curves);
    }
    (!loops.is_empty()).then_some(loops)
}

impl Writer<'_, '_> {
    /// The loops of `face` as closed chains of parameter-space curves, the
    /// outer loop first: counterclockwise when outer and clockwise when
    /// inner. `None` when the face does not classify its loops, or when a
    /// coedge or pole has no parameter-space curve.
    pub(super) fn trim_loops(&self, face: &Face) -> Option<Vec<Vec<Nurbs<2>>>> {
        trim_loops_of(&self.index, face)
    }

    /// Writes `loops` as the trim-curve attributes of a `NurbsPatch` prim.
    pub(super) fn trim_attributes(&mut self, loops: &[Vec<Nurbs<2>>]) {
        let mut counts = Vec::new();
        let mut orders = Vec::new();
        let mut vertex_counts = Vec::new();
        let mut knots = Vec::new();
        let mut ranges = Vec::new();
        let mut points = Vec::new();
        for curves in loops {
            counts.push(curves.len().to_string());
            for curve in curves {
                orders.push((curve.degree + 1).to_string());
                vertex_counts.push(curve.points.len().to_string());
                knots.extend(curve.knots.iter().map(|knot| real(*knot)));
                let [low, high] = curve.domain().unwrap_or_default();
                ranges.push(tuple(&[low, high]));
                points.extend(
                    curve
                        .points
                        .iter()
                        .zip(&curve.weights)
                        .map(|([u, v], weight)| tuple(&[u * weight, v * weight, *weight])),
                );
            }
        }
        self.out.array("int[] trimCurve:counts", &counts, "");
        self.out.array("int[] trimCurve:orders", &orders, "");
        self.out
            .array("int[] trimCurve:vertexCounts", &vertex_counts, "");
        self.out.array("double[] trimCurve:knots", &knots, "");
        self.out.array("double2[] trimCurve:ranges", &ranges, "");
        self.out.array("double3[] trimCurve:points", &points, "");
    }
}
