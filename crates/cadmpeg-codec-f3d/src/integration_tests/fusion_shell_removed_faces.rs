// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a box shelled with no, one, and two removed faces.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

fn shell(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    operation(feature(&wire(result.ir()), "Shell1"), "shell").clone()
}

/// The faces that a removed-face selection names, through its stored set or
/// its seeds.
fn removed_faces(shell: &Value) -> usize {
    let picks = &shell["removed"]["picks"];
    match picks["kind"].as_str() {
        Some("named") => rows(&picks["value"]).len(),
        Some("rule") => match picks["value"]["resolved"].as_array() {
            Some(resolved) => resolved.len(),
            None => rows(&picks["value"]["terms"])
                .iter()
                .map(|term| rows(&term["seeds"]).len())
                .sum(),
        },
        _ => panic!("removed faces: {shell}"),
    }
}

#[test]
fn a_shell_of_its_body_removes_no_face() {
    let shell = shell(include_bytes!("../../../../corpus/f3d/shell_closed.f3d"));
    assert_eq!(picks(&shell["bodies"]).len(), 1, "{shell}");
    assert!(picks(&shell["removed"]).is_empty(), "{shell}");
}

#[test]
fn a_shell_states_each_face_that_it_removes() {
    for (bytes, faces) in [
        (
            &include_bytes!("../../../../corpus/f3d/shell_one_face.f3d")[..],
            1,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/shell_two_faces.f3d")[..],
            2,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/shell_two_faces_tangent_chain_off.f3d")[..],
            2,
        ),
    ] {
        let shell = shell(bytes);
        assert_eq!(removed_faces(&shell), faces, "{shell}");
    }
}
