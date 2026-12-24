// SPDX-License-Identifier: Apache-2.0
//! Which way a Revolve axis runs against the turn of a planar face profile.
//!
//! A profile that is a face of the preceding state has the outward normal of
//! the face as its normal. The turn carries the face toward that normal, so
//! the side of the axis on which the boundary of the face lies directs the
//! axis.

use std::collections::HashMap;

use cadmpeg_ir::math::{Point3, Vector3};

use super::face_points::FacePoints;
use super::topology_cache::FaceBoundaries;
use super::topology_rows::KeyedRows;
use crate::design::feature_project::revolve::runs_against_plane;
use crate::design::profiles::PlanarProfileRef;
use crate::design::revolutions::Revolution;
use crate::history_records::{AsmHistoricalTopology, AsmHistory};

/// Two outward normals that differ by less than this agree.
const EPS_SAME_NORMAL: f64 = 1.0e-9;

/// State, for each revolution with a planar face profile and an axis, whether
/// the axis runs against the turn.
pub(crate) fn orient_face_profiles(
    revolutions: &mut [Revolution<'_>],
    scope_histories: &HashMap<String, String>,
    histories: &[AsmHistory],
    tolerances: (f64, f64),
) {
    for revolution in revolutions {
        let (
            Some(axis),
            Some(PlanarProfileRef::HistoricalFaces {
                state_id, slots, ..
            }),
        ) = (revolution.axis.as_ref(), revolution.profile.as_ref())
        else {
            continue;
        };
        let axis = (axis.origin.get(), *axis.direction.as_raw());
        let Some(state) = super::face_selections::scope_selection_state(
            revolution.scope,
            scope_histories,
            histories,
            |_, _| false,
        ) else {
            continue;
        };
        if state.previous_state_id != *state_id {
            continue;
        }
        let history = &histories[state.history];
        let Some(topology) = history.topology(&history.states()[state.previous]) else {
            continue;
        };
        revolution.face_against = against(
            &topology,
            slots.as_slice(),
            axis,
            revolution.stored.reversed,
            tolerances,
        );
    }
}

/// Whether `axis` runs against the turn that carries the planar faces `slots`
/// of `topology` toward their common outward normal.
fn against(
    topology: &AsmHistoricalTopology,
    slots: &[i64],
    axis: (Point3, Vector3),
    reversed: bool,
    tolerances: (f64, f64),
) -> Option<bool> {
    let mut normal: Option<Vector3> = None;
    let boundaries = FaceBoundaries::new(topology);
    let face_points = FacePoints::new(topology);
    let samples = KeyedRows::new(&topology.edge_samples);
    let mut points = Vec::new();
    for slot in slots {
        let outward = topology.outward_normal(*slot)?.unit()?;
        match normal {
            None => normal = Some(outward),
            Some(held) if 1.0 - held.dot(outward) <= EPS_SAME_NORMAL => {}
            Some(_) => return None,
        }
        points.extend(face_points.stated(*slot));
        points.extend(
            boundaries
                .stated_edges(*slot)
                .filter_map(|edge| samples.first(edge))
                .map(|sample| sample.interior),
        );
    }
    runs_against_plane(axis, normal?, points, reversed, tolerances)
}

#[cfg(test)]
mod tests;
