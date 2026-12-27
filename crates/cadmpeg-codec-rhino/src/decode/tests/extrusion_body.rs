// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_archive as support;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::topology::BodyKind;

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
