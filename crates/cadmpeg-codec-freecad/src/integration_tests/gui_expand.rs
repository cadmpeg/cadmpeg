// SPDX-License-Identifier: Apache-2.0
//! Saved GUI state remains in native records.

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::{Cursor, Read};

use crate::native::{GuiDocumentRecord, GuiPropertyRecord, GuiViewProviderRecord};
use crate::test_support::test_archive::archive_entries;
use crate::FcstdCodec;

const EPS_COLOR_COMPONENT: f64 = 1.0e-6;

#[test]
fn invalid_width_does_not_discard_other_provider_appearance() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Part::Feature" name="A"/><Object type="Part::Feature" name="B"/></Objects><ObjectData Count="2"><Object name="A"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="A.brp"/></Property></Properties></Object><Object name="B"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="B.brp"/></Property></Properties></Object></ObjectData></Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="2"><ViewProvider name="A"><Properties Count="1"><Property name="LineWidth" type="App::PropertyFloatConstraint"><Float value="-1"/></Property></Properties></ViewProvider><ViewProvider name="B"><Properties Count="2"><Property name="ShapeColor" type="App::PropertyColor"><PropertyColor value="3424269311"/></Property><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("GuiDocument.xml", gui),
        ("A.brp", brep),
        ("B.brp", brep),
    ]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("document decodes");
    let body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str().contains(":B.brp:"))
        .expect("second body");
    assert_eq!(body.visible, Some(false));
    let color = body.color.expect("second body colour");
    for (actual, expected) in [
        (color.r(), 204.0 / 255.0),
        (color.g(), 26.0 / 255.0),
        (color.b(), 51.0 / 255.0),
    ] {
        assert!((actual - expected).abs() < EPS_COLOR_COMPONENT);
    }
}

#[test]
fn saved_gui_state_does_not_report_a_step_presentation_loss() {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};

    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="App::DocumentObjectGroup" name="A"/></Objects><ObjectData Count="1"><Object name="A"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="A" expanded="1"><Properties Count="0"/></ViewProvider></ViewProviderData><Expand count="1"><Expand name="A"/></Expand><Camera settings="OrthographicCamera { position 1 2 3 }"/></Document>"#;
    let bytes = archive_entries(&[("Document.xml", document), ("GuiDocument.xml", gui)]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("document decodes");
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(decoded.ir(), None))
        .expect("STEP plan");
    assert!(plan
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "presentation.drawing-records-omitted"));
}

#[test]
fn camera_provider_properties_and_both_expansion_carriers_are_retained() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="App::DocumentObjectGroup" name="Body"/></Objects><ObjectData Count="1"><Object name="Body"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="Body" expanded="0"><Properties Count="5"><Property name="DisplayMode" type="App::PropertyEnumeration"><Integer value="3"/></Property><Property name="SelectionStyle" type="App::PropertyEnumeration"><Integer value="1"/></Property><Property name="LineWidth" type="App::PropertyFloatConstraint"><Float value="3.5"/></Property><Property name="PointSize" type="App::PropertyFloatConstraint"><Float value="4.5"/></Property><Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property></Properties></ViewProvider></ViewProviderData><Expand count="1"><Expand name="Body"/></Expand><Camera settings="OrthographicCamera { position 1 2 3 }"/></Document>"#;
    let bytes = archive_entries(&[("Document.xml", document), ("GuiDocument.xml", gui)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("GUI document decodes");
    let native = result.ir().native.namespace_any("fcstd").expect("native");
    let documents = native
        .arena_as::<GuiDocumentRecord>("gui_documents")
        .unwrap();
    let expand = documents[0]
        .states
        .iter()
        .find(|state| state.kind == "Expand")
        .unwrap();
    assert_eq!(expand.values[0].attributes["name"], "Body");
    let camera = documents[0]
        .states
        .iter()
        .find(|state| state.kind == "Camera")
        .unwrap();
    assert_eq!(
        camera.attributes["settings"],
        "OrthographicCamera { position 1 2 3 }"
    );
    let providers = native
        .arena_as::<GuiViewProviderRecord>("gui_view_providers")
        .unwrap();
    assert_eq!(providers[0].expanded, Some(false));
    let properties = native
        .arena_as::<GuiPropertyRecord>("gui_properties")
        .unwrap();
    for (name, value) in [
        ("DisplayMode", "3"),
        ("SelectionStyle", "1"),
        ("LineWidth", "3.5"),
        ("PointSize", "4.5"),
        ("Visibility", "false"),
    ] {
        let property = properties
            .iter()
            .find(|property| property.name == name)
            .unwrap();
        assert_eq!(property.owner, providers[0].id);
        assert_eq!(property.values[0].attributes["value"], value);
    }
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "source.gui-metadata-unresolved"));
}

#[test]
fn gui_document_bytes_survive_cadir_round_trip() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="0"/><ObjectData Count="0"/></Document>"#;
    let gui = b"<?xml version=\"1.0\"?>\n<Document SchemaVersion=\"1\"><ViewProviderData Count=\"0\"/><Expand/><Camera settings=\"OrthographicCamera { position 1 2 3 }\"/></Document>\n";
    let bytes = archive_entries(&[("Document.xml", document), ("GuiDocument.xml", gui)]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode archive");
    let json = cadmpeg_core::serde_erase::json::to_string(decoded.ir()).expect("serialize CADIR");
    let (ir, report, fidelity) =
        cadmpeg_ir::CadIr::read(json.as_bytes(), &cadmpeg_ir::ReadOptions::default())
            .expect("read CADIR")
            .with_sidecar(decoded.source_fidelity().clone())
            .expect("reconcile sidecar");
    assert!(report.is_empty(), "{report:?}");
    let mut written = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(&ir, Some(&fidelity)))
        .and_then(|plan| plan.write_to(&mut written))
        .expect("write archive");
    let mut archive = zip::ZipArchive::new(Cursor::new(written)).expect("read archive");
    let mut retained = Vec::new();
    archive
        .by_name("GuiDocument.xml")
        .expect("GUI member")
        .read_to_end(&mut retained)
        .expect("read GUI member");
    assert_eq!(retained, gui);
}
