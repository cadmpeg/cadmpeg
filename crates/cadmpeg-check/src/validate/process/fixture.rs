// SPDX-License-Identifier: Apache-2.0
//! A process document that breaks no part 10 rule, and helpers that build
//! and check variations of it.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(super) fn process_findings(ir: &CadIr) -> Vec<Finding> {
    crate::validate::design::fixture::family_findings(
        ir,
        Check::Process,
        super::check_design_and_process,
    )
}

#[track_caller]
pub(super) fn assert_no_process_finding(ir: &CadIr) {
    let findings = process_findings(ir);
    assert!(findings.is_empty(), "{findings:#?}");
}

#[track_caller]
pub(super) fn assert_finding(ir: &CadIr, severity: Severity, rule: &str) {
    let findings = process_findings(ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.severity == severity && finding.rule.as_str() == rule),
        "no process {severity:?} with rule {rule:?} in {findings:#?}"
    );
}

#[track_caller]
pub(super) fn assert_error(ir: &CadIr, rule: &str) {
    assert_finding(ir, Severity::Error, rule);
}
