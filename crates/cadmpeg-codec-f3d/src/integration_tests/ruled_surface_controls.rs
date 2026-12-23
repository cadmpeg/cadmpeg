// SPDX-License-Identifier: Apache-2.0
//! The type, the corners, the reference face and the direction that a design
//! states for a ruled surface.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, wire};
use crate::test_support::ruled_surface_fixture::{f3d_with_ruled_surface, Controls};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const TANGENT: u32 = 1;
const DIRECTION: u32 = 2;

/// The operation of the one ruled surface of the design.
fn ruled(controls: Controls) -> Value {
    decoded(controls).0
}

/// The operation of the one ruled surface, and whether the decode charges the
/// presence byte of its header.
fn decoded(controls: Controls) -> (Value, bool) {
    let bytes = f3d_with_ruled_surface(&synthetic_geometry_smbh(), controls);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    assert!(
        !rows(&ir["design"]["features"]).is_empty(),
        "the generated design states no feature: {:#?}",
        result.report().losses
    );
    let mut sweeps = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "implicit_sweep");
    let sweep = sweeps
        .next()
        .unwrap_or_else(|| panic!("a ruled surface: {}", ir["design"]["features"]));
    assert!(sweeps.next().is_none(), "one ruled surface");
    let assumed = result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::SurfaceRuledHeaderAssumed.kind());
    (sweep["value"].clone(), assumed)
}

/// The relation to the support faces, the corners, and whether the opposite
/// face is the reference.
fn assert_surface(ruled: &Value, from: &str, corner: &str, alternate: bool) {
    let mode = &ruled["section"]["value"]["mode"];
    assert_eq!(mode["kind"], "surface", "{ruled}");
    assert_eq!(mode["value"]["from"], from, "{ruled}");
    assert_eq!(ruled["corner"]["kind"], corner, "{ruled}");
    assert_eq!(
        mode["value"]["reference"]["alternate"]["value"], alternate,
        "{ruled}"
    );
}

#[test]
fn a_normal_ruled_surface_has_round_corners_and_the_first_face() {
    let ruled = ruled(Controls::default());
    assert_surface(&ruled, "normal", "round", false);
}

#[test]
fn a_tangent_ruled_surface_is_tangent_with_round_corners() {
    let ruled = ruled(Controls {
        ruled_type: TANGENT,
        ..Controls::default()
    });
    assert_surface(&ruled, "tangent", "round", false);
}

#[test]
fn a_mitered_ruled_surface_states_its_corners() {
    let ruled = ruled(Controls {
        mitered_corner: true,
        ..Controls::default()
    });
    assert_surface(&ruled, "normal", "mitre", false);
}

#[test]
fn a_ruled_surface_from_the_opposite_face_states_it() {
    let ruled = ruled(Controls {
        alternate_face: true,
        ..Controls::default()
    });
    assert_surface(&ruled, "normal", "round", true);
}

#[test]
fn a_header_without_a_property_block_charges_its_assumed_end() {
    for no_property_block in [false, true] {
        let (ruled, assumed) = decoded(Controls {
            no_property_block,
            ruled_type: TANGENT,
            ..Controls::default()
        });
        assert_surface(&ruled, "tangent", "round", false);
        assert_eq!(assumed, no_property_block);
    }
}

#[test]
fn a_header_with_another_presence_byte_keeps_the_type_and_charges_the_byte() {
    for (property_flag, charged) in [(0, true), (1, false), (2, true)] {
        for (ruled_type, from) in [(0, "normal"), (TANGENT, "tangent")] {
            let (ruled, assumed) = decoded(Controls {
                property_flag: Some(property_flag),
                ruled_type,
                ..Controls::default()
            });
            assert_surface(&ruled, from, "round", false);
            assert_eq!(assumed, charged, "presence byte {property_flag}");
        }
    }
}

#[test]
fn a_guid_that_is_not_the_null_guid_stays_a_native_option() {
    const GUID: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let held = |guid| {
        let ruled = ruled(Controls {
            guid,
            ..Controls::default()
        });
        ruled["native_options"].to_string().contains(GUID)
    };
    assert!(held(Some(GUID)));
    assert!(!held(None));
}

#[test]
fn a_ruled_surface_along_a_direction_states_its_unit_vector() {
    let ruled = ruled(Controls {
        ruled_type: DIRECTION,
        direction: Some([0.0, 0.0, 2.5]),
        ..Controls::default()
    });
    let mode = &ruled["section"]["value"]["mode"];
    assert_eq!(mode["kind"], "direction", "{ruled}");
    let resolved = &mode["value"]["direction"]["resolved"];
    assert_eq!(
        ["x", "y", "z"].map(|axis| resolved[axis].as_f64()),
        [Some(0.0), Some(0.0), Some(1.0)],
        "{ruled}"
    );
    assert_eq!(ruled["corner"]["kind"], "round", "{ruled}");
}

#[test]
fn only_a_version_4_carrier_gives_the_direction() {
    for (version, stated, unexplained) in [(1, false, "2 "), (2, false, "2 "), (4, true, "1 ")] {
        let bytes = f3d_with_ruled_surface(
            &synthetic_geometry_smbh(),
            Controls {
                ruled_type: DIRECTION,
                direction: Some([0.0, 0.0, 2.5]),
                carrier_version: Some(version),
                ..Controls::default()
            },
        );
        let result = F3dCodec
            .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
            .expect("decode the generated design");
        let ir = wire(result.ir());
        let sweep = rows(&ir["design"]["features"])
            .iter()
            .map(|feature| &feature["definition"]["operation"])
            .find(|operation| operation["kind"] == "implicit_sweep")
            .expect("a ruled surface");
        let mode = &sweep["value"]["section"]["value"]["mode"];
        assert_eq!(mode["kind"], "direction", "{sweep}");
        assert_eq!(
            mode["value"]["direction"]["resolved"].is_object(),
            stated,
            "version {version}: {sweep}"
        );
        let losses = &result.report().losses;
        let noted = |code: F3dLossCode, text: &str| {
            losses
                .iter()
                .any(|loss| loss.code == code.kind() && loss.message.contains(text))
        };
        assert!(
            noted(
                F3dLossCode::SurfaceRuledInputAssumed,
                &format!("{unexplained}selection input(s)")
            ),
            "version {version}: {losses:#?}"
        );
    }
}
