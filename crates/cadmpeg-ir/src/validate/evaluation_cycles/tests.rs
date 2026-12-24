// SPDX-License-Identifier: Apache-2.0

use super::check_evaluation_cycles;
use crate::index::ModelIndex;
use crate::report::check::Check;
use crate::test_support::evaluation_cycles::cyclic_model;
use crate::validate::{admit, validate_neutral};
use crate::CadIr;

fn cycle_findings(ir: &CadIr) -> Vec<crate::report::check::Finding> {
    let index = ModelIndex::new_model_only(ir);
    let mut findings = Vec::new();
    check_evaluation_cycles(ir, &index, &mut findings);
    findings
}

#[test]
fn validation_reports_a_malformed_curve_surface_reference_cycle() {
    let (ir, curve, surface) = cyclic_model();
    let expected = format!("malformed curve/surface reference cycle: {curve}, {surface}");
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.findings.iter().any(|finding| {
        finding.check == Check::ReferentialIntegrity && finding.message == expected
    }));
    assert!(!admit::admit(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        admit::DRAFT_CORE
    )
    .expect("admit the model")
    .is_ok());
}

#[test]
fn cycle_check_reports_one_cycle_for_repeated_carrier_rows() {
    let (mut ir, curve, surface) = cyclic_model();
    ir.geometry.curves.push(ir.geometry.curves[0].clone());
    let findings = cycle_findings(&ir);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].check, Check::ReferentialIntegrity);
    assert_eq!(findings[0].entity.as_deref(), Some(curve.as_str()));
    assert_eq!(findings[0].related, vec![surface.as_str()]);
    assert_eq!(
        findings[0].message,
        format!("malformed curve/surface reference cycle: {curve}, {surface}")
    );
}

#[test]
fn cycle_check_finds_no_cycle_among_solved_carriers() {
    let mut ir = crate::examples::unit_cube().expect("cube fixture");
    let point = ir.geometry.points[0].clone();
    ir.geometry.points.extend(std::iter::repeat_n(point, 1_024));
    assert!(cycle_findings(&ir).is_empty());
}

#[test]
fn cycle_check_finds_cycles_among_many_unrelated_points() {
    let (mut ir, curve, surface) = cyclic_model();
    let cube = crate::examples::unit_cube().expect("cube fixture");
    ir.geometry
        .points
        .extend(std::iter::repeat_n(cube.geometry.points[0].clone(), 1_024));
    let findings = cycle_findings(&ir);
    assert_eq!(
        findings
            .iter()
            .map(|finding| finding.message.as_str())
            .collect::<Vec<_>>(),
        [format!("malformed curve/surface reference cycle: {curve}, {surface}").as_str()]
    );
}
