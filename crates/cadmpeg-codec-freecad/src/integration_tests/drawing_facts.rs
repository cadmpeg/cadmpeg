// SPDX-License-Identifier: Apache-2.0
//! What the views of a committed page store beyond their base view, and what
//! stays of a page with a missing or unreadable part.

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::assets::{AssetContent, AssetId};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::topology::Unstated;

use super::decode;
use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{
    archive_entries, assert_valid_document, entry_payloads, rewrite_entry,
};

const VIEWS: &[u8] =
    include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-views.FCStd");

const COSMETIC: &[u8] =
    include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-cosmetic.FCStd");

const DISTANCES: &[u8] =
    include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw-distances.FCStd");

/// The archive with `from` replaced by `to` in each named property, given as
/// object and property name.
#[track_caller]
fn edited(archive: &[u8], edits: &[(&str, &str, &str, &str)]) -> Vec<u8> {
    rewrite_entry(archive, "Document.xml", |bytes| {
        let mut document = std::str::from_utf8(bytes).expect("XML text").to_owned();
        for (object, property, from, to) in edits {
            let mut start = 0;
            for opening in [
                "<ObjectData".to_owned(),
                format!("<Object name=\"{object}\""),
                format!("<Property name=\"{property}\""),
            ] {
                start += document[start..].find(&opening).expect("the property");
            }
            let end = start + document[start..].find("</Property>").expect("its end");
            assert!(document[start..end].contains(from), "{object}.{property}");
            let edited = document[start..end].replace(from, to);
            document.replace_range(start..end, &edited);
        }
        document.into_bytes()
    })
}

/// Decodes the views fixture with `edits` applied.
#[track_caller]
fn decode_edited(edits: &[(&str, &str, &str, &str)]) -> DecodeResult {
    let result = decode(edited(VIEWS, edits));
    assert_valid_document(result.ir());
    result
}

fn drawing<'a>(result: &'a DecodeResult, name: &str) -> &'a Drawing {
    let mut drawings = result.ir().model.drawings.iter();
    drawings
        .find(|drawing| drawing.id.as_str().ends_with(&format!("#{name}:entity")))
        .unwrap_or_else(|| panic!("{name}"))
}

fn definition(result: &DecodeResult, name: &str) -> serde_json::Value {
    json::to_value(&drawing(result, name).definition).expect("definition")
}

/// The option or the setting that states the stored property `property`.
fn stated(result: &DecodeResult, name: &str, property: &str) -> serde_json::Value {
    let drawing = drawing(result, name);
    let key = format!("fcstd:{property}");
    let maps = [&drawing.native_options, &drawing.source_settings]
        .map(|map| json::to_value(map).expect("options"));
    maps.iter()
        .find_map(|map| map.get(key.as_str()))
        .unwrap_or_else(|| panic!("{name} does not state {property}"))
        .clone()
}

fn literal(kind: &str, value: impl Into<serde_json::Value>) -> serde_json::Value {
    let value = value.into();
    cadmpeg_core::json!({"kind": kind, "value": {"kind": "literal", "value": value}})
}

#[track_caller]
fn assert_loss(result: &DecodeResult, code: FreecadLossCode, text: &str) {
    let code = code.note(String::new()).code;
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code && loss.message.contains(text)),
        "{text}: {:#?}",
        result.report().losses
    );
}

