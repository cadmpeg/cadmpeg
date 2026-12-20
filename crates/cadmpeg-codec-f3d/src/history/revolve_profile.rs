// SPDX-License-Identifier: Apache-2.0
//! Which way a Revolve axis runs against the turn of a planar face profile.
//!
//! A profile that is a face of the preceding state has the outward normal of
//! the face as its normal. The turn carries the face toward that normal, so
//! the side of the axis on which the boundary of the face lies directs the
//! axis.

use std::collections::HashMap;

use cadmpeg_ir::math::{Point3, Vector3};

use crate::design::feature_project::revolve::runs_against_plane;
use crate::design::profiles::PlanarProfileRef;
use crate::design::revolutions::Revolution;
use crate::history_records::{AsmHistoricalRelation, AsmHistoricalTopology, AsmHistory};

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
    let mut points = Vec::new();
    for slot in slots {
        let outward = super::extrude_start_offset::historical_outward(topology, *slot)?.unit()?;
        match normal {
            None => normal = Some(outward),
            Some(held) if 1.0 - held.dot(outward) <= EPS_SAME_NORMAL => {}
            Some(_) => return None,
        }
        points.extend(face_points(topology, *slot));
    }
    runs_against_plane(axis, normal?, points, reversed, tolerances)
}

/// The vertices of the boundary of a face, and the interior sample of each of
/// its edges.
fn face_points(topology: &AsmHistoricalTopology, face: i64) -> Vec<Point3> {
    let members = |rows: &'_ [AsmHistoricalRelation], owner: i64| -> Vec<i64> {
        rows.iter()
            .filter(|row| row.owner_ref == owner)
            .flat_map(|row| row.member_refs.iter().copied())
            .collect()
    };
    let position = |vertex: i64| {
        let point = topology
            .vertex_points
            .iter()
            .find(|binding| binding.entity == vertex)?
            .carrier;
        topology
            .point_positions
            .iter()
            .find(|held| held.point == point)
            .map(|held| held.position)
    };
    let mut points = Vec::new();
    for face_loop in members(&topology.face_loops, face) {
        for coedge in members(&topology.loop_coedges, face_loop) {
            for row in topology
                .coedge_topology
                .iter()
                .filter(|row| row.coedge == coedge)
            {
                for ends in topology
                    .edge_vertices
                    .iter()
                    .filter(|ends| ends.edge == row.edge)
                {
                    points.extend(
                        [ends.start_vertex, ends.end_vertex]
                            .into_iter()
                            .filter_map(position),
                    );
                }
                points.extend(
                    topology
                        .edge_samples
                        .iter()
                        .filter(|sample| sample.edge == row.edge)
                        .map(|sample| sample.interior),
                );
            }
        }
    }
    points
}

#[cfg(test)]
mod tests;
