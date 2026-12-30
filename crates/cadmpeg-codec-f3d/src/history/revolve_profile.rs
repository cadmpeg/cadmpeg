// SPDX-License-Identifier: Apache-2.0
//! Which way a Revolve axis runs against the turn of a planar face profile.
//!
//! A profile that is a face of the preceding state has the outward normal of
//! the face as its normal. The turn carries the face toward that normal, so
//! the side of the axis on which the boundary of the face lies directs the
//! axis.

use crate::history::scope_histories::ScopeHistories;

use cadmpeg_ir::math::{Point3, Vector3};

use crate::design::feature_project::revolve::runs_against_plane;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::design::revolutions::Revolution;
use cadmpeg_f3d_native::history_records::face_points::FacePoints;
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistory};

const EPS_SAME_NORMAL: f64 = 1.0e-9;

pub(crate) fn orient_face_profiles(
    revolutions: &mut [Revolution<'_>],
    scope_histories: &ScopeHistories,
    histories: &[AsmHistory],
    tolerances: (f64, f64),
) {
    for revolution in revolutions {
        let (
            Some(axis),
            Some(PlanarProfileRef::HistoricalFaces {
                state_id, slots, ..
            }),
        ) = (
            revolution.axis.as_ref(),
            revolution.profile.as_ref().and_then(ProfileRef::planar),
        )
        else {
            continue;
        };
        let axis = (axis.origin.get(), *axis.direction.as_raw());
        let Some(state) = super::face_selections::scope_selection_state(
            revolution.scope,
            scope_histories.of(&revolution.scope.id),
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

fn against(
    topology: &AsmHistoricalTopology,
    slots: &[i64],
    axis: (Point3, Vector3),
    reversed: bool,
    tolerances: (f64, f64),
) -> Option<bool> {
    let mut normal: Option<Vector3> = None;
    let face_points = FacePoints::new(topology);
    let samples = KeyedRows::new(&topology.edge_samples);
    let mut points = Vec::new();
    for slot in slots {
        let outward = topology.outward_normal(*slot)?.unit()?;
        match normal {
            None => normal = Some(outward),
            Some(held)
                if crate::design::face_resolve::parallel_vectors(
                    held,
                    outward,
                    EPS_SAME_NORMAL,
                ) == Some(cadmpeg_ir::topology::Sense::Forward) => {}
            Some(_) => return None,
        }
        points.extend(face_points.stated(*slot));
        face_points.visit_edges(*slot, |edge| {
            let sample = edge.and_then(|edge| samples.first(edge));
            points.extend(sample.map(|sample| sample.interior));
            Some(())
        });
    }
    runs_against_plane(axis, normal?, points, reversed, tolerances)
}

#[cfg(test)]
mod tests;
