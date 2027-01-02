// SPDX-License-Identifier: Apache-2.0
//! The regions of a sketch that a profile feature names by their curves, their bounding boxes and
//! the chains of the sketch.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::stored::NATIVE_TO_IR;
use std::collections::{BTreeSet, HashSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::LoopNesting;
use cadmpeg_ir::design::regions::{Arrangement, Face, FaceUse, TrimmedUse};
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, SketchRegion};
use cadmpeg_ir::math::{array, Point2};
use cadmpeg_ir::scalar::FiniteReal;

use super::super::ops::agreement::Track;
use super::{arrange_all, face_region, faces, rings, taken, Curves};
use crate::carchive::reader::ContourBox;
use crate::frame::Frame;

/// A curve of a region, with the curves that meet it at its ends, each where the region names it.
pub(in crate::design_v11) type RegionCurve = (SketchEntityId, [Option<SketchEntityId>; 2]);

/// A region of a sketch that a profile feature names.
pub(in crate::design_v11) struct NamedRegion {
    /// The curves of its boundary, or none where the sketch does not hold one of them.
    pub(in crate::design_v11) curves: Option<Vec<RegionCurve>>,
    /// The bounding box of the region, with the frame of the sketch.
    pub(in crate::design_v11) around: Option<(ContourBox, Frame)>,
}

/// The pairs of curves that meet in the boundary of a region. The pieces of one curve that follow
/// each other count as one, and a curve that closes alone makes a pair with itself.
type Corners = BTreeSet<[SketchEntityId; 2]>;

fn corners<'a>(pairs: impl Iterator<Item = [&'a SketchEntityId; 2]>) -> Corners {
    let mut corners = Corners::new();
    let mut alone = BTreeSet::new();
    for mut pair in pairs {
        pair.sort_unstable();
        if pair[0] == pair[1] {
            alone.insert(pair[0]);
        } else {
            corners.insert(pair.map(SketchEntityId::clone));
        }
    }
    alone.retain(|curve| !corners.iter().flatten().any(|corner| corner == *curve));
    corners.extend(
        alone
            .into_iter()
            .map(|curve| [curve.clone(), curve.clone()]),
    );
    corners
}

fn face_curves(face: &Face) -> HashSet<&SketchEntityId> {
    rings(face).flatten().map(|usage| &usage.entity).collect()
}

fn face_corners(face: &Face) -> Corners {
    corners(rings(face).flat_map(|ring| {
        let after = ring.iter().cycle().skip(1);
        ring.iter()
            .zip(after)
            .map(|(usage, after)| [&usage.entity, &after.entity])
    }))
}

/// The largest distance, in millimetres, of the stored center or diagonal of a bounding box from that
/// of the region that it bounds.
const EPS_BOX_MM: f64 = 1e-3;

/// Whether the outer boundary of `face` has the bounding box `around`, with any place of the box
/// along the normal of the sketch: a sketch that moves along its normal keeps its regions.
fn fills(
    own: &Arrangement,
    face: &Face,
    curves: &Curves<'_>,
    (around, frame): &(ContourBox, Frame),
) -> bool {
    let Some(runs) = runs(own, &face.outer, curves) else {
        return false;
    };
    let (origin, normal, across) = frame;
    let (origin, normal, across) = (origin.get(), *normal.as_raw(), *across.as_raw());
    let up = normal.cross(across);
    let axes = [
        (origin.x, [across.x, up.x]),
        (origin.y, [across.y, up.y]),
        (origin.z, [across.z, up.z]),
    ];
    let mut diagonal = 0.0_f64;
    let mut apart = [0.0_f64; 3];
    for ((apart, (origin, direction)), center) in apart.iter_mut().zip(axes).zip(around.center) {
        let extents = runs.iter().map(|run| extent(run, curves, direction));
        let Some([low, high]) = extents.collect::<Option<Vec<_>>>().and_then(|extents| {
            extents
                .into_iter()
                .reduce(|[a, b], [c, d]| [a.min(c), b.max(d)])
        }) else {
            return false;
        };
        *apart = origin + f64::midpoint(low, high) - NATIVE_TO_IR * center;
        diagonal += (high - low).powi(2);
    }
    let normal = <[f64; 3]>::from(normal);
    let along = array::dot(apart, normal);
    let in_plane = std::array::from_fn::<_, 3, _>(|axis| apart[axis] - along * normal[axis]);
    array::norm(in_plane) <= EPS_BOX_MM
        && (diagonal.sqrt() - NATIVE_TO_IR * around.diagonal).abs() <= EPS_BOX_MM
}

