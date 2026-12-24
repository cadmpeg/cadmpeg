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

/// Decodes `objects` with one overriding view provider for `name`.
fn decode_override(objects: &str, data: &str, name: &str) -> DecodeResult {
    let document = format!(
        r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Part::Feature" name="Original"/>{objects}</Objects><ObjectData Count="2"><Object name="Original"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="shape"/></Property></Properties></Object>{data}</ObjectData></Document>"#
    );
    let gui = format!(
        r#"<Document SchemaVersion="1"><ViewProviderData Count="1"><ViewProvider name="{name}"><Properties Count="2"><Property name="OverrideMaterial" type="App::PropertyBool"><Bool value="true"/></Property><Property name="ShapeMaterial" type="App::PropertyMaterial"><PropertyMaterial ambientColor="255" diffuseColor="65535" specularColor="255" emissiveColor="255" shininess="0.5" transparency="0"/></Property></Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#
    );
    let shape = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 0 0 0 0 0 1001000 *\n+1 0 *";
    let decoded = decode_entries(&[
        ("Document.xml", document.as_bytes()),
        ("GuiDocument.xml", gui.as_bytes()),
        ("shape", shape),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    decoded
}

#[test]
fn a_link_array_material_binds_to_each_copy() {
    let decoded = decode_override(
        r#"<Object type="App::Link" name="Link"/>"#,
        r#"<Object name="Link"><Properties Count="3"><Property name="LinkedObject" type="App::PropertyXLink"><XLink file="" name="Original"/></Property><Property name="ElementCount" type="App::PropertyIntegerConstraint"><Integer value="2"/></Property><Property name="ShowElement" type="App::PropertyBool"><Bool value="false"/></Property></Properties></Object>"#,
        "Link",
    );
    let bindings = occurrence_bindings(&decoded);
    let [first, second] = bindings.as_slice() else {
        panic!("two copies: {bindings:?}");
    };
    assert_ne!(first.target, second.target);
    assert_eq!(first.appearance, second.appearance);
    assert!(override_losses(&decoded).is_empty());
}

#[test]
fn an_override_of_an_object_that_is_no_link_is_a_loss() {
    let decoded = decode_override(
        r#"<Object type="App::LinkGroup" name="Group"/>"#,
        r#"<Object name="Group"><Properties Count="0"/></Object>"#,
        "Group",
    );
    assert!(occurrence_bindings(&decoded).is_empty());
    let losses = override_losses(&decoded);
    assert_eq!(losses.len(), 1);
    assert!(losses[0].contains("App::LinkGroup"), "{}", losses[0]);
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
