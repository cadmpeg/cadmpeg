// SPDX-License-Identifier: Apache-2.0
//! A Body with one material shows the face materials of its Tip.

use super::list_counts::recipe;
use super::*;
use crate::test_support::test_archive::rewrite_entry;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::topology::Color;

const ASSUMED: &str = "appearance.tip-face-colors-assumed";

fn decode(source: Vec<u8>) -> DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
}

/// The color bound to each current face, in arena order.
fn face_colors(decoded: &DecodeResult) -> Vec<Option<Color>> {
    let model = &decoded.ir().model;
    decoded
        .ir()
        .geometry
        .faces
        .iter()
        .map(|face| {
            let binding = model
                .appearance_bindings
                .iter()
                .find(|binding| {
                    binding.target.path.is_none()
                        && binding.target.state.is_none()
                        && matches!(&binding.target.entity, AppearanceTarget::Face(id) if *id == face.id)
                })?;
            model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)?
                .base_color
        })
        .collect()
}

fn assumed(decoded: &DecodeResult) -> Vec<&str> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == ASSUMED)
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The same recipe stores the list on the Body in one version and only on the
/// Tip in the other.
#[test]
fn a_tip_list_colors_the_same_faces_as_a_body_list() {
    let body_list = decode(recipe("0.21.2-F11b"));
    let tip_list = decode(recipe("1.1.4-F11b"));
    assert_valid_document(tip_list.ir());
    let colors = face_colors(&tip_list);
    assert_eq!(colors, face_colors(&body_list));
    assert_eq!(colors.len(), 6);
    let red = Color::from_rgba8(0xff, 0, 0, 0xff);
    let blue = Color::from_rgba8(0, 0, 0xff, 0xff);
    assert_eq!(
        colors.iter().filter(|color| **color == Some(red)).count(),
        5
    );
    assert_eq!(
        colors.iter().filter(|color| **color == Some(blue)).count(),
        1
    );
    assert!(assumed(&body_list).is_empty());
    let losses = assumed(&tip_list);
    assert_eq!(losses.len(), 1);
    assert!(
        losses[0].contains("Body") && losses[0].contains("Pad"),
        "{}",
        losses[0]
    );
}

#[test]
fn a_tip_of_another_shape_colors_no_body_face() {
    let source = rewrite_entry(&recipe("1.1.4-F11b"), "Pad.Shape.brp", |bytes| {
        let shape = std::str::from_utf8(bytes).unwrap();
        let corner = "10.000000000000000 15.000000000000000 0.000000000000000\n0 0";
        assert!(shape.contains(corner));
        shape
            .replacen(
                corner,
                "10.000000000000000 15.500000000000000 0.000000000000000\n0 0",
                1,
            )
            .into_bytes()
    });
    let decoded = decode(source);
    assert!(face_colors(&decoded).iter().all(Option::is_none));
    assert!(assumed(&decoded).is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "appearance.state-not-transferred"
            && loss.message.contains("do not agree in order")
    }));
}

#[test]
fn a_hidden_tip_or_another_display_mode_colors_no_body_face() {
    for (reported, property, stored, changed) in [
        (
            true,
            r#"<Property name="DisplayModeBody" type="App::PropertyEnumeration" status="1">"#,
            r#"<Integer value="0"/>"#,
            r#"<Integer value="1"/>"#,
        ),
        (
            false,
            r#"<ViewProvider name="Pad""#,
            r#"<Property name="Visibility" type="App::PropertyBool" status="1">
                    <Bool value="true"/>"#,
            r#"<Property name="Visibility" type="App::PropertyBool" status="1">
                    <Bool value="false"/>"#,
        ),
    ] {
        let source = rewrite_entry(&recipe("1.1.4-F11b"), "GuiDocument.xml", |bytes| {
            let gui = std::str::from_utf8(bytes).unwrap();
            let (before, after) = gui.split_once(property).unwrap();
            assert!(after.contains(stored));
            format!("{before}{property}{}", after.replacen(stored, changed, 1)).into_bytes()
        });
        let decoded = decode(source);
        assert!(face_colors(&decoded).iter().all(Option::is_none));
        assert!(assumed(&decoded).is_empty());
        assert_eq!(
            decoded.report().losses.iter().any(|loss| {
                loss.code.local_code() == "appearance.state-not-transferred"
                    && loss.message.contains("stores 1 as its DisplayModeBody")
            }),
            reported
        );
    }
}
