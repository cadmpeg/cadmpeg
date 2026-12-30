// SPDX-License-Identifier: Apache-2.0
//! The outer loop of a face that declares several `FACE_OUTER_BOUND`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::LoopId;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};
use cadmpeg_ir::SourceProvenance;

use super::{face_attributes, TopologyData};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};
use crate::reader::RecordExt;

const CLASSIFICATION_WORK: usize = 1 << 20;

/// How many of `bounds` are a `FACE_OUTER_BOUND`.
pub(super) fn count<'a>(bounds: impl IntoIterator<Item = &'a u64>, exchange: &Exchange) -> usize {
    let outer = bounds.into_iter().filter(|bound| {
        let record = exchange.records().get(**bound);
        record.is_some_and(|record| record.partial("FACE_OUTER_BOUND").is_some())
    });
    outer.count()
}

/// Classifies the loops of each planar face with several outer bounds where
/// one loop encloses the others, and reports every face with several.
pub(in crate::reader) fn settle(
    exchange: &Exchange,
    topology: &TopologyData,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let mut several = Vec::new();
    for (&face_step, faces) in &topology.faces_by_source {
        let Some(record) = exchange.records().get(face_step) else {
            continue;
        };
        let Some(info) = face_attributes(face_step, record, exchange, &mut BTreeSet::new(), ctx)?
        else {
            continue;
        };
        let declared = count(&info.bounds, exchange);
        if declared > 1 {
            several.push((face_step, record, declared, faces));
        }
    }
    if several.is_empty() {
        return Ok(());
    }
    let mut classified = BTreeMap::new();
    let work = WorkBudget::new(CLASSIFICATION_WORK);
    {
        let index = ModelIndex::new_model_only(ir);
        for (face_step, record, declared, faces) in several {
            let mut unsettled = false;
            for id in faces.iter() {
                let face = index.faces(id.as_str(), StandardIndex);
                let outer = face.and_then(|face| {
                    enclosing_loop(&index, face, ir.tolerances.linear.get(), &work)
                });
                match outer {
                    Some(outer) => {
                        classified.insert(id.clone(), outer);
                    }
                    None => unsettled = true,
                }
            }
            losses.push(note(face_step, record, declared, unsettled));
        }
    }
    for face in &mut ir.geometry.faces {
        if let Some(outer) = classified.remove(&face.id) {
            let inner = face.loops.stated().filter(|id| **id != outer);
            let inner = inner.cloned().collect();
            face.loops = FaceLoops::classified(outer, inner);
        }
    }
    Ok(())
}

fn note(face_step: u64, record: &RawRecord, declared: usize, unsettled: bool) -> LossNote {
    let reading = if unsettled {
        "keeping all bound loops in source order without outer/inner classification"
    } else {
        "the loop that encloses the others in the plane of the face is the outer loop"
    };
    let note = StepLossCode::FaceMultipleOuterBounds.note(format!(
        "face #{face_step} declares {declared} FACE_OUTER_BOUND loops; {reading}"
    ));
    note.with_provenance(
        SourceProvenance::root(
            crate::dialect::registry_ids::FORMAT,
            u64_from_index(record.span.start),
        )
        .with_tag("face"),
    )
}

/// The one loop of a planar face that encloses each other loop with no hole
/// nested inside another hole.
fn enclosing_loop(
    index: &ModelIndex<'_>,
    face: &Face,
    tolerance: f64,
    work: &WorkBudget,
) -> Option<LoopId> {
    use cadmpeg_ir::numeric::planar::{
        holes_nest_once, polygon_area_twice, polygon_boundaries_intersect,
    };

    let FaceLoops::Unspecified { loops } = &face.loops else {
        return None;
    };
    let surface = index.surfaces(face.surface.as_str(), StandardIndex);
    let Some(SolvedSurfaceGeometry::Plane(plane)) =
        surface.and_then(|surface| surface.geometry.solved())
    else {
        return None;
    };
    let mut polygons = Vec::new();
    let mut areas = Vec::new();
    for id in loops {
        let points = polygon(index, id, plane, tolerance)?;
        let area = polygon_area_twice(&points)?.get().abs();
        let len = points.len();
        let has_repeated = (0..len).any(|i| {
            let Some(next) = i.checked_add(1).and_then(|n| n.checked_rem(len)) else {
                return true;
            };
            points.get(i) == points.get(next)
        });
        if !area.is_finite()
            || area <= 0.0
            || has_repeated
            || !work.charge_by(len.checked_mul(len)?)
        {
            return None;
        }
        if polygon_boundaries_intersect(&points, &points, 0.0, true) {
            return None;
        }
        areas.push(area);
        polygons.push(points);
    }
    let outer = areas
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
        .map(|(position, _)| position)?;
    let mut pair_work = 0_usize;
    for (i, p) in polygons.iter().enumerate() {
        let Some(rest) = i.checked_add(1).and_then(|start| polygons.get(start..)) else {
            break;
        };
        for q in rest {
            pair_work = pair_work.checked_add(p.len().checked_mul(q.len())?)?;
        }
    }
    if !work.charge_by(pair_work) {
        return None;
    }
    holes_nest_once(&polygons, outer, 0.0).then(|| loops[outer].clone())
}

fn polygon(
    index: &ModelIndex<'_>,
    id: &LoopId,
    plane: &PlaneSurface,
    tolerance: f64,
) -> Option<Vec<cadmpeg_ir::math::Point2>> {
    let boundary = index.loops(id.as_str(), StandardIndex)?;
    let mut points = Vec::new();
    for coedge in boundary.coedges() {
        let coedge = index.coedges(coedge.as_str(), StandardIndex)?;
        let edge = index.edges(coedge.edge.as_str(), StandardIndex)?;
        let forward = coedge.sense == Sense::Forward;
        let geometry = edge
            .curve()
            .and_then(|curve| index.curves(curve.as_str(), StandardIndex))
            .and_then(|curve| curve.geometry.solved());
        let straight = matches!(geometry, Some(SolvedCurveGeometry::Line(_)));
        if edge.curve().is_some() && !straight {
            return None;
        }
        let start = if forward { edge.start() } else { edge.end() };
        let point = start
            .and_then(|vertex| index.vertices(vertex.as_str(), StandardIndex))
            .and_then(|vertex| index.points(vertex.point.as_str(), StandardIndex))?;
        let (uv, height) = plane.project(point.position().get());
        if !height.is_finite() || height.abs() > tolerance {
            return None;
        }
        points.push(uv);
    }
    (points.len() > 2).then_some(points)
}
