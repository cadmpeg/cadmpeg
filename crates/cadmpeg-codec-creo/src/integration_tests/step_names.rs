// SPDX-License-Identifier: Apache-2.0
use crate::loss::CreoLossCode;
use crate::test_support::datum_steps::{curve_group, datum_row};
use crate::test_support::{build_prt, decode_prt, test_design as design};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::CadIr;

const DESIGNATED_AREA_ROW: &[u8] = b"\x07\x90\x00\x00\xe6\xe3\xf6\x84\xda\xe1\x00\xe3";

/// A reference list of feature 7 with one entry for each name.
fn names(class: u8, named: &[(u8, &[u8])]) -> Vec<u8> {
    let count = u8::try_from(named.len()).expect("a small list");
    let mut list = vec![0xe3, 0x07, 0xf6, 0xf8, count, 0xf7, class, 0xfb, 0xe3, 0xf7];
    list.push(class + 1);
    for (id, (feature, name)) in (0x20..).zip(named) {
        list.extend([id, 0x05, *feature]);
        list.extend_from_slice(name);
        list.extend([0x00, id, id, 0x00, 0xf8, 0x01, id, 0xe3]);
    }
    list
}

fn part(list: Vec<u8>) -> Vec<u8> {
    let rows = [datum_row(3, 949), vec![0xe3], DESIGNATED_AREA_ROW.to_vec()].concat();
    build_prt(
        "names",
        &[
            ("AllFeatur", rows),
            ("ActEntity", curve_group(3)),
            ("MdlRefInfo", list),
        ],
    )
}

fn step_name(ir: &CadIr, feature: u32) -> Option<&str> {
    design::feature(ir, feature).name.as_deref()
}

fn charged(result: &DecodeResult, code: CreoLossCode) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|note| note.code == code.kind())
        .count()
}

#[test]
fn every_listed_feature_gives_its_step_a_name() {
    let result = decode_prt(&part(names(
        0x2d,
        &[(3, b"Sketch 17"), (7, b"Area 1"), (9, b"Extrude 1")],
    )));
    assert_eq!(step_name(result.ir(), 3), Some("Sketch 17"));
    assert_eq!(step_name(result.ir(), 7), Some("Area 1"));
    assert!(design::find_feature(result.ir(), 9).is_none());
    for code in [
        CreoLossCode::FeatureReferenceNamesDiffer,
        CreoLossCode::ReferenceListIncomplete,
    ] {
        assert_eq!(charged(&result, code), 0);
    }
}

#[test]
fn two_holes_of_one_feature_group_keep_their_own_names() {
    let result = decode_prt(&part(names(
        0x2d,
        &[(3, b"Hole 2 [1]"), (7, b"Hole 2 [2]")],
    )));
    assert_eq!(step_name(result.ir(), 3), Some("Hole 2 [1]"));
    assert_eq!(step_name(result.ir(), 7), Some("Hole 2 [2]"));
}

#[test]
fn a_list_that_breaks_off_is_reported_and_names_the_steps_before_the_break() {
    let mut list = names(0x2d, &[(3, b"Sketch 17"), (7, b"Area 1")]);
    let first_close = list
        .windows(b"Area 1\0".len())
        .position(|window| window == b"Area 1\0")
        .expect("the second name")
        + b"Area 1\0".len();
    *list.get_mut(first_close).expect("the closing identifier") = 0x22;
    let result = decode_prt(&part(list));
    assert_eq!(step_name(result.ir(), 3), Some("Sketch 17"));
    assert_eq!(step_name(result.ir(), 7), None);
    assert_eq!(charged(&result, CreoLossCode::ReferenceListIncomplete), 1);
}

#[test]
fn names_that_disagree_leave_the_step_unnamed() {
    let result = decode_prt(&part(names(
        0x2d,
        &[
            (3, b"Sketch 3"),
            (3, b"CIRCLES"),
            (7, b"Area"),
            (7, b"Area"),
        ],
    )));
    assert_eq!(step_name(result.ir(), 3), None);
    assert_eq!(step_name(result.ir(), 7), Some("Area"));
    assert_eq!(
        charged(&result, CreoLossCode::FeatureReferenceNamesDiffer),
        1
    );
}

#[test]
fn names_that_disagree_charge_nothing_without_an_unnamed_step() {
    let result = decode_prt(&build_prt(
        "names",
        &[
            ("MdlStatus", b"Future Feature id 40\0".to_vec()),
            (
                "MdlRefInfo",
                names(0x2d, &[(40, b"A"), (40, b"B"), (41, b"C"), (41, b"D")]),
            ),
        ],
    ));
    assert_eq!(step_name(result.ir(), 40), Some("Future Feature id 40"));
    assert_eq!(
        charged(&result, CreoLossCode::FeatureReferenceNamesDiffer),
        0
    );
}

#[test]
fn a_name_that_is_not_utf8_keeps_replacement_characters() {
    let result = decode_prt(&part(names(0x2d, &[(3, b"Skizze \xff")])));
    assert_eq!(step_name(result.ir(), 3), Some("Skizze \u{fffd}"));
}

#[test]
fn the_name_of_the_operation_state_precedes_the_reference_name() {
    for (states, expected) in [
        (b"Future Feature id 40\0".to_vec(), "Future Feature id 40"),
        (b"Future Feature id 40\0".repeat(2), "Renamed"),
    ] {
        let result = decode_prt(&build_prt(
            "names",
            &[
                ("MdlStatus", states),
                ("MdlRefInfo", names(0x2d, &[(40, b"Renamed")])),
            ],
        ));
        assert_eq!(step_name(result.ir(), 40), Some(expected));
    }
}

#[test]
fn a_display_name_admits_no_row() {
    for (class, admits) in [(0x2d, false), (0x70, true)] {
        let result = decode_prt(&build_prt(
            "names",
            &[
                ("AllFeatur", datum_row(3, 926)),
                ("MdlRefInfo", names(class, &[(3, b"A_1")])),
            ],
        ));
        assert_eq!(design::find_feature(result.ir(), 3).is_some(), admits);
    }
}

pub(super) fn nist_ctc_01_steps_have_their_stored_names(ir: &CadIr) {
    for (feature, name) in [
        (103, "Extrude 1"),
        (857, "Round 1"),
        (1216, "Round 3"),
        (2078, "Hole 2 [1]"),
        (2108, "Hole 2 [2]"),
        (2233, "Extrude 3"),
    ] {
        assert_eq!(step_name(ir, feature), Some(name), "feature {feature}");
    }
    assert_eq!(step_name(ir, 1042), None);
}
