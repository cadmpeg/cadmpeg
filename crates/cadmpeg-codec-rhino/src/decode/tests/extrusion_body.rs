// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_archive as support;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::topology::{BodyKind, Sense};

fn decode(payload: &[u8]) -> DecodeResult {
    let record = support::object_record(0x10, support::EXTRUSION_CLASS, payload);
    let result = crate::RhinoCodec
        .decode(
            &mut std::io::Cursor::new(support::archive(&[record])),
            &DecodeOptions::default(),
        )
        .expect("the extrusion decodes");
    let report = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "{report:?}");
    result
}

#[test]
fn a_closed_extrusion_with_both_caps_is_one_solid() {
    for (with_hole, faces) in [(false, 3), (true, 4)] {
        let payload = crate::extrusion::tests::archive_payload(3, [true, true], with_hole, false);
        let result = decode(&payload);
        let geometry = &result.ir().geometry;
        let [body] = geometry.bodies.as_slice() else {
            panic!("one body");
        };
        assert_eq!(body.kind, BodyKind::Solid);
        assert_eq!(geometry.shells.len(), 1);
        assert_eq!(geometry.faces.len(), faces);
        for edge in &geometry.edges {
            let uses = geometry.coedges.iter().filter(|use_| use_.edge == edge.id);
            assert_eq!(uses.count(), 2, "{}", edge.id);
        }
    }
}

#[test]
fn extrusion_caps_build_outer_and_hole_loops_with_opposite_face_senses() {
    for (caps, kind) in [
        ([true, false], BodyKind::Sheet),
        ([false, true], BodyKind::Sheet),
        ([true, true], BodyKind::Solid),
    ] {
        let payload = crate::extrusion::tests::archive_payload(3, caps, true, false);
        let result = decode(&payload);
        let geometry = &result.ir().geometry;
        assert_eq!(geometry.bodies[0].kind, kind);
        for (cap, sense) in [Sense::Reversed, Sense::Forward].into_iter().enumerate() {
            let suffix = format!(".cap-{cap}");
            let face = geometry
                .faces
                .iter()
                .find(|face| face.id.as_str().ends_with(&suffix));
            assert_eq!(face.is_some(), caps[cap]);
            if let Some(face) = face {
                assert_eq!(face.sense, sense);
                let loops = geometry.loops.iter().filter(|loop_| loop_.face == face.id);
                assert_eq!(loops.count(), 2);
            }
        }
    }
}
