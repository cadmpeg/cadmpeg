// SPDX-License-Identifier: Apache-2.0
//! The physical material of an object reaches its shape appearances.

use super::list_counts::recipe;
use super::*;
use crate::test_support::test_archive::rewrite_entry;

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
