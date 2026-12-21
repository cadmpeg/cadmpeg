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

    /// The members of the line mode `kind`.
    fn mode(&self, kind: &str) -> &Value {
        let mode = &self.sweep["section"]["value"]["mode"];
        assert_eq!(mode["kind"], kind, "{}", self.sweep);
        &mode["value"]
    }

    fn assert_line(&self, kind: &str, edges: usize, corner: &str) {
        let mode = self.mode(kind);
        assert_eq!(picks(&mode["guide"]).len(), edges, "{mode}");
        assert_eq!(scalar(&self.ir, &mode["angle"]["value"]), 0.0, "{mode}");
        assert_eq!(self.sweep["corner"]["kind"], corner, "{}", self.sweep);
    }
}

#[test]
fn a_ruled_surface_states_its_type() {
    let ruled = Ruled::read(include_bytes!("../../../../corpus/f3d/ruled_tangent.f3d"));
    ruled.assert_line("surface", 1, "round");
    assert_eq!(ruled.mode("surface")["from"], "tangent");

    let ruled = Ruled::read(include_bytes!("../../../../corpus/f3d/ruled_direction.f3d"));
    ruled.assert_line("direction", 1, "round");
    assert_eq!(
        ruled.mode("direction")["direction"]["resolved"],
        json!({"x": 0.0, "y": 1.0, "z": 0.0})
    );
}

#[test]
fn a_ruled_surface_states_its_corners_and_its_reference_face() {
    let ruled = Ruled::read(include_bytes!(
        "../../../../corpus/f3d/ruled_corner_mitered.f3d"
    ));
    ruled.assert_line("surface", 2, "mitre");
    let mode = ruled.mode("surface");
    assert_eq!(mode["from"], "normal", "{mode}");
    assert_eq!(mode["reference"]["alternate"]["value"], false, "{mode}");

    let ruled = Ruled::read(include_bytes!(
        "../../../../corpus/f3d/ruled_alternate_face.f3d"
    ));
    ruled.assert_line("surface", 1, "round");
    let mode = ruled.mode("surface");
    assert_eq!(mode["from"], "normal", "{mode}");
    assert_eq!(mode["reference"]["alternate"]["value"], true, "{mode}");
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
