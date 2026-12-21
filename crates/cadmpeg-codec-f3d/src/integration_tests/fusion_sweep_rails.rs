// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Sweeps with a guide rail.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::{json, Value};

use crate::test_support::design_facts::{feature, operation, rows, wire};
use crate::F3dCodec;

fn sweep(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    operation(feature(&wire(result.ir()), "Sweep1"), "sweep").clone()
}

#[test]
fn a_guide_rail_sweep_states_its_orientation_and_profile_scaling() {
    for (bytes, scaling, full_extent) in [
        (
            &include_bytes!("../../../../corpus/f3d/sweep_rail_stretch.f3d")[..],
            "f3d:sweep_rail_stretch",
            false,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/sweep_rail_full_extent.f3d")[..],
            "f3d:sweep_rail_scale",
            true,
        ),
    ] {
        let sweep = sweep(bytes);
        let controls = &sweep["controls"];
        assert_eq!(controls["orientation"], json!({"kind": "follow_path"}));
        assert_eq!(
            controls["scaling"],
            json!({"kind": "native", "value": scaling})
        );
        assert_eq!(rows(&sweep["guides"]).len(), 1, "{sweep}");
        assert_eq!(
            sweep["native_options"]
                .to_string()
                .contains("sweep_rail_full_extent"),
            full_extent,
            "{sweep}"
        );
    }
}
