// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves whose extents end at construction planes.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, scalar, wire};
use crate::F3dCodec;

fn decoded(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The input that states the plane of `limit`, and the z of the plane.
fn plane(limit: &Value) -> (&Value, f64) {
    assert_eq!(limit["kind"], "to_plane", "{limit}");
    let plane = &limit["value"];
    let z = plane["resolved"]["origin"]["z"].as_f64().expect("origin");
    (&plane["inputs"][0], z)
}

/// Both construction planes have the normal +Z, so the offset 2 mm lifts the
/// target at 12 mm and the offset -1 mm lowers the target at -7 mm.
#[test]
fn an_offset_from_a_construction_plane_runs_along_its_normal() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/extrude_two_sides_to_offset_planes.f3d"
    ));
    let extrude = operation(feature(&ir, "Extrude1"), "extrude");
    for (side, offset, end) in [("end", 2.0, 14.0), ("start", -1.0, -8.0)] {
        let (input, z) = plane(&extrude["span"]["value"][side]);
        assert_eq!(input["role"]["relation"]["kind"], "offset", "{input}");
        assert_eq!(input["value"]["kind"], "length", "{input}");
        assert!((scalar(&ir, &input["value"]["value"]) - offset).abs() < 1e-9);
        assert!((z - end).abs() < 1e-9, "{side}: {z}");
    }
}

#[test]
fn a_hole_to_a_construction_plane_ends_at_the_plane() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/hole_to_construction_plane.f3d"
    ));
    let hole = operation(feature(&ir, "Hole1"), "hole");
    let (input, z) = plane(&hole["extent"]);
    assert_eq!(input["role"]["relation"]["kind"], "coincident", "{input}");
    assert!((z - 3.0).abs() < 1e-9, "{z}");
}
