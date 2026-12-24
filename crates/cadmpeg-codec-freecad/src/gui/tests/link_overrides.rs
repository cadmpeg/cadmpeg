// SPDX-License-Identifier: Apache-2.0
//! A link's own material holds over what the linked object states.

use super::list_counts::recipe;
use super::*;
use crate::test_support::test_archive::rewrite_entry;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearancePrecedence, AppearanceTarget};
use cadmpeg_ir::topology::Color;

const OVERRIDE_LOSS: &str = "appearance.link-override-not-transferred";
const SWITCH_ON: &str = r#"<Property name="OverrideMaterial" type="App::PropertyBool" status="1">
                    <Bool value="true"/>"#;

/// Decodes the recipe after `edit` of its GUI document.
fn decode_edited(edit: impl Fn(&str) -> String) -> DecodeResult {
    let source = rewrite_entry(&recipe("1.1.4-A10a"), "GuiDocument.xml", |bytes| {
        edit(std::str::from_utf8(bytes).unwrap()).into_bytes()
    });
    FcstdCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

fn occurrence_bindings(decoded: &DecodeResult) -> Vec<&AppearanceBinding> {
    decoded
        .ir()
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Occurrence(_)))
        .collect()
}

fn override_losses(decoded: &DecodeResult) -> Vec<&str> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == OVERRIDE_LOSS)
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_link_material_is_an_outer_binding_of_that_link_only() {
    let decoded = decode_edited(str::to_owned);
    assert_valid_document(decoded.ir());
    let model = &decoded.ir().model;
    let bindings = occurrence_bindings(&decoded);
    let [binding] = bindings.as_slice() else {
        panic!("one of two links has its own material: {bindings:?}");
    };
    assert_eq!(binding.precedence, Some(AppearancePrecedence::Outer));
    let AppearanceTarget::Occurrence(target) = &binding.target.entity else {
        panic!("an occurrence: {:?}", binding.target);
    };
    let occurrence = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id == *target)
        .unwrap();
    assert_eq!(
        occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some("fcstd:native:object#P01a")
    );
    let appearance = model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .unwrap();
    assert_eq!(
        appearance.base_color,
        Some(Color::from_rgba8(0, 0, 0xff, 0xff))
    );
    assert!(override_losses(&decoded).is_empty());
}

#[test]
fn the_material_of_a_link_that_does_not_override_states_nothing() {
    let decoded = decode_edited(|gui| {
        assert!(gui.contains(SWITCH_ON));
        gui.replace(SWITCH_ON, &SWITCH_ON.replace("true", "false"))
    });
    assert!(occurrence_bindings(&decoded).is_empty());
    assert!(override_losses(&decoded).is_empty());
}

#[test]
fn the_transparency_of_a_link_material_gives_its_opacity() {
    let stored = r#"shininess="0.8999999761581421" transparency="0.0000000000000000""#;
    let decoded = decode_edited(|gui| {
        assert!(gui.contains(stored));
        gui.replace(
            stored,
            r#"shininess="0.8999999761581421" transparency="0.25""#,
        )
    });
    let bindings = occurrence_bindings(&decoded);
    let appearance = decoded
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == bindings[0].appearance)
        .unwrap();
    assert_eq!(appearance.base_color.map(Color::a), Some(0.75));
}

#[test]
fn an_override_outside_the_color_domain_or_of_elements_is_a_loss() {
    let transparency = r#"transparency="0.0000000000000000""#;
    let decoded = decode_edited(|gui| gui.replace(transparency, r#"transparency="2""#));
    assert!(occurrence_bindings(&decoded).is_empty());
    let losses = override_losses(&decoded);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("P01a"), "{}", losses[0]);

    let decoded = decode_edited(|gui| {
        gui.replacen(r#"<BoolList value=""/>"#, r#"<BoolList value="01"/>"#, 1)
    });
    assert_eq!(occurrence_bindings(&decoded).len(), 1);
    let losses = override_losses(&decoded);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("OverrideMaterialList"), "{}", losses[0]);
}
