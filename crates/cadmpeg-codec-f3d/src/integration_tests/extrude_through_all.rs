// SPDX-License-Identifier: Apache-2.0
//! The span that a design states for a cut with through-all sides.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, wire};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::through_all_fixture::{f3d_with_cut, Travel};
use crate::F3dCodec;

const DISTANCE: u32 = 1;
const THROUGH_ALL: u32 = 4;
const ABSENT: (u32, u32) = (0, 0);

const ASSUMED_CONTROL: F3dLossCode = F3dLossCode::FeatureExtrudeSideControlAssumed;
const ASSUMED_ORDINAL: F3dLossCode = F3dLossCode::FeatureExtrudeShapeTargetOrdinalAssumed;

/// The operation of the one `Extrude` of the design.
fn extrude(travel: Travel) -> Value {
    extrude_and_assumptions(travel).0
}

/// The operation of the one `Extrude` of the design, and the sorted codes and
/// messages of the losses that name a reading of its side fields.
fn extrude_and_assumptions(travel: Travel) -> (Value, Vec<(String, String)>) {
    let bytes = f3d_with_cut(&synthetic_geometry_smbh(), travel);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    assert!(
        !rows(&ir["design"]["features"]).is_empty(),
        "the generated design states no feature: {:#?}",
        result.report().losses
    );
    let mut extrudes = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "extrude");
    let extrude = extrudes
        .next()
        .unwrap_or_else(|| panic!("an extrude: {}", ir["design"]["features"]));
    assert!(extrudes.next().is_none(), "one extrude");
    let mut assumptions = result
        .report()
        .losses
        .iter()
        .filter(|loss| [ASSUMED_CONTROL.kind(), ASSUMED_ORDINAL.kind()].contains(&loss.code))
        .map(|loss| (loss.code.local_code().to_owned(), loss.message.clone()))
        .collect::<Vec<_>>();
    assumptions.sort();
    (extrude["value"].clone(), assumptions)
}

fn one_sided(control: u32, taper: bool) -> Travel {
    Travel {
        direction: 1,
        sides: [(THROUGH_ALL, control), ABSENT],
        second_prefix: 0,
        taper,
    }
}

fn assert_ends(extrude: &Value, start: &str, end: &str) {
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    assert_eq!(span["start"]["kind"], start, "{extrude}");
    assert_eq!(span["end"]["kind"], end, "{extrude}");
}

#[test]
fn a_through_all_cut_whose_body_group_is_scope_reference_four_ends_through_all() {
    assert_ends(&extrude(one_sided(2, false)), "at_origin", "through_all");
}

#[test]
fn a_through_all_cut_whose_body_group_is_scope_reference_five_ends_through_all() {
    assert_ends(&extrude(one_sided(2, true)), "at_origin", "through_all");
}

#[test]
fn a_through_all_cut_with_control_word_zero_ends_through_all() {
    assert_ends(&extrude(one_sided(0, false)), "at_origin", "through_all");
}

#[test]
fn a_cut_through_all_on_both_sides_ends_through_all_on_each() {
    let both = Travel {
        direction: 2,
        sides: [(THROUGH_ALL, 2); 2],
        second_prefix: 0,
        taper: false,
    };
    assert_ends(&extrude(both), "through_all", "through_all");
}

#[test]
fn a_cut_with_a_distance_and_a_through_all_side_starts_through_all() {
    let mixed = Travel {
        direction: 2,
        sides: [(DISTANCE, 0), (THROUGH_ALL, 2)],
        second_prefix: 0,
        taper: false,
    };
    let extrude = extrude(mixed);
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    assert_eq!(span["start"]["kind"], "through_all", "{extrude}");
}

/// The literal integer that `extrude` keeps as the native option `name`.
fn option(extrude: &Value, name: &str) -> Option<i64> {
    extrude["native_options"][name]["value"]["value"].as_i64()
}

#[test]
fn a_one_sided_cut_keeps_its_control_word_and_names_both_assumptions() {
    // The body group is scope reference 5 with a taper and 4 without one.
    for (control, taper, expected) in [
        (0, false, vec![]),
        (2, true, vec![(ASSUMED_CONTROL, "DR-4208)")]),
        (
            2,
            false,
            vec![
                (ASSUMED_ORDINAL, "DR-4208A)"),
                (ASSUMED_CONTROL, "DR-4208)"),
            ],
        ),
    ] {
        let (extrude, assumptions) = extrude_and_assumptions(one_sided(control, taper));
        assert_ends(&extrude, "at_origin", "through_all");
        assert_eq!(
            option(&extrude, "f3d:first_side_control"),
            (control != 0).then_some(i64::from(control)),
            "{extrude}"
        );
        assert_eq!(assumptions.len(), expected.len(), "{assumptions:?}");
        for ((code, message), (expected_code, item)) in assumptions.iter().zip(expected) {
            assert_eq!(code, expected_code.kind().local_code());
            assert!(message.contains(item), "{message}");
        }
    }
}

#[test]
fn a_two_sided_cut_keeps_the_control_fields_of_its_second_side() {
    for (second_prefix, control) in [(0, 2), (1, 0), (1, 2)] {
        let (extrude, assumptions) = extrude_and_assumptions(Travel {
            direction: 2,
            sides: [(DISTANCE, 0), (THROUGH_ALL, control)],
            second_prefix,
            taper: false,
        });
        assert_eq!(extrude["span"]["start"]["kind"], "through_all", "{extrude}");
        assert_eq!(option(&extrude, "f3d:first_side_control"), None);
        for (name, value) in [
            ("f3d:second_side_control_prefix", u32::from(second_prefix)),
            ("f3d:second_side_control", control),
        ] {
            assert_eq!(
                option(&extrude, name),
                (value != 0).then_some(i64::from(value)),
                "{extrude}"
            );
        }
        assert_eq!(assumptions.len(), 1, "{assumptions:?}");
        assert_eq!(assumptions[0].0, ASSUMED_CONTROL.kind().local_code());
    }
}
