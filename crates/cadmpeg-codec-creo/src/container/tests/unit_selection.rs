// SPDX-License-Identifier: Apache-2.0
use super::super::{binary_principal_unit_in_sections, scan_sections, BinaryUnitSelection};

fn select_from_sections(sections: &[(&str, Vec<u8>)]) -> BinaryUnitSelection {
    let bytes = crate::test_support::build_prt("test", sections);
    let parsed = scan_sections(&bytes, 0).expect("scan fixture sections");
    binary_principal_unit_in_sections(&parsed)
}

#[test]
fn binary_units_ignore_opaque_section_stray_bytes() {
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
    assert_eq!(
        scan.framing.principal_unit,
        Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond)
    );
}

#[test]
fn binary_units_opaque_section_alone_selects_unit() {
    let bytes = crate::test_support::build_prt(
        "test",
        &[("Auxiliary", b"_principal_sys_units_id\0\x36".to_vec())],
    );
    let scan = super::super::scan_bytes_ok(bytes);
    assert_eq!(
        scan.framing.principal_unit,
        Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond)
    );
}

#[test]
fn binary_units_disagreeing_opaque_sections_select_no_unit() {
    let bytes = crate::test_support::build_prt(
        "test",
        &[
            ("AuxiliaryA", b"_principal_sys_units_id\0\x33".to_vec()),
            ("AuxiliaryB", b"_principal_sys_units_id\0\x36".to_vec()),
        ],
    );
    let scan = super::super::scan_bytes_ok(bytes);
    assert_eq!(scan.framing.principal_unit, None);
}

#[test]
fn binary_units_reject_conflicting_non_opaque_declarations() {
    let bytes = crate::test_support::build_prt(
        "test",
        &[
            ("BasicData", b"_principal_sys_units_id\0\x33".to_vec()),
            ("VisibGeom", b"_principal_sys_units_id\0\x36".to_vec()),
        ],
    );
    let scan = super::super::scan_bytes_ok(bytes);
    assert_eq!(scan.framing.principal_unit, None);
}

#[test]
fn binary_units_compare_complete_compact_references() {
    assert_eq!(
        select_from_sections(&[(
            "BasicData",
            b"_principal_sys_units_id\0\xa7\x10 _principal_sys_units_id\0\xa7\x11".to_vec()
        )]),
        BinaryUnitSelection::Conflicting
    );
    assert_eq!(
        select_from_sections(&[(
            "BasicData",
            b"_principal_sys_units_id\0\xa7\x10 _principal_sys_units_id\0\xa7\x10".to_vec()
        )]),
        BinaryUnitSelection::Unsupported
    );
    assert_eq!(
        select_from_sections(&[(
            "BasicData",
            b"_principal_sys_units_id\0\x32 _principal_sys_units_id\0\xa7\x10".to_vec()
        )]),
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
