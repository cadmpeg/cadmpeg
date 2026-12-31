// SPDX-License-Identifier: Apache-2.0
//! The plane of a Mirror that the faces of its result select.

use super::selection::{mirror_planes_coincident, HistoricalMirrorPlane};
use super::topology_rows::FacePlanes;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_ir::math::Vector3;

/// The least volume that three unit normals span when they are independent.
const MIN_NORMAL_VOLUME: f64 = 1.0e-3;

fn mirror_plane(planes: &FacePlanes<'_>, face: i64) -> Option<HistoricalMirrorPlane> {
    let plane = planes.plane(face)?;
    Some(HistoricalMirrorPlane {
        origin: plane.origin,
        normal: plane.normal,
    })
}

/// `plane` reflected in `mirror`, whose normal is a unit vector.
fn reflected(
    plane: &HistoricalMirrorPlane,
    mirror: &HistoricalMirrorPlane,
) -> HistoricalMirrorPlane {
    let distance = plane.origin.vector_from(mirror.origin).dot(mirror.normal);
    let along = plane.normal.dot(mirror.normal);
    HistoricalMirrorPlane {
        origin: plane.origin.translated(mirror.normal, -2.0 * distance),
        normal: {
            let flip = mirror.normal.scale(2.0 * along);
            Vector3::new(
                plane.normal.x - flip.x,
                plane.normal.y - flip.y,
                plane.normal.z - flip.z,
            )
        },
    }
}

/// Whether three of `planes` have linearly independent normals, so that they
/// meet in one point.
fn meet_in_a_point(planes: &[HistoricalMirrorPlane]) -> bool {
    let normals = || planes.iter().map(|plane| plane.normal);
    let Some(first) = normals().next() else {
        return false;
    };
    let across = normals().map(|normal| first.cross(normal)).fold(
        Vector3::new(0.0, 0.0, 0.0),
        |widest, across| {
            if across.norm() > widest.norm() {
                across
            } else {
                widest
            }
        },
    );
    normals().any(|normal| across.dot(normal).abs() > MIN_NORMAL_VOLUME)
}

/// The one plane of the faces `named` of the state `before` that takes every
/// plane face that the state `after` adds onto a plane face of `before`. Fewer
/// added plane faces than three that meet in a point select no plane.
pub(super) fn plane(
    named: &[i64],
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
    work: &WorkBudget,
) -> Result<Option<HistoricalMirrorPlane>, BudgetExhausted> {
    let old = FacePlanes::new(before);
    let new = FacePlanes::new(after);
    let held = before.faces.iter().copied().collect::<FastSet<_>>();
    let added = after
        .faces
        .iter()
        .filter(|face| !held.contains(*face))
        .filter_map(|face| mirror_plane(&new, *face))
        .collect::<Vec<_>>();
    if !meet_in_a_point(&added) {
        return Ok(None);
    }
    let sources = before
        .faces
        .iter()
        .filter_map(|face| mirror_plane(&old, *face))
        .collect::<Vec<_>>();
    let mut selected: Option<HistoricalMirrorPlane> = None;
    for candidate in named.iter().filter_map(|face| mirror_plane(&old, *face)) {
        if selected
            .as_ref()
            .is_some_and(|plane| mirror_planes_coincident(plane, &candidate))
        {
            continue;
        }
        let mut fits = true;
        for face in &added {
            if !work.charge_by(sources.len()) {
                return Err(BudgetExhausted);
            }
            let source = reflected(face, &candidate);
            if !sources
                .iter()
                .any(|plane| mirror_planes_coincident(plane, &source))
            {
                fits = false;
                break;
            }
        }
        if fits && selected.replace(candidate).is_some() {
            return Ok(None);
        }
    }
    Ok(selected)
}

#[cfg(test)]
mod tests;
