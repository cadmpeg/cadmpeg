// SPDX-License-Identifier: Apache-2.0
//! Find the curves of a sketch that no other curve meets.

use super::{
    arrangement_focus_bounds, bounds_meet, entities_share_carrier, ArrangementCurveKind,
    ProfileGeometryWork,
};
use crate::design::sketches::SketchEntity;

/// The least distance in millimetres at which two curves meet.
const EPS_CUT_MM: f64 = 1.0e-5;

/// Whether each of `curves`, which are not construction geometry, meets none
/// of the others. A curve on the same line or circle does not count as met.
/// `None` when an intersection is unreadable or the budget of `work` ends.
pub(crate) fn detached_curves(
    curves: &[&SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<bool>> {
    let charged = curves
        .len()
        .checked_mul(curves.len())
        .is_some_and(|count| work.arrangement.charge_by(count));
    if !charged {
        work.arrangement_skipped.set(true);
        return None;
    }
    let eps_cut = tolerance.max(EPS_CUT_MM);
    let bounds = curves
        .iter()
        .map(|curve| arrangement_focus_bounds(curve))
        .collect::<Vec<_>>();
    let kinds = curves
        .iter()
        .map(|curve| ArrangementCurveKind::of(curve))
        .collect::<Vec<_>>();
    let mut detached = curves.iter().map(|_| true).collect::<Vec<_>>();
    let mut met = Vec::new();
    for (index, curve) in curves.iter().enumerate() {
        for (other, other_curve) in curves.iter().enumerate().skip(index + 1) {
            let apart = bounds[index]
                .zip(bounds[other])
                .is_some_and(|(left, right)| !bounds_meet(left, right, eps_cut));
            if apart
                || !(detached[index] || detached[other])
                || entities_share_carrier(&[*curve, *other_curve], eps_cut)
            {
                continue;
            }
            let (Some(left), Some(right)) = (&kinds[index], &kinds[other]) else {
                continue;
            };
            if !left.meet(right, eps_cut, &mut met) {
                return None;
            }
            if met.drain(..).next().is_some() {
                detached[index] = false;
                detached[other] = false;
            }
        }
    }
    Some(detached)
}
