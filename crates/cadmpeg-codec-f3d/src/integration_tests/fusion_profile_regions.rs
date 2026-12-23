// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves whose Extrudes select regions through nested
//! profile-region selections. Fusion reported the selected profiles of each.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

/// The decoded IR of a corpus file as JSON, after checking that the neutral
/// model validates.
fn decoded(bytes: &[u8]) -> serde_json::Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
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
    assert_eq!(
        region_holes(
            include_bytes!("../../../../corpus/f3d/region_C.f3d"),
            "Extrude1",
        ),
        [1],
    );
}

/// The profile of the Extrude is the top face of a box and a circle beside it.
#[test]
fn an_extrude_of_a_body_face_and_a_sketch_region_names_both() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_face_and_region.f3d");
    let ir = decoded(bytes);
    let extrude = operation(feature(&ir, "Extrude2"), "extrude");
    let [face, region] = picks(&extrude["profile"]) else {
        panic!("two profile picks: {extrude}");
    };
    let surface = &face["witness"]["surface"];
    assert_eq!(surface["kind"], "plane", "{face}");
    assert_eq!(surface["normal"]["z"], 1.0, "{face}");
    assert_eq!(surface["origin"]["z"], 10.0, "{face}");
    let [resolved] = rows(&face["resolved"]) else {
        panic!("one resolved face: {face}");
    };
    assert_eq!(resolved["kind"], "face", "{face}");
    assert_eq!(region["target"]["kind"], "sketch_region", "{region}");
    let outer = rows(&region["target"]["value"]["region"]["outer"]);
    assert_eq!(outer.len(), 1, "{region}");
}

/// Fusion lists these profiles of each Extrude, and the volume of its body is
/// their area times the distance.
#[test]
fn the_stored_rings_of_a_fusion_extrude_state_its_profiles_without_an_assumption() {
    let cases: [(&[u8], &[usize]); 2] = [
        // The Sketch gained a circle around the hole of the picked region.
        (
            include_bytes!("../../../../corpus/f3d/region_loop_added_later.f3d"),
            &[1, 1],
        ),
        // Three of the four cells of a rectangle.
        (
            include_bytes!("../../../../corpus/f3d/region_three_of_four_cells.f3d"),
            &[0, 0, 0],
        ),
    ];
    for (bytes, holes) in cases {
        assert_eq!(region_holes(bytes, "Extrude1"), holes);
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
        for code in [
            F3dLossCode::FeatureProfileRegionDivisionAssumed,
            F3dLossCode::FeatureProfileRegionUnresolved,
        ] {
            assert!(
                !result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code == code.kind()),
                "{code:?}"
            );
        }
    }
}
