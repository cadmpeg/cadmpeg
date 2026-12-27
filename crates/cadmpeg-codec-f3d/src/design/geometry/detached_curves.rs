// SPDX-License-Identifier: Apache-2.0
//! Find the curves of a sketch that no other curve meets.

use super::{entities_share_carrier, near_pairs, ArrangementCurveKind, ProfileGeometryWork};
use crate::design::sketches::SketchEntity;
use cadmpeg_ir::design::regions::EPS_CUT_MM;

pub(crate) fn detached_curves(
    curves: &[&SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
) -> Option<Vec<bool>> {
    let eps_cut = tolerance.max(EPS_CUT_MM);
    let bounds = curves
        .iter()
        .map(|curve| curve.geometry.curve()?.bounds())
        .collect::<Vec<_>>();
    let kinds = curves
        .iter()
        .map(|curve| ArrangementCurveKind::of(curve))
        .collect::<Vec<_>>();
    let mut detached = curves.iter().map(|_| true).collect::<Vec<_>>();
    let mut met = Vec::new();
    for (index, other) in near_pairs(&bounds, eps_cut, work)? {
        if !(detached[index] || detached[other])
            || entities_share_carrier(&[curves[index], curves[other]], eps_cut)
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
    Some(detached)
}