/// The least and the greatest coordinate of `run` along `direction`.
fn extent(run: &Run<'_>, curves: &Curves<'_>, direction: [f64; 2]) -> Option<[f64; 2]> {
    let along = |at: Point2| at.u * direction[0] + at.v * direction[1];
    let [first, last] = run.0.interval;
    let curve = curves.get(run.0.entity)?;
    if let PlanarCurve::Line { start, end } = curve {
        let [start, end] = [along(start.get()), along(end.get())];
        let [a, b] = [first, last].map(|at| start + at * (end - start));
        return Some([a.min(b), a.max(b)]);
    }
    let [u, v] = direction;
    Track::of_planar(curve)?.extent([first, last], [u, v, 0.0])
}

/// Whether the outer boundary of each region of `all` has a bounding box that is known.
fn measured(all: &Arrangement, curves: &Curves<'_>) -> bool {
    let sized = |face: &Face| {
        let runs = runs(all, &face.outer, curves)?;
        let mut runs = runs.iter();
        Some(runs.all(|run| extent(run, curves, [1.0, 0.0]).is_some()))
    };
    faces(all).is_ok_and(|faces| faces.iter().all(|face| sized(face) == Some(true)))
}

/// The one region of `sketch` that `named` names: the region that its curves close, or the region
/// of the whole arrangement `all` that its bounding box bounds.
fn named_region(
    sketch: &SketchId,
    named: &NamedRegion,
    all: &Arrangement,
    curves: &Curves<'_>,
) -> Option<SketchRegion> {
    let within = |own: &Arrangement, face: &Face| {
        let around = named.around.as_ref();
        around.is_some_and(|around| fills(own, face, curves, around))
    };
    if let Some(boundary) = &named.curves {
        let stated = boundary
            .iter()
            .map(|(curve, _)| curve)
            .collect::<HashSet<_>>();
        let own = arrange_own(sketch, curves, &stated)?;
        let pairs = boundary.iter().flat_map(|(curve, beside)| {
            let beside = beside.iter().flatten();
            beside.map(move |other| [curve, other])
        });
        let pairs = corners(pairs);
        let faces = faces(&own).ok()?.iter();
        let mut faces = faces
            .filter(|face| face_curves(face) == stated)
            .collect::<Vec<_>>();
        if faces.len() > 1 {
            faces.retain(|face| pairs.is_subset(&face_corners(face)));
        }
        if faces.len() > 1 {
            faces.retain(|face| within(&own, face));
        }
        let face = crate::sole::sole(faces);
        if let Some(region) = face.and_then(|face| region_among(&own, face, all, curves)) {
            return Some(region);
        }
    }
    let faces = faces(all).ok()?.iter();
    crate::sole::sole(faces.filter(|face| within(all, face))).map(face_region)
}

/// The arrangement of the curves of `own` alone.
fn arrange_own(
    sketch: &SketchId,
    curves: &Curves<'_>,
    own: &HashSet<&SketchEntityId>,
) -> Option<Arrangement> {
    let own = curves.iter().filter(|(entity, _)| own.contains(*entity));
    let own = own.map(|(entity, curve)| (*entity, *curve));
    arrange_all(sketch, &own.collect(), |_| false).ok()
}

/// Whether `chains` hold curves that close no region.
pub(in crate::design_v11) fn open(
    sketch: &SketchId,
    chains: &[Vec<SketchEntityId>],
    curves: &Curves<'_>,
) -> bool {
    let named = chains.iter().flatten().collect::<HashSet<_>>();
    let own = arrange_own(sketch, curves, &named);
    !named.is_empty() && own.is_some_and(|own| faces(&own).is_ok_and(<[Face]>::is_empty))
}

