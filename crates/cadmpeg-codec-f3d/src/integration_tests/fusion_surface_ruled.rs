// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves that each set one option of a ruled surface or of a
//! thickening.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::{json, Value};

use crate::test_support::design_facts::{feature, operation, picks, scalar, wire};
use crate::F3dCodec;

fn decoded(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

struct Ruled {
    ir: Value,
    sweep: Value,
}

impl Ruled {
    fn read(bytes: &[u8]) -> Self {
        let ir = decoded(bytes);
        let sweep = operation(feature(&ir, "SurfaceRuled1"), "implicit_sweep").clone();
        Self { ir, sweep }
    }

    fn mode(&self) -> &Value {
        &self.sweep["section"]["mode"]
    }

    fn assert_line(&self, edges: usize) {
        let mode = self.mode();
        assert_eq!(picks(&mode["guide"]).len(), edges, "{mode}");
        assert_eq!(scalar(&self.ir, &mode["angle"]["value"]), 0.0, "{mode}");
    }
}

#[test]
fn a_ruled_surface_states_its_type() {
    let ruled = Ruled::read(include_bytes!("../../../../corpus/f3d/ruled_tangent.f3d"));
    assert_eq!(ruled.mode()["from"], "tangent", "{}", ruled.sweep);
    assert_eq!(ruled.sweep["corner"], json!({"kind": "round"}));
    ruled.assert_line(1);

    let ruled = Ruled::read(include_bytes!("../../../../corpus/f3d/ruled_direction.f3d"));
    let mode = ruled.mode();
    assert_eq!(mode["kind"], "direction", "{}", ruled.sweep);
    assert_eq!(mode["direction"]["resolved"], json!([0.0, 1.0, 0.0]));
    ruled.assert_line(1);
}

#[test]
fn a_ruled_surface_states_its_corners_and_its_reference_face() {
    let ruled = Ruled::read(include_bytes!(
        "../../../../corpus/f3d/ruled_corner_mitered.f3d"
    ));
    assert_eq!(ruled.mode()["from"], "normal", "{}", ruled.sweep);
    assert_eq!(ruled.sweep["corner"], json!({"kind": "mitre"}));
    ruled.assert_line(2);

    let ruled = Ruled::read(include_bytes!(
        "../../../../corpus/f3d/ruled_alternate_face.f3d"
    ));
    assert_eq!(ruled.mode()["from"], "normal", "{}", ruled.sweep);
    assert_eq!(ruled.sweep["corner"], json!({"kind": "round"}));
    assert_eq!(
        ruled.mode()["reference"]["alternate"]["value"],
        true,
        "{}",
        ruled.sweep
    );
    ruled.assert_line(1);
}

#[test]
fn a_thicken_states_its_rounded_corners() {
    let ir = decoded(include_bytes!(
        "../../../../corpus/f3d/thicken_corner_rounded.f3d"
    ));
    let thicken = operation(feature(&ir, "Thicken1"), "thicken");
    assert!(
        thicken["native_options"]
            .to_string()
            .contains("rounded_corners"),
        "{thicken}"
    );
}
