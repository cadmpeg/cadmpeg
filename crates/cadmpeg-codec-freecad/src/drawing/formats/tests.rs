// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

use crate::test_support::test_archive::{assert_valid_document, decode_document};

const EDGE: &str = r##"<CosmeticEdge type="TechDraw::CosmeticEdge"><Style value="2"/><Weight value="0.35"/><Color value="#ff0000"/><Visible value="1"/><GeometryType value="7"/><GeomType value="7"/><ExtractType value="0"/><EdgeClass value="5"/><HLRVisible value="1"/><Reversed value="0"/><Ref3D value="-1"/><Cosmetic value="1"/><Source value="1"/><SourceIndex value="-1"/><CosmeticTag value="test"/><Points PointsCount="2"><Point X="1" Y="2" Z="0"/><Point X="3" Y="4" Z="0"/></Points></CosmeticEdge>"##;
const LINE: &str = r##"<CenterLine type="TechDraw::CenterLine"><Start X="0" Y="1" Z="0"/><End X="0" Y="6" Z="0"/><Mode value="1"/><HShift value="0"/><VShift value="0"/><Rotate value="0"/><Extend value="3"/><Type value="0"/><Flip value="0"/><Faces FaceCount="1"><Face value="Face2"/></Faces><Edges EdgeCount="0"/><CLPoints CLPointCount="0"/><Style value="4"/><Weight value="0.18"/><Color value="#00ff00"/><Visible value="1"/><GeometryType value="7"/><GeomType value="7"/><ExtractType value="0"/><EdgeClass value="5"/><HLRVisible value="1"/><Reversed value="0"/><Ref3D value="-1"/><Cosmetic value="1"/><Source value="2"/><SourceIndex value="-1"/><CosmeticTag value="test"/><Points PointsCount="2"><Point X="0" Y="1" Z="0"/><Point X="0" Y="6" Z="0"/></Points></CenterLine>"##;
const VERTEX: &str = r##"<CosmeticVertex type="TechDraw::CosmeticVertex"><Point X="2" Y="3" Z="0"/><Extract value="0"/><HLRVisible value="1"/><Ref3D value="-1"/><IsCenter value="0"/><Cosmetic value="1"/><CosmeticLink value="-1"/><CosmeticTag value="12345678-1234-1234-1234-123456789abc"/><PermaPoint X="2" Y="3" Z="0"/><LinkGeom value="-1"/><Color value="#0000ff"/><Size value="3"/><Style value="1"/><Visible value="0"/><Tag value="12345678-1234-1234-1234-123456789abc"/></CosmeticVertex>"##;

fn literal(kind: &str, value: serde_json::Value) -> serde_json::Value {
    cadmpeg_core::json!({"kind": kind, "value": {"kind": "literal", "value": value}})
}

fn list(values: &[serde_json::Value]) -> serde_json::Value {
    cadmpeg_core::json!({"kind": "list", "value": values})
}

/// A document with a view `First` that stores `records` in one list, and a
/// view `Second` that stores no list.
fn document(name: &str, tag: &str, records: &str, count: usize) -> String {
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="TechDraw::DrawViewPart" name="First"/><Object type="TechDraw::DrawViewPart" name="Second"/></Objects><ObjectData Count="2"><Object name="First"><Properties Count="1"><Property name="{name}" type="TechDraw::Property{tag}List"><{tag}List count="{count}">{records}</{tag}List></Property></Properties></Object><Object name="Second"><Properties Count="0"/></Object></ObjectData></Document>"#
    )
}

/// The curve count and the options of the view that stores the records, and
/// the losses of the decode.
fn decoded(document: &str) -> (usize, serde_json::Value, Vec<String>) {
    let result = decode_document(document).expect("a view with cosmetic records");
    assert_valid_document(result.ir());
    let view = |name: &str| {
        let mut drawings = result.ir().model.drawings.iter();
        drawings
            .find(|drawing| drawing.id.as_str().ends_with(&format!("#{name}:entity")))
            .expect("the view")
    };
    assert!(view("Second").native_options.is_empty());
    let first = view("First");
    let losses = result.report().losses.iter();
    (
        first.curves().len(),
        json::to_value(&first.native_options).expect("options"),
        losses
            .filter(|loss| loss.message.contains("#First"))
            .map(|loss| format!("{} {}", loss.code.local_code(), loss.message))
            .collect(),
    )
}

#[test]
fn a_cosmetic_edge_keeps_its_line_format_beside_its_curve() {
    let (curves, options, _) = decoded(&document("CosmeticEdges", "CosmeticEdge", EDGE, 1));
    assert_eq!(curves, 1);
    assert_eq!(
        options,
        cadmpeg_core::json!({
            "fcstd:CosmeticEdges.Style": list(&[literal("integer", 2.into())]),
            "fcstd:CosmeticEdges.Weight": list(&[literal("real", 0.35.into())]),
            "fcstd:CosmeticEdges.Color": list(&[literal("text", "#ff0000".into())])
        })
    );
}