/// The regions that a feature takes of a sketch.
pub(in crate::design_v11) struct Chosen {
    pub(in crate::design_v11) regions: Vec<SketchRegion>,
    /// Whether they are all that the whole sketch closes.
    pub(in crate::design_v11) whole: bool,
    /// Whether a contour names a curve that the sketch does not hold, and no region.
    pub(in crate::design_v11) passed_over: bool,
}

/// The regions of `sketch` that `named` and `chains` name. A contour that names a curve which the
/// sketch does not hold, and no region by its box, takes nothing. The chains together take the regions that they close alternately.
pub(in crate::design_v11) fn chosen_regions(
    sketch: &SketchId,
    named: &[NamedRegion],
    chains: &[Vec<SketchEntityId>],
    curves: &Curves<'_>,
) -> Option<Chosen> {
    let arrangement = arrange_all(sketch, curves, |_| false).ok()?;
    let mut regions = Vec::new();
    let mut passed_over = false;
    for named in named {
        match named_region(sketch, named, &arrangement, curves) {
            Some(region) => regions.push(region),
            None if named.curves.is_none() && measured(&arrangement, curves) => passed_over = true,
            None => return None,
        }
    }
    if !chains.is_empty() {
        let own = arrange_own(sketch, curves, &chains.iter().flatten().collect())?;
        let faces = faces(&own).ok()?;
        let whole = std::iter::once(PickTarget::Sketch(sketch.clone()));
        for face in taken(&own, whole)?.into_iter().flatten() {
            regions.push(region_among(&own, faces.get(face)?, &arrangement, curves)?);
        }
    }
    regions.sort_unstable();
    regions.dedup();
    let picks = regions.iter().map(|region| PickTarget::SketchRegion {
        sketch: sketch.clone(),
        region: region.clone(),
    });
    let chosen = taken(&arrangement, picks)?;
    if chosen.iter().all(BTreeSet::is_empty) {
        return None;
    }
    let whole = arrangement.takes_whole(&chosen, LoopNesting::Alternate) == Ok(true);
    Some(Chosen {
        regions,
        whole,
        passed_over,
    })
}

/// One use of a ring of a face.
struct Run<'a>(TrimmedUse<'a>);

impl<'a> From<&'a Run<'a>> for TrimmedUse<'a> {
    fn from(run: &'a Run<'a>) -> Self {
        run.0
    }
}

/// The region that `face` of the arrangement `own` makes among all the curves of the sketch.
fn region_among(
    own: &Arrangement,
    face: &Face,
    all: &Arrangement,
    curves: &Curves<'_>,
) -> Option<SketchRegion> {
    let holes = face.holes.iter().map(|hole| runs(own, hole, curves));
    let holes = holes.collect::<Option<Vec<_>>>()?;
    all.region(&runs(own, &face.outer, curves)?, &holes).ok()
}

fn runs<'a>(own: &Arrangement, ring: &'a [FaceUse], curves: &Curves<'_>) -> Option<Vec<Run<'a>>> {
    let runs = ring.iter().map(|usage| {
        let ends = match usage.fragment {
            Some(fragment) => {
                let pieces = own.piece_ends(&usage.entity).ok()?;
                Some(*pieces.get(usize::try_from(fragment.index).ok()?)?)
            }
            None => None,
        };
        Some(Run(TrimmedUse {
            entity: &usage.entity,
            interval: interval(curves.get(&usage.entity)?, ends)?,
            reversed: usage.reversed,
        }))
    });
    runs.collect()
}

