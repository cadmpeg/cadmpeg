// SPDX-License-Identifier: Apache-2.0
//! Read counted region selections that name an ellipse as rings of whole curves.

use super::stored_rings::{Entry, Loop};
use super::{
    resolved_sketch_profile_regions, sketch_profile_member_entity_indexed,
    DesignSketchProfileOperand,
};
use crate::design::geometry::whole_curve_range;
use crate::design::profiles::{SketchProfileBoundaryUse, SketchProfileRegion};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileRegion;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::scalar::DirectedParameterRange;
use std::collections::BTreeSet;

/// The piece ordinal and piece count of a member that is a whole curve.
const WHOLE_CURVE: [u32; 2] = [1, 1];

/// The regions of the counted selection of `profile`: those that the profile
/// loops of `sketch` state, or else those that [`whole_curve_regions`] reads.
pub(crate) fn stated_regions(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    tolerance: f64,
) -> Option<Vec<SketchProfileRegion>> {
    resolved_sketch_profile_regions(stream, profile, sketch, curves, entities, tolerance)
        .or_else(|| whole_curve_regions(stream, profile, sketch, curves, entities, tolerance))
}

/// The regions of a counted selection that names an ellipse and whose members
/// are all whole curves. `None` when a member is a piece of a curve, when the
/// curves of a ring do not close it, or when two regions have one ring.
pub(super) fn whole_curve_regions(
    stream: &str,
    profile: &DesignSketchProfileOperand,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &[SketchEntity],
    tolerance: f64,
) -> Option<Vec<SketchProfileRegion>> {
    if !entities
        .iter()
        .any(|entity| entity.sketch == sketch.id && is_ellipse(entity))
    {
        return None;
    }
    let owner = u32::try_from(profile.entity_id.suffix()).ok()?;
    let selection = profile.planar_region_selection()?;
    let mut names_ellipse = false;
    let mut exteriors = BTreeSet::new();
    let mut interiors = BTreeSet::new();
    let mut regions = Vec::new();
    for selected in selection.selected_regions() {
        for loops in selected.resolution()? {
            let mut exterior = None;
            let mut holes = Vec::new();
            for stored in loops {
                let members = ring_curves(stream, owner, stored, sketch, curves, entities)?;
                names_ellipse |= members.iter().any(|curve| is_ellipse(curve));
                let ids = members
                    .iter()
                    .map(|curve| curve.id())
                    .collect::<BTreeSet<&SketchEntityId>>();
                let ring = closed_ring(&members, tolerance)?;
                if stored.hole {
                    if !interiors.insert(ids) {
                        return None;
                    }
                    holes.push(ring);
                } else if !exteriors.insert(ids) || exterior.replace(ring).is_some() {
                    return None;
                }
            }
            regions.push(SketchProfileRegion::trimmed(exterior?, holes).ok()?);
        }
    }
    (names_ellipse && !regions.is_empty()).then_some(regions)
}

/// The region of `loops`, when one of them names an ellipse and every entry is a
/// whole curve. `curve` gives the curve of an entry. `None` when the curves of a
/// loop do not close it, and for a second exterior loop.
pub(super) fn region_of_whole_curves<'a>(
    loops: &[Loop],
    curve: impl Fn(&Entry) -> Option<&'a SketchEntity>,
    tolerance: f64,
) -> Option<SketchProfileRegion> {
    let mut names_ellipse = false;
    let mut exterior = None;
    let mut holes = Vec::new();
    for stored in loops {
        let members = stored
            .entries
            .iter()
            .map(|entry| {
                curve(entry).filter(|curve| entry.piece == WHOLE_CURVE && !curve.construction)
            })
            .collect::<Option<Vec<_>>>()?;
        names_ellipse |= members.iter().any(|curve| is_ellipse(curve));
        let ring = closed_ring(&members, tolerance)?;
        if stored.outer {
            if exterior.replace(ring).is_some() {
                return None;
            }
        } else {
            holes.push(ring);
        }
    }
    let exterior = exterior.filter(|_| names_ellipse)?;
    SketchProfileRegion::trimmed(exterior, holes).ok()
}

fn is_ellipse(entity: &SketchEntity) -> bool {
    matches!(
        entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Ellipse { .. })
    )
}

/// The curves of the ring `stored`. `None` when a member names no single
/// curve, construction geometry, or a piece of a curve.
fn ring_curves<'a>(
    stream: &str,
    owner: u32,
    stored: &DesignSketchProfileRegion,
    sketch: &Sketch,
    curves: &[SketchCurveIdentity],
    entities: &'a [SketchEntity],
) -> Option<Vec<&'a SketchEntity>> {
    stored
        .members
        .iter()
        .map(|member| {
            if member.incidence_values.map(u32::from) != WHOLE_CURVE {
                return None;
            }
            let id = sketch_profile_member_entity_indexed(
                stream, owner, member, sketch, curves, entities, None,
            )?;
            entities
                .iter()
                .find(|entity| entity.id() == id)
                .filter(|entity| !entity.construction)
        })
        .collect()
}

/// The directed uses of `curves` that close one ring. A closed curve is a
/// ring by itself and no part of another ring. The ends of other curves meet
/// in pairs.
fn closed_ring(curves: &[&SketchEntity], tolerance: f64) -> Option<Vec<SketchProfileBoundaryUse>> {
    if let [only] = curves {
        if only.geometry.curve()?.closes() {
            return Some(vec![whole_use(only, false)?]);
        }
    }
    let ends = curves
        .iter()
        .map(|curve| {
            Some(
                curve
                    .geometry
                    .curve()?
                    .ends()?
                    .map(cadmpeg_ir::scalar::FinitePoint2::get),
            )
        })
        .collect::<Option<Vec<_>>>()?;
    let joints = PointGrid::<_, 2>::of(tolerance, ends.iter().flatten().copied()).joints();
    let mut open = curves
        .iter()
        .copied()
        .zip(joints.chunks_exact(2).map(|pair| [pair[0], pair[1]]))
        .collect::<Vec<_>>();
    if open.len() > 1 && open.iter().any(|(_, [from, to])| from == to) {
        return None;
    }
    let (first, [start, mut reached]) = open.pop()?;
    let mut ring = vec![whole_use(first, false)?];
    while !open.is_empty() {
        let mut following = open
            .iter()
            .enumerate()
            .filter_map(|(index, (_, [from, to]))| {
                if *from == reached {
                    Some((index, false, *to))
                } else if *to == reached {
                    Some((index, true, *from))
                } else {
                    None
                }
            });
        let (index, reversed, end) = following.next()?;
        if following.next().is_some() {
            return None;
        }
        let (curve, _) = open.remove(index);
        ring.push(whole_use(curve, reversed)?);
        reached = end;
    }
    (start == reached).then_some(ring)
}

fn whole_use(curve: &SketchEntity, reversed: bool) -> Option<SketchProfileBoundaryUse> {
    Some(SketchProfileBoundaryUse {
        entity: curve.id().clone(),
        parameter_range: DirectedParameterRange::new(whole_curve_range(&curve.geometry)?).ok()?,
        reversed,
    })
}

#[cfg(test)]
mod tests;
