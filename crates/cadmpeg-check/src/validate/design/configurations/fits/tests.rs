// SPDX-License-Identifier: Apache-2.0

use crate::validate::design::fixture::{assert_finding, design_findings};
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::design::parameter::FitZone;
use cadmpeg_ir::test_support::design::{document, parameter};
use cadmpeg_ir::test_support::designation;

fn fit(fit: FitZone, mate: Option<FitZone>) -> Tolerance {
    Tolerance::Fit {
        fit: designation("H", fit),
        mate: mate.map(|zone| designation("G", zone)),
        deviations: None,
    }
}

#[test]
fn a_parameter_fit_and_its_mate_state_the_other_zone() {
    for (own, mate) in [
        (FitZone::Hole, Some(FitZone::Shaft)),
        (FitZone::Shaft, Some(FitZone::Hole)),
        (FitZone::Hole, None),
    ] {
        let mut ir = document();
        let mut bore = parameter("bore", ValueKind::Quantity(Quantity::LENGTH));
        bore.tolerance = Some(fit(own, mate));
        ir.design.parameters.push(bore);
        let findings = design_findings(&ir);
        assert!(
            !findings
                .iter()
                .any(|finding| finding.rule.as_str() == "design.parameter-fit-mate-state-same-zone"),
            "{findings:#?}"
        );
    }
    for zone in [FitZone::Hole, FitZone::Shaft] {
        let mut ir = document();
        let mut bore = parameter("bore", ValueKind::Quantity(Quantity::LENGTH));
        bore.tolerance = Some(fit(zone, Some(zone)));
        ir.design.parameters.push(bore);
        assert_finding(&ir, "design.parameter-fit-mate-state-same-zone");
    }
}
