// SPDX-License-Identifier: Apache-2.0
//! The outer loop of a face that declares several `FACE_OUTER_BOUND`.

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

/// The one loop of a planar face that encloses each other loop.
fn enclosing_loop(
    index: &ModelIndex<'_>,
    face: &Face,
    tolerance: f64,
    work: &WorkBudget,
) -> Option<LoopId> {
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
    for id in loops {
        let polygon = polygon(index, id, plane, tolerance)?;
        if !polygon.is_simple(work) {
            return None;
        }
        polygons.push((id, polygon));
    }
    let encloses = |outer: &Polygon, inner: &Polygon| {
        outer.area > inner.area
            && inner
                .points
                .iter()
                .all(|point| outer.contains(*point, work))
            && !sides(&outer.points).any(|(a, b)| {
                sides(&inner.points).any(|(c, d)| !work.charge() || intersect(a, b, c, d))
            })
    };
    let outer = polygons.iter().enumerate().find(|(position, (_, outer))| {
        let mut others = polygons.iter().enumerate();
        others.all(|(other, (_, inner))| other == *position || encloses(outer, inner))
    });
    outer.map(|(_, (id, _))| (*id).clone())
}

struct Polygon {
    points: Vec<[f64; 2]>,
    /// Twice the enclosed area.
    area: f64,
}

impl Polygon {
    fn new(points: Vec<[f64; 2]>) -> Self {
        let signed = sides(&points)
            .map(|([ax, ay], [bx, by])| ax * by - bx * ay)
            .sum::<f64>();
        Self {
            points,
            area: signed.abs(),
        }
    }

    fn is_simple(&self, work: &WorkBudget) -> bool {
        if !self.area.is_finite() || self.area <= 0.0 {
            return false;
        }
        let count = self.points.len();
        for (i, (a, b)) in sides(&self.points).enumerate() {
            if a == b {
                return false;
            }
            for (j, (c, d)) in sides(&self.points).enumerate().skip(i + 1) {
                if !work.charge() {
                    return false;
                }
                if j != i + 1 && (i != 0 || j != count - 1) && intersect(a, b, c, d) {
                    return false;
                }
            }
        }
        true
    }

    fn contains(&self, [x, y]: [f64; 2], work: &WorkBudget) -> bool {
        if !work.charge_by(self.points.len()) {
            return false;
        }
        let crossed = sides(&self.points).filter(|([ax, ay], [bx, by])| {
            (*ay > y) != (*by > y) && x < ax + (y - ay) / (by - ay) * (bx - ax)
        });
        crossed.count() % 2 == 1
    }
}

fn sides(points: &[[f64; 2]]) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
    let next = points.iter().cycle().skip(1);
    points.iter().copied().zip(next.copied())
}

fn intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let turn = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let opposite = |first: f64, second: f64| {
        !first.is_finite()
            || !second.is_finite()
            || first == 0.0
            || second == 0.0
            || first.is_sign_positive() != second.is_sign_positive()
    };
    opposite(turn(a, b, c), turn(a, b, d)) && opposite(turn(c, d, a), turn(c, d, b))
}

fn polygon(
    index: &ModelIndex<'_>,
    id: &LoopId,
    plane: &PlaneSurface,
    tolerance: f64,
) -> Option<Polygon> {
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
        points.push([uv.u, uv.v]);
    }
    (points.len() > 2).then(|| Polygon::new(points))
}
