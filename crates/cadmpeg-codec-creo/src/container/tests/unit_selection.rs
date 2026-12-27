// SPDX-License-Identifier: Apache-2.0
use super::super::{binary_principal_unit, BinaryUnitSelection};

#[test]
fn binary_units_opaque_earlier_declaration_cannot_select_scale() {
    let bytes = crate::test_support::build_prt(
        "test",
        &[
            (
                "Auxiliary",
                b"opaque _principal_sys_units_id\0\x33".to_vec(),
            ),
            ("VisibGeom", b"_principal_sys_units_id\0\x36".to_vec()),
        ],
    );
    let scan = super::super::scan_bytes_ok(bytes);
    assert_eq!(scan.framing.principal_unit, None);
}

#[test]
fn binary_units_compare_complete_compact_references() {
    assert_eq!(
        binary_principal_unit(
            b"_principal_sys_units_id\0\xa7\x10 _principal_sys_units_id\0\xa7\x11"
        ),
        BinaryUnitSelection::Conflicting
    );
    assert_eq!(
        binary_principal_unit(
            b"_principal_sys_units_id\0\xa7\x10 _principal_sys_units_id\0\xa7\x10"
        ),
        BinaryUnitSelection::Unsupported
    );
    assert_eq!(
        binary_principal_unit(b"_principal_sys_units_id\0\x32 _principal_sys_units_id\0\xa7\x10"),
        BinaryUnitSelection::Conflicting
    );
}

#[test]
fn binary_units_ignore_thumbnail_section_selector() {
    let bytes = crate::test_support::build_prt(
        "test",
        &[
            ("BasicData", b"_principal_sys_units_id\0\x36".to_vec()),
            (
                "THMB_IMG_MAIN",
                b"jpeg _principal_sys_units_id\0\x33".to_vec(),
            ),
        ],
    );
    let scan = super::super::scan_bytes_ok(bytes);
    assert_eq!(
        scan.framing.principal_unit,
        Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond)
    );
}
