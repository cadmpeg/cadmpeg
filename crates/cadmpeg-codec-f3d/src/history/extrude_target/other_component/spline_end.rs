// SPDX-License-Identifier: Apache-2.0
//! Compare a target on a spline surface with the faces that an Extrude makes.

use super::{changed_faces, Inputs};
use crate::design::extrusions::Extrusion;
use crate::history::face_selections::extrude_selection_state;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalFaceSample, AsmHistoricalTopology, HistoricalFaceSurface,
    SharedHistoricalNurbsSurface,
};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::transform::Transform;

/// The spline surfaces of the faces that an Extrude makes or changes, and those
/// of all faces of the state before it, in the frame of its component.
#[derive(Default)]
pub(super) struct Splines {
    made: Vec<SharedHistoricalNurbsSurface>,
    before: Vec<SharedHistoricalNurbsSurface>,
}

impl Splines {
    /// Whether a made face lies on `target`, moved by `placement`, and no face
    /// of the state before the Extrude does.
    pub(super) fn end_on(
        &self,
        target: &NurbsSurface,
        placement: Transform,
        linear_tolerance: f64,
    ) -> bool {
        let mut moved = target.clone();
        let placed = moved
            .try_map_control_points(|_, pole| placement.apply_point(pole.get()).ok_or(()))
            .is_ok();
        let on_target = |held: &SharedHistoricalNurbsSurface| same(held, &moved, linear_tolerance);
        placed && self.made.iter().any(on_target) && !self.before.iter().any(on_target)
    }
}

/// The spline surface of the face `slot`.
pub(super) fn of_face(
    topology: &AsmHistoricalTopology,
    slot: i64,
) -> Option<&SharedHistoricalNurbsSurface> {
    let mut samples = topology.face_samples.iter();
    of_sample(samples.find(|sample| sample.face == slot)?)
}

fn of_sample(sample: &AsmHistoricalFaceSample) -> Option<&SharedHistoricalNurbsSurface> {
    let HistoricalFaceSurface::Nurbs(surface) = &sample.surface else {
        return None;
    };
    Some(surface)
}

fn same(left: &NurbsSurface, right: &NurbsSurface, linear_tolerance: f64) -> bool {
    left.u_degree() == right.u_degree()
        && left.v_degree() == right.v_degree()
        && left.u_knots() == right.u_knots()
        && left.v_knots() == right.v_knots()
        && left.weights() == right.weights()
        && left
            .poles()
            .iter()
            .zip(right.poles())
            .all(|(left, right)| left.get().distance(right.get()) <= linear_tolerance)
}

impl Inputs<'_> {
    pub(super) fn splines(&self, extrusion: &Extrusion<'_>) -> Splines {
        let read = || {
            let state = extrude_selection_state(
                extrusion.scope,
                self.scope_histories.of(&extrusion.scope.id),
                self.histories,
            )?;
            let history = &self.histories[state.history];
            let current = &history.states()[state.state];
            let previous = &history.states()[state.previous];
            let (before, after) = history.topology(previous).zip(history.topology(current))?;
            let made = changed_faces(history, current, previous)?;
            Some(Splines {
                made: made
                    .into_iter()
                    .filter_map(|slot| of_face(&after, slot).cloned())
                    .collect(),
                before: before
                    .face_samples
                    .iter()
                    .filter_map(of_sample)
                    .cloned()
                    .collect(),
            })
        };
        read().unwrap_or_default()
    }
}
