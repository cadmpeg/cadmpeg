// SPDX-License-Identifier: Apache-2.0
//! The face that carries the first stored value of a two-value chamfer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::CadIr;

use crate::container::ContainerScan;
use crate::decode::analytic::planes::reconciled_model_plane;
use crate::decode::operation::{Edges, Faces};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::contours::ReplacedEdges;
use crate::feature::dimensions::ChamferDimensionSize;
use crate::plane::PlaneEquation;
use crate::vecmath::{add, cross, dot, normalize, scale, sub};

use super::super::names::FEATURE;

/// Relative for lengths, in radians for angles. A shorter setback is none.
const EPS_CHAMFER_AGREEMENT: f64 = 1.0e-6;
const EPS_CHAMFER_DIRECTION: f64 = 1.0e-9;

#[derive(Debug, PartialEq)]
pub(super) enum ReferenceSide {
    Faces(Faces),
    Unread,
    /// The finished planes measure every edge and none has the stored values.
    Contradicted,
}

struct Setbacks {
    first: f64,
    second: f64,
    /// Between the first face and the chamfer face, in radians.
    angle: f64,
}

/// None where the chamfer plane does not run along the edge between the two
/// planes, or passes through it: the chamfer does not cut that edge.
fn setbacks(
    chamfer: PlaneEquation,
    first: PlaneEquation,
    second: PlaneEquation,
) -> Option<Setbacks> {
    let cut = normalize(chamfer.normal)?;
    let sides = [normalize(first.normal)?, normalize(second.normal)?];
    let across = cross(sides[0], sides[1]);
    let sine_squared = dot(across, across);
    (sine_squared > EPS_CHAMFER_DIRECTION).then_some(())?;
    let edge = normalize(across)?;
    (dot(edge, cut).abs() <= EPS_CHAMFER_DIRECTION).then_some(())?;
    let cosine = dot(sides[0], sides[1]);
    let heights = [dot(sides[0], first.origin), dot(sides[1], second.origin)];
    let corner = add(
        scale(sides[0], (heights[0] - cosine * heights[1]) / sine_squared),
        scale(sides[1], (heights[1] - cosine * heights[0]) / sine_squared),
    );
    let depth = dot(cut, sub(chamfer.origin, corner));
    let reach = |side: [f64; 3]| {
        let along = cross(edge, side);
        let slope = dot(cut, along);
        (slope.abs() > EPS_CHAMFER_DIRECTION).then(|| scale(along, depth / slope))
    };
    let [start, end] = [reach(sides[0])?, reach(sides[1])?];
    let length = |vector: [f64; 3]| dot(vector, vector).sqrt();
    let [first, second] = [length(start), length(end)];
    (first > EPS_CHAMFER_AGREEMENT && second > EPS_CHAMFER_AGREEMENT).then_some(())?;
    let back = scale(start, -1.0);
    let chord = sub(end, start);
    Some(Setbacks {
        first,
        second,
        angle: length(cross(back, chord)).atan2(dot(back, chord)),
    })
}

fn states(size: ChamferDimensionSize, measured: &Setbacks) -> bool {
    let near = |stored: f64, value: f64| (stored - value).abs() <= EPS_CHAMFER_AGREEMENT * stored;
    match size {
        ChamferDimensionSize::Distances(first, second) => {
            near(first.get(), measured.first) && near(second.get(), measured.second)
        }
        ChamferDimensionSize::DistanceAngle(distance, angle) => {
            near(distance.get(), measured.first)
                && (angle.get().to_radians() - measured.angle).abs() <= EPS_CHAMFER_AGREEMENT
        }
        ChamferDimensionSize::NotPresent
        | ChamferDimensionSize::Constant(_)
        | ChamferDimensionSize::Ambiguous => false,
    }
}

