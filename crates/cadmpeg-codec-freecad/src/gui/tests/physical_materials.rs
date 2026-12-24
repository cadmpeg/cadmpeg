// SPDX-License-Identifier: Apache-2.0
//! The physical material of an object reaches its shape appearances.

use super::list_counts::recipe;
use super::*;
use crate::test_support::test_archive::rewrite_entry;
use cadmpeg_ir::appearance::AppearanceTarget;

const STORED: &str = "7f9fd73b-50c9-41d8-b7b2-575a030c1eeb";

/// The name and the physical material of each shape material.
fn shape_materials(source: Vec<u8>) -> Vec<(String, Option<String>)> {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_valid_document(decoded.ir());
    decoded
        .ir()
        .model
        .appearances
        .iter()
        .filter(|appearance| {
            appearance
                .id
                .as_str()
                .starts_with("fcstd:appearance:shape-material#")
        })
        .map(|appearance| {
            (
                appearance.name.clone().unwrap(),
                appearance.physical_token.clone(),
            )
        })
        .collect()
}

#[test]
fn an_object_material_is_on_the_appearances_of_that_object_only() {
    let materials = shape_materials(recipe("1.1.4-F11b"));
    let named = |provider: &str| {
        materials
            .iter()
            .filter(|(name, _)| name.starts_with(provider))
            .map(|(_, material)| material.as_deref())
            .collect::<Vec<_>>()
    };
    assert_eq!(named("Body face"), [Some(STORED)]);
    assert_eq!(named("Pad face"), [Some(STORED); 6]);
    // A datum plane stores no material.
    assert_eq!(named("XY_Plane face"), [None]);
}

#[test]
fn an_empty_material_identity_names_no_material() {
    let source = rewrite_entry(&recipe("1.1.4-F11b"), "Document.xml", |bytes| {
        std::str::from_utf8(bytes)
            .unwrap()
            .replace(STORED, "")
            .into_bytes()
    });
    assert!(shape_materials(source)
        .iter()
        .all(|(_, material)| material.is_none()));
}

const BODY_MATERIAL: &str = "00000000-0000-4000-8000-000000000001";
const TIP_MATERIAL: &str = "00000000-0000-4000-8000-000000000002";

/// The physical material of the appearance on each face.
fn face_materials(source: Vec<u8>) -> Vec<Option<String>> {
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_valid_document(decoded.ir());
    let model = &decoded.ir().model;
    decoded
        .ir()
        .geometry
        .faces
        .iter()
        .map(|face| {
            let target = AppearanceTarget::Face(face.id.clone()).into();
            let binding = model
                .appearance_bindings
                .iter()
                .find(|binding| binding.target == target)
                .expect("a face with an appearance");
            model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .unwrap()
                .physical_token
                .clone()
        })
        .collect()
}

/// Gives the material of `object`, which must store one, another identity.
fn with_material(document: &str, object: &str, uuid: &str) -> String {
    let (before, data) = document
        .split_once(&format!(r#"<Object name="{object}""#))
        .unwrap();
    let (own, _) = data.split_once("</Object>").unwrap();
    assert_eq!(own.matches(STORED).count(), 1);
    format!(
        r#"{before}<Object name="{object}"{}"#,
        data.replacen(STORED, uuid, 1)
    )
}

#[test]
fn faces_that_show_the_tip_have_the_material_of_the_body() {
    for (body, tip, expected) in [
        (BODY_MATERIAL, TIP_MATERIAL, Some(BODY_MATERIAL)),
        ("", TIP_MATERIAL, None),
        (BODY_MATERIAL, "", Some(BODY_MATERIAL)),
    ] {
        let source = rewrite_entry(&recipe("1.1.4-F11b"), "Document.xml", |bytes| {
            let document = std::str::from_utf8(bytes).unwrap();
            let document = with_material(document, "Body", body);
            with_material(&document, "Pad", tip).into_bytes()
        });
        let materials = face_materials(source);
        assert_eq!(materials.len(), 6);
        assert!(
            materials
                .iter()
                .all(|material| material.as_deref() == expected),
            "{body:?} {tip:?}: {materials:?}"
        );
    }
}

/// The Body of this version stores a color for each face. It stores no
/// material, so the test adds one.
#[test]
fn a_face_color_has_the_material_of_its_object() {
    let source = rewrite_entry(&recipe("0.21.2-F11b"), "Document.xml", |bytes| {
        let document = std::str::from_utf8(bytes).unwrap();
        assert!(!document.contains("ShapeMaterial"));
        let count = r#"<Properties Count="10""#;
        let (before, body) = document.split_once(r#"<Object name="Body""#).unwrap();
        let (head, properties) = body.split_once(count).unwrap();
        let (attributes, rest) = properties.split_once('>').unwrap();
        assert!(!head.contains("</Object>"));
        format!(
            r#"{before}<Object name="Body"{head}<Properties Count="11"{attributes}><Property name="ShapeMaterial" type="Materials::PropertyMaterial"><PropertyMaterial uuid="{BODY_MATERIAL}"/></Property>{rest}"#
        )
        .into_bytes()
    });
    let materials = face_materials(source);
    assert_eq!(materials.len(), 6);
    assert!(
        materials
            .iter()
            .all(|material| material.as_deref() == Some(BODY_MATERIAL)),
        "{materials:?}"
    );
}
