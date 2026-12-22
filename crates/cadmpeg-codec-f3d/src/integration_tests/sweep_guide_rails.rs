// SPDX-License-Identifier: Apache-2.0
//! The orientation and the profile scaling that a design states for a Sweep
//! with a guide rail.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{rows, wire};
use crate::test_support::push_reference_u64;
use crate::test_support::scope_stream::ScopeStream;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const PROFILE_ROLE: u64 = 0x0000_0041_0000_0000;
const PATH_ROLE: u64 = 0x0000_0005_0000_0000;
const PROFILE: u32 = 1500;
const PATH: u32 = 1510;
const RAIL: u32 = 1520;

/// The settings of a Sweep: the two scaling bytes and the orientation u32.
#[derive(Clone, Copy)]
struct Settings {
    scaling: [u8; 2],
    orientation: u32,
    rail: bool,
}

/// The scope level of a new-body Sweep from its class header to its GUID, as
/// `docs/formats/f3d.md` §3.1 gives it.
fn controls(settings: Settings) -> Vec<u8> {
    let mut out = vec![0; 9];
    out.push(1);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&4_u32.to_le_bytes());
    out.push(1);
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 1]);
    out.extend_from_slice(&settings.scaling);
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&1.0_f64.to_le_bytes());
    for owner in [1603, 1609, 1600, 1606] {
        push_reference_u64(&mut out, owner);
    }
    out.push(0);
    push_reference_u64(&mut out, u64::from(PATH));
    if settings.rail {
        push_reference_u64(&mut out, u64::from(RAIL));
    } else {
        out.push(0);
    }
    for owner in [1618, 1615, 1612] {
        push_reference_u64(&mut out, owner);
    }
    out.extend_from_slice(&settings.orientation.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut out, u64::from(PROFILE));
    out.extend_from_slice(&[0; 12]);
    out
}

/// The Sweep of a generated design with `settings`, and the messages of its
/// losses.
fn sweep(settings: Settings) -> (Value, Vec<String>) {
    let mut stream = ScopeStream::new();
    stream.group(PROFILE, PROFILE + 5, PROFILE_ROLE);
    stream.group(PATH, PATH + 5, PATH_ROLE);
    if settings.rail {
        stream.group(RAIL, RAIL + 5, PATH_ROLE);
    }
    for (record, role, value, unit) in [
        (1600, "AlongDistance", 1.0, None),
        (1603, "AgainstDistance", 0.0, None),
        (1606, "AlongRailDistance", 1.0, None),
        (1609, "AgainstRailDistance", 0.0, None),
        (1612, "TwistAngle", 0.0, Some("deg")),
        (1615, "TaperAngle", 0.0, Some("deg")),
    ] {
        stream.owner(record, role, value, unit);
    }
    let bytes = stream.archive(&synthetic_geometry_smbh(), "Sweep", &controls(settings));
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let losses = &result.report().losses;
    let ir = wire(result.ir());
    let mut sweeps = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "sweep");
    let sweep = sweeps
        .next()
        .unwrap_or_else(|| panic!("a sweep: {} {losses:#?}", ir["design"]["features"]));
    assert!(sweeps.next().is_none(), "one sweep");
    let messages = losses.iter().map(|loss| loss.message.to_string());
    (sweep["value"].clone(), messages.collect())
}

#[test]
fn a_guide_rail_sweep_states_its_orientation_and_profile_scaling() {
    let native = |name: &str| json!({"kind": "native", "value": name});
    for (scaling, orientation, expected, full_extent) in [
        ([1, 1], 3, native("f3d:sweep_rail_scale"), false),
        ([1, 0], 3, native("f3d:sweep_rail_stretch"), false),
        ([0, 0], 3, Value::Null, false),
        ([1, 1], 4, native("f3d:sweep_rail_scale"), true),
    ] {
        let (sweep, losses) = sweep(Settings {
            scaling,
            orientation,
            rail: true,
        });
        let controls = &sweep["controls"];
        assert_eq!(
            controls["orientation"],
            json!({"kind": "follow_path"}),
            "{sweep} {losses:#?}"
        );
        assert_eq!(controls["scaling"], expected, "{sweep}");
        assert_eq!(rows(&sweep["guides"]).len(), 1, "{sweep}");
        assert_eq!(
            sweep["native_options"]
                .to_string()
                .contains("f3d:sweep_rail_full_extent"),
            full_extent,
            "{sweep}"
        );
        assert!(
            losses
                .iter()
                .any(|loss| loss.contains("without a turn toward the guide rail")),
            "{losses:#?}"
        );
    }
}

#[test]
fn a_guide_rail_sweep_charges_a_profile_scaling_that_it_cannot_read() {
    let (sweep, losses) = sweep(Settings {
        scaling: [0, 1],
        orientation: 3,
        rail: true,
    });
    assert_eq!(sweep["controls"]["scaling"], Value::Null, "{sweep}");
    assert!(
        losses
            .iter()
            .any(|loss| loss.contains("does not state") && loss.contains("the profile scaling")),
        "{losses:#?}"
    );
}

#[test]
fn a_sweep_without_a_guide_rail_states_no_profile_scaling() {
    let (sweep, losses) = sweep(Settings {
        scaling: [1, 1],
        orientation: 2,
        rail: false,
    });
    let controls = &sweep["controls"];
    assert_eq!(controls["orientation"], json!({"kind": "follow_path"}));
    assert_eq!(controls["scaling"], Value::Null, "{sweep}");
    assert!(rows(&sweep["guides"]).is_empty(), "{sweep}");
    assert!(
        !losses
            .iter()
            .any(|loss| loss.contains("profile scaling") || loss.contains("guide rail")),
        "{losses:#?}"
    );
}
