// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::document::CadIr;
use cadmpeg_parasolid::xt::driver::XtStats;

use super::completion_losses;
use crate::loss::SldprtLossCode;

#[test]
fn an_exhausted_completion_phase_charges_the_budget_loss() {
    let ir = CadIr::empty();
    assert!(completion_losses(&ir, &XtStats::default()).is_empty());
    let mut stats = XtStats {
        adaptive_geometry_exhausted: true,
        ..XtStats::default()
    };
    stats.completion.coupled.samples_exhausted = true;
    let losses = completion_losses(&ir, &stats);
    let [note] = losses.as_slice() else {
        panic!("one budget loss");
    };
    assert_eq!(
        note.code,
        SldprtLossCode::GeometryCompletionBudgetExhausted.kind()
    );
    assert_eq!(
        note.message,
        "checks of curves and surfaces against the topology, fits of support UV values through \
         the opposite support surface stopped at the work limit before every carrier completed"
    );
}

#[test]
fn an_incomplete_intersection_lane_charges_a_pcurve_loss() {
    use cadmpeg_parasolid::xt::carrier::support_uv::LaneAttemptStop;
    let ir = cadmpeg_test_support::intersection::unbound_support(false, false);
    let procedural = ir.geometry.procedural_curves[0].id.clone();
    let stats = XtStats {
        lane_attempts: [((procedural, 0), LaneAttemptStop::Unreached)].into(),
        ..XtStats::default()
    };
    let losses = completion_losses(&ir, &stats);
    let [note] = losses.as_slice() else {
        panic!("one lane loss");
    };
    assert_eq!(
        note.code,
        SldprtLossCode::GeometryPcurveNotTransferred.kind()
    );
    assert!(
        note.message
            .starts_with("1 intersection pcurve lane(s) have no certified parameterization"),
        "{}",
        note.message
    );
}