#[test]
fn a_record_without_a_field_and_an_unread_value_keep_their_place_in_the_list() {
    let numbered = EDGE.replace(
        "</CosmeticEdge>",
        r#"<LineNumber value="7"/></CosmeticEdge>"#,
    );
    let broken = EDGE
        .replace(r#"Weight value="0.35""#, r#"Weight value="nan""#)
        .replace(r#"X="1" Y="2""#, r#"X="inf" Y="2""#);
    let records = [EDGE, numbered.as_str(), broken.as_str()].concat();
    let (curves, options, losses) =
        decoded(&document("CosmeticEdges", "CosmeticEdge", &records, 3));
    assert_eq!(curves, 2);
    assert_eq!(
        options["fcstd:CosmeticEdges.Weight"],
        list(&[
            literal("real", 0.35.into()),
            literal("real", 0.35.into()),
            literal("text", "nan".into())
        ])
    );
    let blank = cadmpeg_core::json!({"kind": "blank", "value": ""});
    assert_eq!(
        options["fcstd:CosmeticEdges.LineNumber"],
        list(&[blank.clone(), literal("integer", 7.into()), blank])
    );
    let [loss] = losses
        .iter()
        .filter(|loss| loss.starts_with("drawing.cosmetic-edge-not-transferred"))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one edge has no curve: {losses:?}")
    };
    assert!(loss.contains("CosmeticEdge 2"), "{loss}");
}

#[test]
fn an_adjusted_center_line_keeps_its_adjustments_and_references() {
    let (curves, options, losses) = decoded(&document("CenterLines", "CenterLine", LINE, 1));
    assert_eq!(curves, 0);
    assert!(losses.iter().any(
        |loss| loss.starts_with("drawing.center-line-not-transferred")
            && loss.contains("CenterLine 0")
    ));
    for (field, value) in [
        ("Mode", literal("integer", 1.into())),
        ("Type", literal("integer", 0.into())),
        ("Extend", literal("real", 3.0.into())),
        ("Flip", literal("bool", false.into())),
        ("Faces", list(&[literal("text", "Face2".into())])),
        ("Edges", list(&[])),
        ("Style", literal("integer", 4.into())),
        ("Weight", literal("real", 0.18.into())),
        ("Color", literal("text", "#00ff00".into())),
    ] {
        assert_eq!(
            options[format!("fcstd:CenterLines.{field}").as_str()],
            list(&[value]),
            "{field}"
        );
    }
}

#[test]
fn a_cosmetic_vertex_is_options_of_its_view_and_a_loss() {
    let (curves, options, losses) =
        decoded(&document("CosmeticVertexes", "CosmeticVertex", VERTEX, 1));
    assert_eq!(curves, 0);
    assert!(losses.iter().any(
        |loss| loss.starts_with("drawing.cosmetic-vertex-not-transferred")
            && loss.contains("CosmeticVertex 0")
    ));
    let point = cadmpeg_core::json!({"kind": "vector", "value": {"x": 2.0, "y": 3.0, "z": 0.0}});
    let tag = "12345678-1234-1234-1234-123456789abc";
    assert_eq!(
        options,
        cadmpeg_core::json!({
            "fcstd:CosmeticVertexes.Point": list(std::slice::from_ref(&point)),
            "fcstd:CosmeticVertexes.HLRVisible": list(&[literal("bool", true.into())]),
            "fcstd:CosmeticVertexes.IsCenter": list(&[literal("bool", false.into())]),
            "fcstd:CosmeticVertexes.PermaPoint": list(std::slice::from_ref(&point)),
            "fcstd:CosmeticVertexes.LinkGeom": list(&[literal("integer", (-1).into())]),
            "fcstd:CosmeticVertexes.Color": list(&[literal("text", "#0000ff".into())]),
            "fcstd:CosmeticVertexes.Size": list(&[literal("real", 3.0.into())]),
            "fcstd:CosmeticVertexes.Style": list(&[literal("integer", 1.into())]),
            "fcstd:CosmeticVertexes.Visible": list(&[literal("bool", false.into())]),
            "fcstd:CosmeticVertexes.Tag": list(&[literal("text", tag.into())])
        })
    );
    // A point that is not finite keeps its stored text.
    let broken = VERTEX.replace(r#"<Point X="2""#, r#"<Point X="nan""#);
    let (_, options, _) = decoded(&document("CosmeticVertexes", "CosmeticVertex", &broken, 1));
    assert_eq!(
        options["fcstd:CosmeticVertexes.Point"],
        list(&[literal("text", "nan 3 0".into())])
    );
}

#[test]
fn a_line_format_names_the_edge_it_changes() {
    let format = |index: usize, visible: &str| {
        format!(
            r##"<GeomFormat type="TechDraw::GeomFormat"><GeomIndex value="{index}"/><Style value="2"/><Weight value="0.5"/><Color value="#123456"/><Visible value="{visible}"/></GeomFormat>"##
        )
    };
    let records = [format(3, "1"), format(8, "0")].concat();
    let (_, options, losses) = decoded(&document("GeomFormats", "GeomFormat", &records, 2));
    let twice = |value: serde_json::Value| list(&[value.clone(), value]);
    assert_eq!(
        options,
        cadmpeg_core::json!({
            "fcstd:GeomFormats.GeomIndex":
                list(&[literal("integer", 3.into()), literal("integer", 8.into())]),
            "fcstd:GeomFormats.Style": twice(literal("integer", 2.into())),
            "fcstd:GeomFormats.Weight": twice(literal("real", 0.5.into())),
            "fcstd:GeomFormats.Color": twice(literal("text", "#123456".into())),
            "fcstd:GeomFormats.Visible":
                list(&[literal("bool", true.into()), literal("bool", false.into())])
        })
    );
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.starts_with("drawing.geometry-format-not-transferred"))
            .count(),
        2
    );
}