#[test]
fn a_section_a_detail_and_a_projection_group_state_what_they_add_to_their_base() {
    let result = decode(VIEWS.to_vec());
    assert_eq!(
        definition(&result, "Section")["derivation"],
        cadmpeg_core::json!({
            "kind": "section",
            "of": "fcstd:model:drawing#Front:entity",
            "origin": {"x": 15.0, "y": 10.0, "z": 5.0},
            "normal": [1.0, 0.0, 0.0]
        })
    );
    for (property, value) in [
        ("CutSurfaceDisplay", literal("integer", 2)),
        ("FuseBeforeCut", literal("bool", false)),
        ("HatchRotation", literal("real", 0.0)),
        ("HatchScale", literal("real", 1.0)),
        ("NameGeomPattern", literal("text", "Diamond")),
        ("SectionDirection", literal("integer", 0)),
        ("SectionLineStretch", literal("real", 1.0)),
        ("TrimAfterCut", literal("bool", false)),
        ("UsePreviousCut", literal("bool", false)),
        ("FileHatchPattern", literal("text", "techdraw-template.svg")),
    ] {
        assert_eq!(stated(&result, "Section", property), value, "{property}");
    }
    let [hatch] = drawing(&result, "Section").assets.as_slice() else {
        panic!("the section includes one hatch file")
    };
    assert!(hatch.as_str().contains("techdraw-template1.svg"));

    assert_eq!(
        definition(&result, "Detail")["derivation"],
        cadmpeg_core::json!({
            "kind": "detail",
            "of": "fcstd:model:drawing#Front:entity",
            "mark": "1",
            "center": [0.0, 0.0],
            "radius": 5.0
        })
    );

    let group = definition(&result, "Projection");
    assert_eq!(group["anchor"], "fcstd:model:drawing#ProjItem:entity");
    assert_eq!(
        group["items"],
        cadmpeg_core::json!([{
            "drawing": "fcstd:model:drawing#ProjItem:entity",
            "position": [0.0, 0.0],
            "rotation": 0.0
        }])
    );
    for (property, value) in [
        ("AutoDistribute", literal("bool", true)),
        ("spacingX", literal("length", 15.0)),
        ("spacingY", literal("length", 15.0)),
    ] {
        assert_eq!(stated(&result, "Projection", property), value, "{property}");
    }
    assert_eq!(stated(&result, "ProjItem", "Type"), literal("integer", 0));
}

#[test]
fn a_page_whose_template_is_gone_keeps_its_views_and_names_the_template() {
    let result = decode_edited(&[("Page", "Template", "\"Template\"/>", "\"Gone\"/>")]);
    let whole = decode(VIEWS.to_vec());
    let page = definition(&result, "Page");
    assert_eq!(page.get("template"), None);
    assert_eq!(page["items"], definition(&whole, "Page")["items"]);
    assert_eq!(drawing(&result, "Page").unstated, Some(Unstated::Members));
    assert_loss(
        &result,
        FreecadLossCode::DrawingFactUnstated,
        "#Page:entity does not state Template Gone",
    );
}

#[test]
fn a_template_whose_file_is_gone_keeps_its_stored_size_and_fields() {
    let mut payloads = entry_payloads(VIEWS);
    payloads
        .remove("techdraw-template.svg")
        .expect("the template file");
    let document = payloads.remove("Document.xml").expect("the document");
    let mut entries = vec![("Document.xml", document.as_slice())];
    entries.extend(
        payloads
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
    );
    let result = decode(archive_entries(&entries));
    assert_valid_document(result.ir());
    assert_eq!(
        definition(&result, "Template"),
        cadmpeg_core::json!({
            "kind": "template",
            "size": {"width": 210.0, "height": 297.0},
            "fields": [{"name": "Title", "value": "Edited title"}]
        })
    );
    assert!(drawing(&result, "Template").assets.is_empty());
    assert_loss(
        &result,
        FreecadLossCode::PersistenceSideEntryUnresolved,
        "techdraw-template.svg",
    );
    assert_loss(
        &result,
        FreecadLossCode::TemplateNotTransferred,
        "#Template",
    );
}

#[test]
fn a_view_whose_base_view_is_gone_keeps_its_own_values_and_names_the_base() {
    let result = decode_edited(&[
        ("Section", "BaseView", "\"Front\"", "\"Gone\""),
        ("Detail", "BaseView", "\"Front\"", "\"Gone\""),
    ]);
    assert_eq!(
        definition(&result, "Section")["derivation"],
        cadmpeg_core::json!({
            "kind": "section",
            "origin": {"x": 15.0, "y": 10.0, "z": 5.0},
            "normal": [1.0, 0.0, 0.0]
        })
    );
    assert_eq!(
        definition(&result, "Detail")["derivation"],
        cadmpeg_core::json!({
            "kind": "detail",
            "mark": "1",
            "center": [0.0, 0.0],
            "radius": 5.0
        })
    );
    for name in ["Section", "Detail"] {
        assert_eq!(drawing(&result, name).unstated, Some(Unstated::Members));
        assert_loss(
            &result,
            FreecadLossCode::DrawingFactUnstated,
            &format!("#{name}:entity does not state BaseView Gone"),
        );
    }
}

