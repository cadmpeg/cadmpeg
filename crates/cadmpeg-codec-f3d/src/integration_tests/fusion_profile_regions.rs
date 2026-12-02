// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves whose Extrudes select regions through nested
//! profile-region selections. Fusion reported the selected profiles of each.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

/// The decoded IR of a corpus file as JSON, after checking that the neutral
/// model validates.
fn decoded(bytes: &[u8]) -> serde_json::Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The hole count of each region that the Extrude named `name` selects.
fn region_holes(bytes: &[u8], name: &str) -> Vec<usize> {
    let ir = decoded(bytes);
    let extrude = operation(feature(&ir, name), "extrude");
    picks(&extrude["profile"])
        .iter()
        .map(|pick| {
            let target = &pick["target"];
            assert_eq!(target["kind"], "sketch_region", "{name}: {pick}");
            rows(&target["value"]["region"]["holes"]).len()
        })
        .collect()
}

#[test]
fn each_selected_profile_of_a_fusion_extrude_is_one_region() {
    let cases: [(&[u8], &str, &[usize]); 4] = [
        // One region that is one face of the sketch arrangement.
        (
            include_bytes!("../../../../corpus/f3d/region_A.f3d"),
            "Extrude1",
            &[0],
        ),
        // One selected region of two arrangement faces: Fusion selects two profiles.
        (
            include_bytes!("../../../../corpus/f3d/region_B.f3d"),
            "Extrude1",
            &[0, 0],
        ),
        // Two separate regions.
        (
            include_bytes!("../../../../corpus/f3d/region_D.f3d"),
            "Extrude1",
            &[0, 0],
        ),
        // Three of the five profiles of one sketch.
        (
            include_bytes!("../../../../corpus/f3d/strip_cut.f3d"),
            "Extrude2",
            &[0, 0, 0],
        ),
    ];
    for (bytes, name, holes) in cases {
        assert_eq!(region_holes(bytes, name), holes, "{name}");
    }
}

/// The selected region and its hole in the decoded feature.
#[test]
fn a_selected_region_with_a_hole_keeps_its_hole() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!("../../../../corpus/f3d/region_C.f3d")),
            &DecodeOptions::default(),
        )
        .expect("decode");
    let ir = cadmpeg_test_support::wire::in_memory_json(result.ir());
    let feature = ir["model"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == "Extrude1")
        .unwrap();
    let profile = &feature["definition"]["value"]["value"]["profile"]["value"];
    assert_eq!(profile["kind"], "sketch_regions");
    let regions = profile["value"]["regions"].as_array().unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0]["hole_boundaries"].as_array().unwrap().len(), 1);
}