/// The interval of the parameter of `curve` between `ends`, or its whole domain.
fn interval(curve: &PlanarCurve, ends: Option<[Point2; 2]>) -> Option<[f64; 2]> {
    let turned = |first: f64| {
        let track = Track::of_planar(curve)?.whole();
        let [start, end] = ends?.map(|end| track.nearest([end.u, end.v, 0.0]));
        let (start, end) = (start?, end?);
        let start = first + f64::rem_euclid(start - first, TAU);
        let sweep = f64::rem_euclid(end - start, TAU);
        Some([start, start + if sweep == 0.0 { TAU } else { sweep }])
    };
    match curve {
        PlanarCurve::Line { start, end } => {
            let Some(ends) = ends else {
                return Some([0.0, 1.0]);
            };
            let [start, end] = [start.get(), end.get()];
            let along = [end.u - start.u, end.v - start.v];
            let length = along[0].powi(2) + along[1].powi(2);
            Some(
                ends.map(|at| ((at.u - start.u) * along[0] + (at.v - start.v) * along[1]) / length),
            )
        }
        PlanarCurve::Circle { .. } => ends.map_or(Some([0.0, TAU]), |_| turned(0.0)),
        PlanarCurve::Arc { start, end, .. } => {
            let whole = [
                start.get(),
                start.get() + f64::rem_euclid(end.get() - start.get(), TAU),
            ];
            ends.map_or(Some(whole), |_| turned(start.get()))
        }
        PlanarCurve::Nurbs(_) | PlanarCurve::Parabola { .. } if ends.is_some() => {
            Track::of_planar(curve)?.piece(ends?.map(|end| [end.u, end.v, 0.0]))
        }
        PlanarCurve::Parabola { range, .. } => range.map(|range| range.map(FiniteReal::get)),
        PlanarCurve::Nurbs(curve) => {
            let knots = curve.knots().as_slice();
            let degree = usize::try_from(curve.degree()).ok()?;
            let last = degree
                .checked_add(1)
                .and_then(|n| knots.len().checked_sub(n))?;
            Some([*knots.get(degree)?, *knots.get(last)?])
        }
        PlanarCurve::Ellipse { range, .. } if ends.is_some() => {
            turned(range.map_or(0.0, |[start, _]| start.get()))
        }
        PlanarCurve::Ellipse { range, .. } => Some(match range {
            Some([start, end]) => {
                let sweep = f64::rem_euclid(end.get() - start.get(), TAU);
                [
                    start.get(),
                    start.get() + if sweep == 0.0 { TAU } else { sweep },
                ]
            }
            None => [0.0, TAU],
        }),
        _ => None,
    }
}

/// The curves that a sheet or a thin wall takes of a sketch.
pub(in crate::design_v11) struct ChosenCurves {
    /// Each curve once: those of the chains, then those around the contours.
    pub(in crate::design_v11) curves: Vec<SketchEntityId>,
    /// Whether they are all curves of the sketch.
    pub(in crate::design_v11) whole: bool,
    /// Whether a contour names a curve that the sketch does not hold, and no region.
    pub(in crate::design_v11) passed_over: bool,
}

/// The curves of `sketch` that `named` and `chains` name. A contour that takes a piece of a curve
/// names no whole curve.
pub(in crate::design_v11) fn chosen_curves(
    sketch: &SketchId,
    named: &[NamedRegion],
    chains: &[Vec<SketchEntityId>],
    curves: &Curves<'_>,
) -> Option<ChosenCurves> {
    let mut taken = chains.concat();
    let mut passed_over = false;
    if !named.is_empty() {
        let chosen = chosen_regions(sketch, named, &[], curves)?;
        passed_over = chosen.passed_over;
        taken.extend(whole_curves(&chosen.regions)?);
    }
    let mut held = HashSet::new();
    taken.retain(|curve| held.insert(curve.clone()));
    let whole = curves.keys().all(|curve| held.contains(*curve));
    (!taken.is_empty()).then_some(ChosenCurves {
        curves: taken,
        whole,
        passed_over,
    })
}

/// The curves around `regions`, where no region takes a piece of one.
fn whole_curves(regions: &[SketchRegion]) -> Option<Vec<SketchEntityId>> {
    let rings = regions
        .iter()
        .flat_map(|region| std::iter::once(&region.outer).chain(&region.holes));
    let whole = |usage: &BoundaryUse| {
        let whole = usage.fragment.is_none();
        whole.then(|| usage.entity.clone())
    };
    rings.flatten().map(whole).collect()
}

#[cfg(test)]
mod tests;
