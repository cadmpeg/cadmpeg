// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::examples::{directed_subd_sum, unit_cube};

#[test]
fn directed_subd_sum_fixture_round_trips_and_validates() {
    let mut ir = directed_subd_sum().unwrap();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = crate::validate::validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.is_ok(), "{:?}", report.findings);
    let json = ir.to_canonical_json().expect("serialize fixture");
    assert_eq!(CadIr::from_json(&json).expect("parse fixture"), ir);
}

#[test]
fn unit_cube_validates_clean() {
    let ir = unit_cube().expect("valid unit cube fixture");
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(
        report.is_ok(),
        "cube should have no error findings, got: {:?}",
        report.findings
    );
    assert_eq!(report.error_count(), 0);
    assert_eq!(report.warning_count(), 0);
    assert_eq!(report.entity_counts.get("coedges"), Some(&24));
}
