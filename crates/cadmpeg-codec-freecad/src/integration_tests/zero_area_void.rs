// SPDX-License-Identifier: Apache-2.0
//! A slit face alone in an inner shell leaves the exported solid closed.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

/// A cylinder of radius 2 and height 4, and a reversed inner shell of one
/// face on a trimmed cylinder of radius 1. The wire of that face runs one
/// open edge out and back between v = 1 and v = 2.
const SLIT: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 6
1 0 0 1 0
1 0 4 1 0
1 6.283185307179586 0 0 1
1 0 0 0 1
1 0 0 0 1
1 0 0 0 1
Curves 4
2 0 0 0 0 0 1 1 0 0 0 1 0 2
2 0 0 4 0 0 1 1 0 0 0 1 0 2
1 2 0 0 0 0 1
1 1 0 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 4
2 0 0 0 0 0 1 1 0 0 0 1 0 2
1 0 0 0 0 0 1 1 0 0 0 1 0
1 0 0 4 0 0 1 1 0 0 0 1 0
10 0 6.283185307179586 0 3
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 19
Ve 0.0000001 2 0 0 0 0 1001000 *
Ve 0.0000001 2 0 4 0 0 1001000 *
Ed 0.0000001 1 1 0 1 1 0 0 6.283185307179586 2 1 1 0 0 6.283185307179586 0 1001000 +19 0 -19 0 *
Ed 0.0000001 1 1 0 1 2 0 0 6.283185307179586 2 2 1 0 0 6.283185307179586 0 1001000 +18 0 -18 0 *
Ed 0.0000001 1 1 0 1 3 0 0 4 3 3 4 CN 1 0 0 4 0 1001000 +19 0 -18 0 *
Wi 1001000 +17 0 *
Fa 0 0.0000001 2 0 1001000 +14 0 *
Wi 1001000 +16 0 *
Fa 0 0.0000001 3 0 1001000 +12 0 *
Wi 1001000 +17 0 +15 0 -16 0 -15 0 *
Fa 0 0.0000001 1 0 1001000 +10 0 *
Sh 1001000 -13 0 +11 0 +9 0 *
Ve 0.0000001 1 0 1 0 0 1001000 *
Ve 0.0000001 1 0 2 0 0 1001000 *
Ed 0.0000001 1 1 0 1 4 0 1 2 3 5 6 CN 4 0 1 2 0 1001000 +7 0 -6 0 *
Wi 1001000 -5 0 +5 0 *
Fa 0 0.0000001 4 0 1001000 +4 0 *
Sh 1001000 +3 0 *
So 1001000 +8 0 -2 0 *
+1 0 *";

#[test]
fn a_slit_face_alone_in_an_inner_shell_leaves_the_step_solid_closed() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let bytes = archive_entries(&[("Document.xml", document), ("Shape.brp", SLIT.as_bytes())]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("cylinder with a slit face in an inner shell");
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 4);
    let zero_area = FreecadLossCode::TopologyZeroAreaSeamFace.note("").code;
    let named: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == zero_area)
        .collect();
    assert_eq!(named.len(), 1);
    assert!(named[0].message.contains("face shape 17 "));

    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("ap214")))
        .expect("STEP plan of a cylinder with a slit face");
    let codes: Vec<_> = plan
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    let omitted = codes
        .iter()
        .filter(|code| *code == "step/topology.face-zero-area-omitted")
        .count();
    assert_eq!(omitted, 1, "{codes:?}");
    assert!(
        codes
            .iter()
            .all(|code| code != "step/topology.region-solid-reduced-to-sheet"
                && code != "step/topology.region-omitted-void-shell"),
        "{codes:?}"
    );
    let mut step = Vec::new();
    plan.write_to(&mut step).unwrap();
    let step = String::from_utf8(step).unwrap();
    assert_eq!(step.matches("ADVANCED_FACE(").count(), 3);
    assert_eq!(step.matches("CLOSED_SHELL(").count(), 1);
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
}
