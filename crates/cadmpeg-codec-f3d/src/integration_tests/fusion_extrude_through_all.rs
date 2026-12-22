// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Extrudes through all material and to a body.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, wire};
use crate::F3dCodec;

/// The start and end kinds of `Extrude2`.
fn ends(bytes: &[u8]) -> [String; 2] {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = wire(result.ir());
    let extrude = operation(feature(&ir, "Extrude2"), "extrude").clone();
    let span = &extrude["span"];
    assert_eq!(span["kind"], "between", "{extrude}");
    ["start", "end"].map(|side| {
        span[side]["kind"]
            .as_str()
            .unwrap_or_else(|| panic!("{side}: {extrude}"))
            .to_owned()
    })
}

/// The participant body group is reference 4 of the first Extrude scope and
/// reference 5 of the second.
#[test]
fn a_through_all_cut_extends_through_all() {
    for bytes in [
        &include_bytes!("../../../../corpus/f3d/extrude_cut_through_all.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/extrude_cut_through_all_offset_start.f3d")[..],
    ] {
        assert_eq!(ends(bytes), ["at_origin", "through_all"]);
    }
}

#[test]
fn a_two_sided_cut_extends_through_all_on_each_through_all_side() {
    let both = include_bytes!("../../../../corpus/f3d/extrude_cut_through_all_both_sides.f3d");
    assert_eq!(ends(both), ["through_all", "through_all"]);
    let one = include_bytes!("../../../../corpus/f3d/extrude_cut_distance_and_through_all.f3d");
    let mut kinds = ends(one);
    kinds.sort();
    assert_eq!(kinds, ["amount", "through_all"]);
}

#[test]
fn an_extrude_to_a_body_keeps_its_target() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_to_body.f3d");
    assert_eq!(ends(bytes), ["at_origin", "to_geometry"]);
}