#[test]
fn a_view_with_a_value_that_is_not_finite_keeps_the_rest_and_names_the_property() {
    let result = decode_edited(&[
        (
            "Section",
            "SectionOrigin",
            "valueX=\"15.0000000000000000\"",
            "valueX=\"nan\"",
        ),
        (
            "Detail",
            "Radius",
            "value=\"5.0000000000000000\"",
            "value=\"inf\"",
        ),
    ]);
    assert_eq!(
        definition(&result, "Section")["derivation"],
        cadmpeg_core::json!({
            "kind": "section",
            "of": "fcstd:model:drawing#Front:entity",
            "normal": [1.0, 0.0, 0.0]
        })
    );
    assert_eq!(
        definition(&result, "Detail")["derivation"],
        cadmpeg_core::json!({
            "kind": "detail",
            "of": "fcstd:model:drawing#Front:entity",
            "mark": "1",
            "center": [0.0, 0.0]
        })
    );
    for (name, property) in [("Section", "SectionOrigin"), ("Detail", "Radius")] {
        assert_loss(
            &result,
            FreecadLossCode::DrawingFactUnstated,
            &format!("#{name}:entity does not state {property}"),
        );
    }
}

/// The pictures that the presentation of object `name` shows, with their type.
fn pictures(result: &DecodeResult, name: &str) -> Vec<(Option<String>, Vec<u8>)> {
    let (_, shown) = crate::test_support::presentation(result.ir(), name);
    let picture = |id: &AssetId| {
        let mut assets = result.ir().model.assets.iter();
        let asset = assets.find(|asset| asset.id == *id).expect("the asset");
        let AssetContent::Embedded { data } = &asset.content else {
            panic!("the picture is {:?}", asset.content);
        };
        let media_type = asset.media_type.as_ref();
        (
            media_type.map(|media_type| media_type.as_str().to_owned()),
            data.as_bytes().to_vec(),
        )
    };
    shown.assets.iter().map(picture).collect()
}

#[test]
fn a_symbol_text_is_a_picture_an_option_or_a_loss() {
    let fixture =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw_annotations.FCStd");
    let stored = |text| {
        edited(
            fixture,
            &[("Symbol", "Symbol", "\"cc0_template.svg\"", text)],
        )
    };
    let picture = br#"<svg id="a"/>"#.to_vec();
    for (bytes, option, picture, unstated) in [
        (
            fixture.to_vec(),
            Some(literal("text", "cc0_template.svg")),
            None,
            false,
        ),
        (
            stored("\"&lt;svg id=&quot;a&quot;/&gt;\""),
            None,
            Some(picture),
            false,
        ),
        (stored("\"&lt;svg&gt;\""), None, None, true),
        (stored("\"&lt;html/&gt;\""), None, None, true),
    ] {
        let result = decode(bytes);
        assert_valid_document(result.ir());
        let (annotation, _) = crate::test_support::presentation(result.ir(), "Symbol");
        let options = json::to_value(&annotation.native_options).expect("options");
        assert_eq!(options.get("fcstd:Symbol"), option.as_ref());
        let shown = picture.map(|picture| (Some("image/svg+xml".to_owned()), picture));
        assert_eq!(pictures(&result, "Symbol"), Vec::from_iter(shown));
        let named = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.ends_with("does not state Symbol"));
        assert_eq!(named, unstated);
    }
}