/// The faces beside an input edge: those that lost it in the boundary
/// comparison, and those its topology row names. A labelled first row names none.
fn faces_beside(
    scan: &ContainerScan<'_>,
    boundaries: &ReplacedEdges,
    edge: u32,
) -> Option<[u32; 2]> {
    let curves = &scan.curves;
    let mut rows = curves
        .topology_rows
        .iter()
        .chain(&curves.nonvisible_topology_rows)
        .filter(|row| row.id == edge);
    let compared = boundaries.get(&edge).copied();
    let Some(row) = rows.next() else {
        return compared;
    };
    let [Some(first), Some(second)] = row.faces else {
        return None;
    };
    let stated = [first.get(), second.get()];
    (rows.next().is_none()
        && compared.is_none_or(|faces| BTreeSet::from(faces) == BTreeSet::from(stated)))
    .then_some(stated)
}

/// The finished model, in the unit of the file.
pub(super) struct Finished<'a> {
    pub(super) scan: &'a ContainerScan<'a>,
    pub(super) ir: &'a CadIr,
    pub(super) carriers: &'a SourceUnitCarriers,
    pub(super) local_planes: &'a BTreeMap<u32, PlaneEquation>,
}

impl Finished<'_> {
    /// The faces on which the finished planes have the first stored value of
    /// `size`, one beside each input edge.
    pub(super) fn reference_side(
        &self,
        feature: u32,
        edges: &Edges,
        boundaries: &ReplacedEdges,
        size: ChamferDimensionSize,
    ) -> ReferenceSide {
        let Edges::Input { entities } = edges else {
            return ReferenceSide::Unread;
        };
        let scan = self.scan;
        let plane = |id| reconciled_model_plane(self.local_planes, self.ir, self.carriers, id);
        let cuts = scan
            .surfaces
            .rows
            .iter()
            .filter(|row| row.feature_id == feature)
            .map(|row| plane(row.id))
            .collect::<Vec<_>>();
        let all_cuts_read = !cuts.is_empty() && cuts.iter().all(Option::is_some);
        let mut reference = BTreeSet::new();
        let mut opposite = BTreeSet::new();
        let mut unread = false;
        let mut contradicted = false;
        for (_, edge) in entities {
            let Some([left, right]) = faces_beside(scan, boundaries, *edge) else {
                unread = true;
                continue;
            };
            let (Some(left_plane), Some(right_plane)) = (plane(left), plane(right)) else {
                unread = true;
                continue;
            };
            let measure = |first, second| {
                cuts.iter()
                    .flatten()
                    .filter_map(|cut| setbacks(*cut, first, second))
                    .collect::<Vec<_>>()
            };
            let forward = measure(left_plane, right_plane);
            let backward = measure(right_plane, left_plane);
            let agrees = |measured: &[Setbacks]| measured.iter().any(|one| states(size, one));
            match (agrees(&forward), agrees(&backward)) {
                (true, false) => {
                    reference.insert(left);
                    opposite.insert(right);
                }
                (false, true) => {
                    reference.insert(right);
                    opposite.insert(left);
                }
                (true, true) => unread = true,
                (false, false) => {
                    contradicted = true;
                    unread |= forward.is_empty() || !all_cuts_read;
                }
            }
        }
        if contradicted && reference.is_empty() && !unread {
            return ReferenceSide::Contradicted;
        }
        if unread || contradicted || reference.is_empty() || !reference.is_disjoint(&opposite) {
            return ReferenceSide::Unread;
        }
        let owned = reference
            .into_iter()
            .map(|face| {
                let rows = scan.surfaces.rows.iter().filter(|row| row.id == face);
                let owner = exactly_one(rows)?.feature_id;
                Some((FeatureId::mint(format!("{FEATURE}{owner}")).ok()?, face))
            })
            .collect::<Option<Vec<_>>>();
        owned.map_or(ReferenceSide::Unread, |entities| {
            ReferenceSide::Faces(Faces::Input { entities })
        })
    }
}
