// SPDX-License-Identifier: Apache-2.0
//! The type, the corners, the reference face and the direction that a design
//! states for a ruled surface.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{rows, wire};
use crate::test_support::ruled_surface_fixture::{f3d_with_ruled_surface, Controls};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const TANGENT: u32 = 1;
const DIRECTION: u32 = 2;

/// The operation of the one ruled surface of the design.
fn ruled(controls: Controls) -> Value {
    let bytes = f3d_with_ruled_surface(&synthetic_geometry_smbh(), controls);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    let mut sweeps = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "implicit_sweep");
    let sweep = sweeps
        .next()
        .unwrap_or_else(|| panic!("a ruled surface: {}", ir["design"]["features"]));
    assert!(sweeps.next().is_none(), "one ruled surface");
    sweep["value"].clone()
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
