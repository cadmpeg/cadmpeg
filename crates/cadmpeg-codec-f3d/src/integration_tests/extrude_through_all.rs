// SPDX-License-Identifier: Apache-2.0
//! The span that a design states for a cut with through-all sides.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{rows, wire};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::through_all_fixture::{f3d_with_cut, Travel};
use crate::F3dCodec;

const DISTANCE: u32 = 1;
const THROUGH_ALL: u32 = 4;
const ABSENT: (u32, u32) = (0, 0);

/// The operation of the one `Extrude` of the design.
fn extrude(travel: Travel) -> Value {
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
    extrude["value"].clone()
}

fn one_sided(control: u32, taper: bool) -> Travel {
    Travel {
        direction: 1,
        sides: [(THROUGH_ALL, control), ABSENT],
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
        taper: false,
    };
    assert_ends(&extrude(both), "through_all", "through_all");
}

#[test]
fn a_cut_with_a_distance_and_a_through_all_side_starts_through_all() {
    let mixed = Travel {
        direction: 2,
        sides: [(DISTANCE, 0), (THROUGH_ALL, 2)],
        taper: false,
    };
    let extrude = extrude(mixed);
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    assert_eq!(span["start"]["kind"], "through_all", "{extrude}");
}
