// SPDX-License-Identifier: Apache-2.0
//! The design root: every type written, read back strictly, and written
//! again; the wire forms §2.5 states for them; and the `design` home of a
//! document.

use cadmpeg_ir::test_support::design_root as root;

#[test]
fn a_design_record_shares_an_id_with_a_record_of_another_home() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.as_str().to_owned();
    let mut restated = root::features().remove(1);
    restated.id = cadmpeg_ir::design::ids::FeatureId::try_from(body).unwrap();
    ir.design.features.push(restated);
    let report = crate::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report.findings.iter().any(|finding| {
            finding.check == cadmpeg_ir::report::check::Check::Identity
                || finding.message.contains("not unique")
        }),
        "{:#?}",
        report.findings
    );
}
