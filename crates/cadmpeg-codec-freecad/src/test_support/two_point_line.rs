// SPDX-License-Identifier: Apache-2.0
//! Synthetic documents with a datum and sketch attached to the same support.

use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::selection::{Picked, Picks};
use cadmpeg_ir::{CadIr, DecodeResult};

use super::test_archive::decode_entries;

/// One edge from (0, 0, 0) to (0, 1, 0).
pub(crate) const LINE_SHAPE: &str = "CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 0 1 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 0 1 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 0 -2 0 *
+1 0 *";

/// A datum and a sketch with a zero offset and their Z axes along +Y.
pub(crate) fn document_xml(links: &str) -> String {
    let count = links.matches("<Link ").count();
    let attachment = format!(
        r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="29"/></Property>
<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="{count}">{links}</LinkSubList></Property>
<Property name="AttachmentOffset" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="-0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476"/></Property>"#
    );
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="App::Origin" name="Origin"/>
 <Object type="App::Line" name="Y_Axis"/>
 <Object type="Part::Feature" name="Base"/>
 <Object type="PartDesign::Line" name="Datum"/>
 <Object type="Sketcher::SketchObject" name="Sketch"/>
</Objects>
<ObjectData Count="5">
 <Object name="Origin"><Properties Count="1">
  <Property name="OriginFeatures" type="App::PropertyLinkList"><LinkList count="1"><Link value="Y_Axis"/></LinkList></Property>
 </Properties></Object>
 <Object name="Y_Axis"><Properties Count="1">
  <Property name="Role" type="App::PropertyString"><String value="Y_Axis"/></Property>
 </Properties></Object>
 <Object name="Base"><Properties Count="1">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Base.brp"/></Property>
 </Properties></Object>
 <Object name="Datum"><Properties Count="4">{attachment}</Properties></Object>
 <Object name="Sketch"><Properties Count="5">{attachment}
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
 </Properties></Object>
</ObjectData></Document>"#
    )
}

/// Decode the generated document and its stored shape.
pub(crate) fn decode_document(document: &str, shape: &str) -> DecodeResult {
    decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Base.brp", shape.as_bytes()),
    ])
    .expect("synthetic TwoPointLine document")
}

/// A datum and sketch with zero offset and their Z axes along +Y.
pub(crate) fn document(links: &str, shape: &str) -> DecodeResult {
    decode_document(&document_xml(links), shape)
}

/// The datum axis and the sketch frame of the synthetic document.
pub(crate) fn constructions(
    ir: &CadIr,
) -> (&Construction<kinds::Axis>, &Construction<kinds::Frame>) {
    let FeatureOperation::Datum(datum) = &super::feature_of(ir, "Datum").definition.operation
    else {
        panic!("datum line");
    };
    let DatumElement::Axis(axis) = &datum.element else {
        panic!("datum axis");
    };
    let SketchPlane::Placed(frame) = &ir.design.sketches[0].plane else {
        panic!("sketch frame");
    };
    (axis, frame)
}

/// The one named pick of each input that states `subject` as coincident.
pub(crate) fn coincident_picks(inputs: &[ConstructionInput], subject: Subject) -> Vec<&Picked> {
    inputs
        .iter()
        .map(|input| {
            assert_eq!(
                input.role,
                Some(InputRole {
                    subject,
                    relation: Relation::Coincident,
                })
            );
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("support selection");
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("named support");
            };
            let [pick] = picks.as_slice() else {
                panic!("one pick per input");
            };
            pick
        })
        .collect()
}

/// No attachment loss is charged for a supported reference combination.
pub(crate) fn assert_supported(decoded: &DecodeResult) {
    assert!(
        !decoded.report().losses.iter().any(|loss| {
            matches!(
                loss.code.local_code(),
                "feature.operand-not-transferred" | "design.sketch-support-unread"
            )
        }),
        "{:?}",
        decoded.report().losses
    );
}

/// Two placed Bodies with separate origin axes, datum lines, and sketches.
pub(crate) fn two_bodies_document() -> String {
    let xml = document_xml(r#"<Link obj="Y_Axis" sub=""/>"#);
    let (_, objects) = xml.split_once(r#"<Objects Count="5">"#).unwrap();
    let (objects, data) = objects.split_once("</Objects>").unwrap();
    let (_, data) = data.split_once(r#"<ObjectData Count="5">"#).unwrap();
    let (data, _) = data.split_once("</ObjectData>").unwrap();
    let rename = |text: &str| {
        ["Origin", "Y_Axis", "Base", "Datum", "Sketch"]
            .into_iter()
            .fold(text.to_owned(), |text, name| {
                text.replace(&format!("\"{name}\""), &format!("\"{name}2\""))
            })
    };
    let body = |name, origin, base, datum, sketch, x| {
        format!(
            r#"
<Object name="{name}"><Properties Count="3">
<Property name="Origin" type="App::PropertyLink"><Link value="{origin}"/></Property>
<Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="{base}"/><Link value="{datum}"/><Link value="{sketch}"/></LinkList></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="{x}" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
</Properties></Object>"#
        )
    };
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="12">
<Object type="PartDesign::Body" name="Body"/><Object type="PartDesign::Body" name="Body2"/>
{objects}{other_objects}</Objects><ObjectData Count="12">{data}{other_data}{body}{other_body}</ObjectData></Document>"#,
        other_objects = rename(objects),
        other_data = rename(data),
        body = body("Body", "Origin", "Base", "Datum", "Sketch", 100),
        other_body = body("Body2", "Origin2", "Base2", "Datum2", "Sketch2", -200)
    )
}
