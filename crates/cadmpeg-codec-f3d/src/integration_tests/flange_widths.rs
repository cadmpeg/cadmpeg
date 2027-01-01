// SPDX-License-Identifier: Apache-2.0
//! The width that a design states for a version-3 edge flange.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{pick_records, scalar, sole_operation, wire};
use crate::test_support::flange_width_fixture::{f3d_with_flange_width, Width, EDGE_MEMBER};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

fn decoded(version: u32, width: Width) -> (Value, Value, bool) {
    let bytes = f3d_with_flange_width(&synthetic_geometry_smbh(), version, width);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let losses = &result.report().losses;
    let assumed = losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::EdgeWidthFromMiddleAssumed.kind());
    let ir = wire(result.ir());
    let flange = sole_operation(&ir, "sheet_metal", losses)["kind"]["value"].clone();
    (ir, flange, assumed)
}

#[test]
fn a_symmetric_flange_is_twice_as_wide_as_its_distance() {
    let (ir, flange, assumed) = decoded(3, Width::Symmetric(4.5));
    let width = &flange["width"];
    assert_eq!(width["kind"], "centered", "{flange}");
    assert!((scalar(&ir, &width["value"]["width"]) - 9.0).abs() < 1e-9);
    assert_eq!(flange["position"], "at_edge");
    assert!(assumed);
}

#[test]
fn a_two_sided_flange_is_measured_from_the_middle_of_its_edge() {
    for (sides, width, reversed) in [([12.0, -5.0], 7.0, false), ([-5.0, 2.0], 3.0, true)] {
        let (ir, flange, assumed) = decoded(3, Width::TwoSides(sides));
        let stated = &flange["width"];
        assert_eq!(stated["kind"], "from_reference", "{flange}");
        let stated = &stated["value"];
        let edge = &stated["from"]["inputs"][0];
        assert_eq!(
            pick_records(&edge["reference"]["value"]),
            [[u64::from(EDGE_MEMBER)]]
        );
        assert_eq!(edge["role"]["relation"]["kind"], "midway", "{edge}");
        assert!(edge["value"].is_null(), "{edge}");
        assert_eq!(stated["offset"]["kind"], "negated", "{stated}");
        assert!((scalar(&ir, &stated["offset"]) + sides[0]).abs() < 1e-9);
        assert!((scalar(&ir, &stated["width"]) - width).abs() < 1e-9);
        assert_eq!(stated["reversed"], reversed);
        assert!(assumed);
    }
}

#[test]
fn a_version_three_flange_without_a_distance_spans_its_edge() {
    let (_, flange, assumed) = decoded(3, Width::FullEdge);
    assert_eq!(flange["width"]["kind"], "full", "{flange}");
    assert!(!assumed);
}

#[test]
fn a_version_without_the_padding_of_its_side_block_states_no_width() {
    for version in [4, 7] {
        let (_, flange, assumed) = decoded(version, Width::Symmetric(4.5));
        assert!(flange["width"].is_null(), "{flange}");
        assert!(!assumed);
    }
}
