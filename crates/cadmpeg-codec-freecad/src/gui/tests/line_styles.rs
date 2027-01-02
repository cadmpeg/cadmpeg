// SPDX-License-Identifier: Apache-2.0
//! Colors, sizes, and styles of a provider's lines and points.

use super::*;
use crate::test_support::test_archive::rewrite_entry;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::topology::Color;

const GUI_MODEL: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/gui_appearance.FCStd"
));

fn with_gui(source: &[u8], edits: &[(&str, &str)]) -> Vec<u8> {
    rewrite_entry(source, "GuiDocument.xml", |bytes| {
        let mut gui = std::str::from_utf8(bytes).unwrap().to_owned();
        for (from, to) in edits {
            assert!(gui.contains(from), "{from}");
            gui = gui.replace(from, to);
        }
        gui.into_bytes()
    })
}

fn decode(source: Vec<u8>) -> DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

fn edge_appearance(decoded: &DecodeResult) -> &Appearance {
    let model = &decoded.ir().model;
    let mut used = model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Edge(_)))
        .map(|binding| &binding.appearance)
        .collect::<Vec<_>>();
    used.dedup();
    let [id] = used.as_slice() else {
        panic!("one edge appearance: {used:?}");
    };
    model
        .appearances
        .iter()
        .find(|appearance| appearance.id == **id)
        .unwrap()
}

fn line_width(appearance: &Appearance) -> Option<f64> {
    appearance
        .properties
        .iter()
        .find(|(name, _)| name.as_str() == "line_width")
        .map(|(_, width)| width.get())
}

const NO_LINE_COLOR: (&str, &str) = (r#"name="LineColor""#, r#"name="OtherColor""#);
const NO_LINE_ARRAY: (&str, &str) = (r#"name="LineColorArray""#, r#"name="OtherColorArray""#);

#[test]
fn a_line_material_gives_the_color_where_no_line_color_is_stored() {
    let source = with_gui(GUI_MODEL, &[NO_LINE_COLOR, NO_LINE_ARRAY]);
    let decoded = decode(source);
    let appearance = edge_appearance(&decoded);
    assert_eq!(
        appearance.base_color,
        Some(Color::from_rgba8(0x1a, 0x1a, 0x1a, 0xff))
    );
    assert_eq!(line_width(appearance), Some(2.5));
    assert_valid_document(decoded.ir());
}

#[test]
fn the_transparency_of_a_line_material_gives_its_opacity() {
    let stored = r#"diffuseColor="437918463" specularColor="255" emissiveColor="255" shininess="1.0000000000000000" transparency="0.0000000000000000""#;
    for (packed, transparency, alpha, refused) in [
        ("437918208", "0.0000000000000000", 1.0, false),
        ("437918463", "0.2500000000000000", 0.75, false),
        ("437918208", "2.0000000000000000", 1.0, true),
        ("437918463", "2.0000000000000000", 1.0, true),
        ("437918208", "-0.5", 1.0, true),
    ] {
        let changed = stored
            .replace("437918463", packed)
            .replace("0.0000000000000000", transparency);
        let decoded = decode(with_gui(
            GUI_MODEL,
            &[NO_LINE_COLOR, NO_LINE_ARRAY, (stored, &changed)],
        ));
        assert_eq!(
            edge_appearance(&decoded).base_color,
            Color::from_rgba8(0x1a, 0x1a, 0x1a, 0xff).with_alpha(alpha),
            "{packed} {transparency}"
        );
        let named = format!("LineMaterial stores the transparency \"{transparency}\"");
        assert_eq!(
            decoded.report().losses.iter().any(|loss| {
                loss.code.local_code() == "appearance.state-not-transferred"
                    && loss.message.contains(&named)
            }),
            refused,
            "{packed} {transparency}"
        );
    }
}

#[test]
fn a_color_array_keeps_the_width_where_no_default_color_is_stored() {
    let source = with_gui(
        GUI_MODEL,
        &[
            NO_LINE_COLOR,
            (r#"name="LineMaterial""#, r#"name="OtherMaterial""#),
        ],
    );
    let decoded = decode(source);
    let appearance = edge_appearance(&decoded);
    assert_eq!(
        appearance.base_color,
        Some(Color::from_rgba8(0x1a, 0x1a, 0x1a, 0xff))
    );
    assert_eq!(line_width(appearance), Some(2.5));
}

#[test]
fn a_width_without_any_color_gives_an_appearance_without_a_color() {
    let source = with_gui(
        GUI_MODEL,
        &[
            NO_LINE_COLOR,
            NO_LINE_ARRAY,
            (r#"name="LineMaterial""#, r#"name="OtherMaterial""#),
        ],
    );
    let decoded = decode(source);
    let appearance = edge_appearance(&decoded);
    assert_eq!(appearance.base_color, None);
    assert_eq!(line_width(appearance), Some(2.5));
}

#[test]
fn a_draw_style_other_than_zero_stays_native_with_a_loss() {
    for (style, expected) in [("0", 0), ("2", 1)] {
        let property = r#"<Property name="DrawStyle" type="App::PropertyEnumeration" status="1">
                    <Integer value="0"/>"#;
        let replaced = property.replace(r#"value="0""#, &format!(r#"value="{style}""#));
        let decoded = decode(with_gui(GUI_MODEL, &[(property, &replaced)]));
        let messages = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "appearance.line-style-not-transferred")
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>();
        assert_eq!(messages.len(), expected);
        assert!(messages
            .iter()
            .all(|message| message.contains("DrawStyle 2")));
    }
}

#[test]
fn a_refused_size_names_the_stored_value() {
    let decoded = decode(with_gui(
        GUI_MODEL,
        &[(
            r#"<Float value="2.5000000000000000"/>"#,
            r#"<Float value="-3"/>"#,
        )],
    ));
    let messages = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "appearance.primitive-size-not-transferred")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("line size -3 "), "{}", messages[0]);
}

#[test]
fn a_size_that_is_no_number_keeps_the_color_and_is_reported() {
    let decoded = decode(with_gui(
        GUI_MODEL,
        &[
            NO_LINE_ARRAY,
            (
                r#"<Float value="2.5000000000000000"/>"#,
                r#"<Float value="abc"/>"#,
            ),
        ],
    ));
    let appearance = edge_appearance(&decoded);
    assert!(appearance.base_color.is_some());
    assert_eq!(line_width(appearance), None);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "appearance.primitive-size-not-transferred"));
}
