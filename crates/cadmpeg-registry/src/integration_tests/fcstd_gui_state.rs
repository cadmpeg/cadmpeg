// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use zip::write::SimpleFileOptions;

use crate::{build_encoder, Format};

#[test]
fn saved_freecad_gui_state_does_not_charge_presentation_losses() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Part::Feature" name="A"/><Object type="Part::Feature" name="B"/></Objects><ObjectData Count="2"><Object name="A"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="A.brp"/></Property></Properties></Object><Object name="B"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="B.brp"/></Property></Properties></Object></ObjectData></Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="2"><ViewProvider name="A" expanded="0"><Properties Count="1"><Property name="LineWidth" type="App::PropertyFloatConstraint"><Float value="-1"/></Property></Properties></ViewProvider><ViewProvider name="B"><Properties Count="2"><Property name="ShapeColor" type="App::PropertyColor"><PropertyColor value="3424269311"/></Property><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Expand count="1"><Expand name="A"/></Expand><Camera settings="OrthographicCamera { position 1 2 3 }"/></Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [
        ("Document.xml", document.as_slice()),
        ("GuiDocument.xml", gui.as_slice()),
        ("A.brp", brep.as_slice()),
        ("B.brp", brep.as_slice()),
    ] {
        archive
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(data).unwrap();
    }
    let bytes = archive.finish().unwrap().into_inner();
    let decoded = cadmpeg_codec_freecad::FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode FCStd");
    for format in [
        Format::Step,
        Format::Iges,
        Format::Rhino,
        Format::Usd,
        Format::F3d,
    ] {
        let encoder = build_encoder(format);
        let plan = encoder
            .plan(EncodeInput::new(decoded.ir(), None))
            .unwrap_or_else(|error| panic!("{format:?}: {error}"));
        for loss in &plan.report().losses {
            assert_ne!(
                loss.code.local_code(),
                "presentation.drawing-records-omitted",
                "{format:?}: {loss:?}"
            );
            assert!(
                !loss.message.contains("presentation_documents")
                    && !loss.message.contains("view_presentations"),
                "{format:?}: {loss:?}"
            );
        }
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes)
            .unwrap_or_else(|error| panic!("{format:?}: {error}"));
        assert!(!bytes.is_empty(), "{format:?}");
    }
}
