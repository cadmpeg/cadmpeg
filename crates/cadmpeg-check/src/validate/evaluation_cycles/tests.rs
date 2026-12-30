// SPDX-License-Identifier: Apache-2.0

use super::check_evaluation_cycles;
use crate::validate::{admit, validate_neutral};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::test_support::evaluation_cycles::cyclic_model;
use cadmpeg_ir::CadIr;

fn cycle_findings(ir: &CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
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
