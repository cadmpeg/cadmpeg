// SPDX-License-Identifier: Apache-2.0
//! The plane of a Mirror that the faces of its result select.

use super::face_recipe::MAX_FACE_RECIPE_MATCH_WORK;
use super::selection::{mirror_planes_coincident, HistoricalMirrorPlane};
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::sized_unique_rows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_ir::math::Vector3;

/// The least volume that three unit normals span when they are independent.
const MIN_NORMAL_VOLUME: f64 = 1.0e-3;

/// The planes of the faces of one state.
struct FacePlanes<'a> {
    surfaces: FastMap<i64, Option<i64>>,
    planes: FastMap<i64, Option<&'a AsmHistoricalPlane>>,
}

impl<'a> FacePlanes<'a> {
    fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            surfaces: sized_unique_rows(
                topology.face_surfaces.len(),
                topology
                    .face_surfaces
                    .iter()
                    .map(|binding| (binding.entity, binding.carrier)),
            ),
            planes: sized_unique_rows(
                topology.surface_planes.len(),
                topology
                    .surface_planes
                    .iter()
                    .map(|plane| (plane.surface, plane)),
            ),
        }
    }

    /// The plane of `face`, `None` for a curved face.
    fn plane(&self, face: i64) -> Option<HistoricalMirrorPlane> {
        let surface = (*self.surfaces.get(&face)?)?;
        let plane = (*self.planes.get(&surface)?)?;
        Some(HistoricalMirrorPlane {
            origin: plane.origin,
            normal: plane.normal,
        })
    }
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
        normal: plane.normal - mirror.normal.scale(2.0 * along),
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
) -> Option<HistoricalMirrorPlane> {
    let old = FacePlanes::new(before);
    let new = FacePlanes::new(after);
    let held = before.faces.iter().copied().collect::<FastSet<_>>();
    let added = after
        .faces
        .iter()
        .filter(|face| !held.contains(*face))
        .filter_map(|face| new.plane(*face))
        .collect::<Vec<_>>();
    if !meet_in_a_point(&added) {
        return None;
    }
    let sources = before
        .faces
        .iter()
        .filter_map(|face| old.plane(*face))
        .collect::<Vec<_>>();
    let work = WorkBudget::new(MAX_FACE_RECIPE_MATCH_WORK);
    let mut selected: Option<HistoricalMirrorPlane> = None;
    for candidate in named.iter().filter_map(|face| old.plane(*face)) {
        if selected
            .as_ref()
            .is_some_and(|plane| mirror_planes_coincident(plane, &candidate))
        {
            continue;
        }
        let mut fits = true;
        for face in &added {
            if !work.charge_by(sources.len()) {
                return None;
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
            return None;
        }
    }
    selected
}

#[cfg(test)]
mod tests;
