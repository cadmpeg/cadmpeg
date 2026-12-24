// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves whose Extrudes select regions through nested
//! profile-region selections. Fusion reported the selected profiles of each.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

/// Tolerance in millimetres for one node of a region boundary.
const NODE_TOLERANCE_MM: f64 = 1.0e-6;

/// Tolerance in square millimetres for the area of a region.
const AREA_TOLERANCE_MM2: f64 = 1.0e-6;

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

/// Whether the decode of a corpus file reports `code`.
fn charged(bytes: &[u8], code: F3dLossCode) -> bool {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file")
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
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

#[test]
fn a_whole_ellipse_is_the_region_of_its_extrude() {
    let bytes = include_bytes!("../../../../corpus/f3d/region_ellipse.f3d");
    let ir = decoded(bytes);
    let extrude = operation(feature(&ir, "Extrude1"), "extrude");
    let [pick] = picks(&extrude["profile"]) else {
        panic!("one profile pick: {extrude}");
    };
    assert_eq!(pick["target"]["kind"], "sketch_region", "{pick}");
    let region = &pick["target"]["value"]["region"];
    assert_eq!(rows(&region["outer"]).len(), 1, "{pick}");
    assert_eq!(rows(&region["holes"]).len(), 0, "{pick}");
    assert!(!charged(bytes, F3dLossCode::FeatureProfileRegionUnresolved));
}

/// Each operand of the Extrude selects one square, each on a Sketch of its own.
#[test]
fn an_extrude_takes_the_regions_of_two_sketches() {
    let bytes = include_bytes!("../../../../corpus/f3d/region_two_sketches.f3d");
    let ir = decoded(bytes);
    let extrude = operation(feature(&ir, "Extrude1"), "extrude");
    let [first, second] = picks(&extrude["profile"]) else {
        panic!("two profile picks: {extrude}");
    };
    for pick in [first, second] {
        assert_eq!(pick["target"]["kind"], "sketch_region", "{pick}");
        let outer = rows(&pick["target"]["value"]["region"]["outer"]);
        assert_eq!(outer.len(), 4, "{pick}");
    }
    for (pick, sketch) in [(first, "T"), (second, "U")] {
        let named = operation(feature(&ir, sketch), "sketch");
        assert_eq!(&pick["target"]["value"]["sketch"], named, "{pick}");
    }
    assert!(charged(
        bytes,
        F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed
    ));
    assert!(!charged(
        bytes,
        F3dLossCode::FeatureExtrudeProfileGroupNative
    ));
}

/// A sketch point of the wire form.
fn point(value: &serde_json::Value) -> [f64; 2] {
    ["u", "v"].map(|axis| value[axis].as_f64().expect("sketch coordinate"))
}

/// The ends of the line or line fragment that a boundary use names.
fn line_ends(ir: &serde_json::Value, boundary_use: &serde_json::Value) -> [[f64; 2]; 2] {
    if let [start, end] = rows(&boundary_use["fragment"]["ends"]) {
        return [point(start), point(end)];
    }
    let entity = rows(&ir["design"]["sketch_entities"])
        .iter()
        .find(|entity| entity["id"] == boundary_use["entity"])
        .expect("sketch entity");
    let value = &entity["definition"]["value"];
    let curve = value.get("solved").unwrap_or(value);
    assert_eq!(curve["kind"], "line", "{entity}");
    [
        point(&curve["value"]["start"]),
        point(&curve["value"]["end"]),
    ]
}

/// The area inside a ring of lines.
fn ring_area(ir: &serde_json::Value, ring: &serde_json::Value) -> f64 {
    let meet = |left: [f64; 2], right: [f64; 2]| {
        (left[0] - right[0]).hypot(left[1] - right[1]) <= NODE_TOLERANCE_MM
    };
    let mut lines = rows(ring)
        .iter()
        .map(|boundary_use| line_ends(ir, boundary_use))
        .collect::<Vec<_>>();
    let [start, mut at] = lines.pop().expect("a boundary use");
    let mut doubled = start[0] * at[1] - at[0] * start[1];
    while !lines.is_empty() {
        let next = lines
            .iter()
            .position(|[from, to]| meet(*from, at) || meet(*to, at))
            .expect("the ring goes on");
        let [from, to] = lines.swap_remove(next);
        let end = if meet(from, at) { to } else { from };
        doubled += at[0] * end[1] - end[0] * at[1];
        at = end;
    }
    assert!(meet(at, start), "the ring closes");
    doubled.abs() / 2.0
}

/// Fusion lists these profile areas for each Extrude.
#[test]
fn the_regions_of_a_fusion_extrude_have_the_areas_of_its_profiles() {
    let cases: [(&[u8], &[f64], bool); 2] = [
        // Two more lines run along the bottom side of a divided rectangle.
        (
            include_bytes!("../../../../corpus/f3d/region_overlapping_lines.f3d"),
            &[80.0, 120.0],
            true,
        ),
        // A line joins the two holes.
        (
            include_bytes!("../../../../corpus/f3d/region_two_holes_joined_by_line.f3d"),
            &[380.0],
            false,
        ),
    ];
    for (bytes, expected, coincident) in cases {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
        let ir = wire(result.ir());
        let extrude = operation(feature(&ir, "Ext"), "extrude");
        let mut areas = picks(&extrude["profile"])
            .iter()
            .map(|pick| {
                assert_eq!(pick["target"]["kind"], "sketch_region", "{pick}");
                let region = &pick["target"]["value"]["region"];
                let holes = rows(&region["holes"])
                    .iter()
                    .map(|hole| ring_area(&ir, hole))
                    .sum::<f64>();
                ring_area(&ir, &region["outer"]) - holes
            })
            .collect::<Vec<_>>();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), expected.len(), "{areas:?}");
        for (area, expected) in areas.iter().zip(expected) {
            assert!((area - expected).abs() <= AREA_TOLERANCE_MM2, "{areas:?}");
        }
        for (code, charged) in [
            (
                F3dLossCode::FeatureProfileCoincidentDirectionAssumed,
                coincident,
            ),
            (F3dLossCode::FeatureProfileRegionDivisionAssumed, false),
            (F3dLossCode::FeatureProfileRegionUnresolved, false),
        ] {
            assert_eq!(
                result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code == code.kind()),
                charged,
                "{code:?}"
            );
        }
    }
}
