// SPDX-License-Identifier: Apache-2.0

#[test]
fn missing_reference_finding_keeps_message_entity_and_check() {
    let mut findings = Vec::new();
    super::super::ref_error(
        &mut findings,
        "test:model:feature#owner",
        format_args!("historical {}", "face"),
        "test:model:face#missing",
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].check,
        crate::report::check::Check::ReferentialIntegrity
    );
    assert_eq!(
        findings[0].message,
        "references missing historical face `test:model:face#missing`"
    );
    for finding in findings {
        assert_eq!(finding.entity.as_deref(), Some("test:model:feature#owner"));
        assert_eq!(finding.severity, crate::report::Severity::Error);
    }
}
