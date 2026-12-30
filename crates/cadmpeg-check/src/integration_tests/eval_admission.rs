// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::test_support::evaluation_work::doubling_model;

#[test]
fn validation_reports_a_capped_endpoint_evaluation_as_skipped() {
    let (ir, _) = doubling_model(16);
    let report = crate::validate::validate_neutral(&ir).unwrap();
    assert!(report.findings.iter().any(|finding| {
        finding.severity == cadmpeg_ir::report::Severity::Warning
            && finding.message.contains("MAX_MODEL_EVALUATION_WORK")
    }));
    let names = |entity: &str| {
        report
            .findings
            .iter()
            .any(|finding| finding.entity.as_deref() == Some(entity))
    };
    assert!(names("test:model:procedural#curve-15"));
    assert!(!names("test:model:procedural#curve-16"));
}