#[test]
fn each_symbol_of_a_page_has_its_own_picture() {
    let result = decode(DISTANCES.to_vec());
    for name in ["MarkPage", "MarkUpright", "MarkTurned"] {
        let shown = pictures(&result, name);
        let [(Some(media_type), picture)] = shown.as_slice() else {
            panic!("{name}: {shown:?}");
        };
        assert_eq!(media_type, "image/svg+xml");
        let text = std::str::from_utf8(picture).expect("SVG text");
        assert!(
            text.starts_with("<svg ") && text.ends_with("</svg>"),
            "{text}"
        );
    }
}

/// The curves of the cosmetic page's view, as JSON.
fn cosmetic_curves(result: &DecodeResult) -> Vec<serde_json::Value> {
    definition(result, "View")["curves"]
        .as_array()
        .expect("curves")
        .clone()
}

#[track_caller]
fn assert_point(value: &serde_json::Value, expected: [f64; 2], label: &str) {
    for (axis, expected) in expected.into_iter().enumerate() {
        let stated = value[axis].as_f64().expect("a coordinate");
        assert!(
            (stated - expected).abs() < 1e-9,
            "{label}: {value:?} is not {expected} on axis {axis}"
        );
    }
}

/// The lines the view shows at scale 2. The leg of the plate has its middle
/// line from (-20, 20) to (-20, -15), and the two vertices are at (5, -45) and
/// (-5, 15).
#[test]
fn center_lines_have_their_adjustment_and_y_up() {
    let result = decode(COSMETIC.to_vec());
    assert_valid_document(result.ir());
    let curves = cosmetic_curves(&result);
    let lines = curves
        .iter()
        .filter(|curve| curve["source"] == "center_line")
        .collect::<Vec<_>>();
    // The middle of each line, half its length, and its direction in degrees.
    let leg = -90.0;
    let corners = 60.0_f64.atan2(-10.0).to_degrees();
    let half_corners = 925.0_f64.sqrt();
    let expected = [
        ([-20.0, 2.5], 17.5, leg),
        ([-20.0, 2.5], 17.5, leg),
        ([-17.0, 2.5], 17.5, leg),
        ([-20.0, 4.5], 17.5, leg),
        ([-20.0, 2.5], 17.5, leg + 30.0),
        ([-20.0, 2.5], 19.5, leg),
        ([-17.0, 4.5], 19.5, leg + 30.0),
        ([-20.0, 2.5], 17.5, leg + 30.0),
        ([0.0, -15.0], half_corners, corners),
        ([3.0, -15.0], half_corners - 2.0, corners + 30.0 + 180.0),
        ([0.0, -1.5], 30.0, -20.0),
    ];
    assert_eq!(lines.len(), expected.len());
    for (index, (line, (middle, half, degrees))) in lines.iter().zip(expected).enumerate() {
        let (sin, cos) = f64::to_radians(degrees).sin_cos();
        let label = format!("line {index}");
        let geometry = &line["geometry"];
        assert_eq!(geometry["kind"], "line", "{label}");
        assert_point(
            &geometry["start"],
            [middle[0] - half * cos, middle[1] - half * sin],
            &label,
        );
        assert_point(
            &geometry["end"],
            [middle[0] + half * cos, middle[1] + half * sin],
            &label,
        );
    }
}

#[test]
fn cosmetic_lines_circles_and_arcs_have_y_up() {
    let result = decode(COSMETIC.to_vec());
    let curves = cosmetic_curves(&result);
    let geometry = curves
        .iter()
        .filter(|curve| curve["source"] == "cosmetic")
        .map(|curve| &curve["geometry"])
        .collect::<Vec<_>>();
    let [line, circle, small, large] = geometry.as_slice() else {
        panic!("four cosmetic curves, not {}", geometry.len());
    };
    assert_point(&line["start"], [-10.0, -12.0], "line");
    assert_point(&line["end"], [4.0, 8.0], "line");
    assert_eq!(circle["kind"], "circle");
    assert_point(&circle["center"], [5.0, -6.0], "circle");
    assert_eq!(circle["radius"].as_f64(), Some(3.0));
    for (arc, center, [start, middle, end]) in [
        (small, [5.0, -6.0], [10.0, 45.0, 80.0]),
        (large, [-5.0, -6.0], [10.0, 145.0, 280.0]),
    ] {
        assert_eq!(arc["kind"], "arc");
        assert_point(&arc["center"], center, "arc");
        for (name, degrees) in [("start", start), ("middle", middle), ("end", end)] {
            let (sin, cos) = f64::to_radians(degrees).sin_cos();
            assert_point(
                &arc[name],
                [center[0] + 4.0 * cos, center[1] + 4.0 * sin],
                name,
            );
        }
    }
    for code in [
        FreecadLossCode::DrawingCosmeticEdgeNotTransferred,
        FreecadLossCode::DrawingCenterLineNotTransferred,
    ] {
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.note(String::new()).code));
    }
}

