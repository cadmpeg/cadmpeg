// SPDX-License-Identifier: Apache-2.0
//! What the views of a committed page store beyond their base view, and what
//! stays of a page with a missing or unreadable part.

use cadmpeg_core::serde_erase::json;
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

#[test]
fn a_symbol_text_without_markup_is_an_option_and_a_picture_stays_a_loss() {
    let fixture =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw_annotations.FCStd");
    let markup = edited(
        fixture,
        &[("Symbol", "Symbol", "cc0_template.svg", "&lt;svg/&gt;")],
    );
    for (bytes, option) in [
        (fixture.to_vec(), Some(literal("text", "cc0_template.svg"))),
        (markup, None),
    ] {
        let result = decode(bytes);
        assert_valid_document(result.ir());
        let (annotation, _) = crate::test_support::presentation(result.ir(), "Symbol");
        let options = json::to_value(&annotation.native_options).expect("options");
        assert_eq!(options.get("fcstd:Symbol"), option.as_ref());
        let named = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.ends_with("does not state Symbol"));
        assert_eq!(named, option.is_none());
    }
}
