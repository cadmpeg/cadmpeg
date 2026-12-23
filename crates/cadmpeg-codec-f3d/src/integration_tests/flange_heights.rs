// SPDX-License-Identifier: Apache-2.0
//! The height and the side that a design states for a version-7 edge flange.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{pick_records, rows, scalar, wire};
use crate::test_support::flange_height_fixture::{f3d_with_flange_wall, Wall, TARGET};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

/// The design and the one sheet-metal operation of an edge flange with `wall`.
fn flange(wall: Wall) -> (Value, Value) {
    let bytes = f3d_with_flange_wall(&synthetic_geometry_smbh(), wall);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let findings = cadmpeg_ir::validate_neutral(result.ir()).unwrap().findings;
    assert!(
        findings
            .iter()
            .all(|finding| !finding.message.contains("Flange")),
        "{findings:#?}"
    );
    let ir = wire(result.ir());
    let mut operations = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "sheet_metal");
    let operation = operations
        .next()
        .unwrap_or_else(|| {
            panic!(
                "an edge flange: {} {:#?}",
                ir["design"]["features"],
                result.report().losses
            )
        })
        .clone();
    assert!(operations.next().is_none(), "one edge flange");
    assert_eq!(operation["value"]["kind"]["kind"], "flange", "{operation}");
    (ir, operation["value"].clone())
}

fn assert_distance(ir: &Value, operation: &Value, expected: f64) {
    let height = &operation["kind"]["value"]["height"];
    assert_eq!(height["kind"], "distance", "{height}");
    assert!((scalar(ir, &height["value"]) - expected).abs() < 1e-9);
}

#[test]
fn a_flange_up_to_an_object_states_the_object_and_the_offset() {
    let (ir, operation) = flange(Wall {
        object_offset: Some(3.0),
        ..Wall::default()
    });
    let height = &operation["kind"]["value"]["height"];
    assert_eq!(height["kind"], "up_to", "{height}");
    assert!((scalar(&ir, &height["value"]["offset"]) - 3.0).abs() < 1e-9);
    assert_eq!(
        pick_records(&height["value"]["target"]),
        [[u64::from(TARGET)]]
    );
    assert!(operation["kind"]["value"]["height_datum"].is_null());
    let datum = &operation["native_options"]["f3d:height_datum"];
    assert_eq!(datum["value"]["value"], 2, "{operation}");
}

#[test]
fn a_flange_with_an_offset_and_no_object_states_no_height() {
    let (_, operation) = flange(Wall {
        object_offset: Some(3.0),
        without_target: true,
        ..Wall::default()
    });
    assert!(
        operation["kind"]["value"]["height"].is_null(),
        "{operation}"
    );
}

#[test]
fn a_flange_whose_offset_owner_has_another_role_states_no_height() {
    let (_, operation) = flange(Wall {
        object_offset: Some(3.0),
        other_offset_role: true,
        ..Wall::default()
    });
    assert!(
        operation["kind"]["value"]["height"].is_null(),
        "{operation}"
    );
}

#[test]
fn a_flange_of_a_distance_states_its_height_and_its_flip() {
    for flipped in [false, true] {
        let (ir, operation) = flange(Wall {
            height: 20.0,
            flipped,
            ..Wall::default()
        });
        assert_distance(&ir, &operation, 20.0);
        assert_eq!(operation["kind"]["value"]["position"], "at_edge");
        let flip = &operation["native_options"]["f3d:flange_flipped"];
        if flipped {
            assert_eq!(flip["value"]["value"], true, "{operation}");
        } else {
            assert!(flip.is_null(), "{operation}");
        }
    }
}