#[test]
fn a_center_line_that_its_extension_leaves_no_length_stays_native() {
    // The flipped line through two vertices becomes shorter by its extension.
    let inverted = edited(
        COSMETIC,
        &[(
            "View",
            "CenterLines",
            "<Extend value=\"4.0000000000000000\"/>",
            "<Extend value=\"70.0000000000000000\"/>",
        )],
    );
    let result = decode(inverted);
    assert_valid_document(result.ir());
    assert_eq!(cosmetic_curves(&result).len(), 14);
    assert_loss(
        &result,
        FreecadLossCode::DrawingCenterLineNotTransferred,
        "CenterLine 9 is not transferred",
    );
}

/// The definition of annotation `role` of object `name`.
fn annotation(result: &DecodeResult, name: &str, role: &str) -> serde_json::Value {
    let mut annotations = result.ir().model.pmi.iter();
    let annotation = annotations
        .find(|annotation| annotation.id.as_str() == format!("fcstd:model:pmi#{name}:{role}"))
        .unwrap_or_else(|| panic!("{name}:{role}"));
    json::to_value(&annotation.definition).expect("definition")
}

/// A pair of references: the name of its dimensions, the distance, its parts
/// along the sheet in the upright and the turned view, and the anchors.
type Pair<'a> = (&'a str, f64, [f64; 2], [f64; 2], &'a [[f64; 2]]);

#[test]
fn a_distance_with_two_references_has_the_value_and_the_points_that_freecad_measures() {
    let result = decode(DISTANCES.to_vec());
    assert_valid_document(result.ir());
    // The values that FreeCAD computes for the whole distance and for its
    // parts along the axes of the sheet, upright and turned by 30 degrees,
    // and the points in the frame of the view.
    let slanted = [[-22.5, -20.0], [-34.956_747, 3.356_401]];
    let foot = [[-15.233_564, 13.875_433], [-2.5, -10.0]];
    let vertices = [[-22.5, -20.0], [-2.5, -10.0]];
    let cases: [Pair; 8] = [
        (
            "OneEdge",
            17.0,
            [15.0, 8.0],
            [8.990_381, 14.428_203],
            &[[-22.5, 10.0], [-37.5, 2.0]],
        ),
        (
            "Vertices",
            22.360_680,
            [20.0, 10.0],
            [12.320_508, 18.660_254],
            &vertices,
        ),
        (
            "VerticesReversed",
            22.360_680,
            [20.0, 10.0],
            [12.320_508, 18.660_254],
            &[vertices[1], vertices[0]],
        ),
        ("ParallelEdges", 10.0, [0.0, 10.0], [5.0, 8.660_254], &[]),
        (
            "EdgesApart",
            50.0,
            [40.0, 30.0],
            [49.641_016, 5.980_762],
            &[[37.5, -10.0], [-2.5, 20.0]],
        ),
        (
            "SlantedEdge",
            26.470_588,
            [12.456_747, 23.356_401],
            [22.466_060, 13.998_863],
            &slanted,
        ),
        (
            "VertexEdge",
            20.0,
            [20.0, 0.0],
            [17.320_508, 10.0],
            &[[-2.5, -10.0], [-22.5, -10.0]],
        ),
        (
            "EdgeVertex",
            27.058_824,
            [12.733_564, 23.875_433],
            [22.965_306, 14.309_949],
            &foot,
        ),
    ];
    for (name, whole, upright, turned, points) in cases {
        for (view, parts) in [("Upright", upright), ("Turned", turned)] {
            for (suffix, expected) in [("", whole), ("X", parts[0]), ("Y", parts[1])] {
                let name = format!("{view}{name}{suffix}");
                let dimension = annotation(&result, &name, "dimension");
                let value = dimension["nominal"]["value"]["value"]
                    .as_f64()
                    .unwrap_or_else(|| panic!("{name}: {dimension}"));
                assert!((value - expected).abs() < 1.0e-6, "{name}: {value}");
                let presentation = annotation(&result, &name, "presentation");
                let anchors = presentation["form"]["anchors"].as_array().expect("anchors");
                assert_eq!(anchors.len(), points.len(), "{name}: {anchors:?}");
                for (anchor, point) in anchors.iter().zip(points) {
                    for axis in 0..2 {
                        let at = anchor[axis].as_f64().expect("a coordinate");
                        assert!((at - point[axis]).abs() < 1.0e-6, "{name}: {anchors:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_distance_without_a_value_and_without_points_is_a_loss() {
    // Without the rotation of its view, a distance along an axis of the sheet
    // has no value. Between parallel edges it has no points either.
    let turned = [("Turned", "Rotation", "name=\"Rotation\"", "name=\"Unread\"")];
    let result = decode(edited(DISTANCES, &turned));
    let code = FreecadLossCode::DrawingDimensionGeometryNotTransferred
        .note(String::new())
        .code;
    let lost = |name: &str| {
        let owner = format!("fcstd:native:object#{name}:");
        let mut losses = result.report().losses.iter();
        losses.any(|loss| loss.code == code && loss.message.starts_with(&owner))
    };
    for name in ["TurnedParallelEdgesX", "TurnedParallelEdgesY"] {
        assert!(lost(name), "{name}");
        let presentation = annotation(&result, name, "presentation");
        assert_eq!(presentation["form"]["anchors"], cadmpeg_core::json!([]));
    }
    for name in [
        "UprightParallelEdgesX",
        "TurnedParallelEdges",
        "TurnedVerticesX",
    ] {
        assert!(!lost(name), "{name}");
    }
}

#[test]
fn a_note_on_a_view_keeps_its_offset_from_the_centre_at_any_scale_and_rotation() {
    let result = decode(DISTANCES.to_vec());
    for (name, on, at) in [
        ("Page", "Page", [40.0, 30.0]),
        ("Upright", "Upright", [10.0, 7.0]),
        ("Turned", "Turned", [10.0, 7.0]),
    ] {
        for kind in ["Note", "Mark"] {
            let presentation = annotation(&result, &format!("{kind}{name}"), "presentation");
            let placement = &presentation["placement"]["value"];
            assert_eq!(
                (&placement["on"], &placement["at"]),
                (
                    &cadmpeg_core::json!(format!("fcstd:model:drawing#{on}:entity")),
                    &cadmpeg_core::json!(at)
                ),
                "{kind}{name}"
            );
        }
    }
}

#[test]
fn a_distance_whose_saved_vertex_is_not_in_the_view_has_a_loss() {
    let name = "UprightVertices.SavedGeometry.0.brp";
    let moved = rewrite_entry(DISTANCES, name, |bytes| {
        let shape = std::str::from_utf8(bytes).expect("shape text");
        assert!(shape.contains("-22.500000000000000"), "{shape}");
        shape
            .replace("-22.500000000000000", "-21.500000000000000")
            .into_bytes()
    });
    let result = decode(moved);
    assert!(annotation(&result, "UprightVertices", "dimension")["nominal"].is_null());
    assert_loss(
        &result,
        FreecadLossCode::DrawingDimensionGeometryNotTransferred,
        "UprightVertices: the saved reference geometry states no value and no anchors",
    );
}
