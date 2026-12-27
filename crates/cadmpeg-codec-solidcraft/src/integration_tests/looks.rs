// SPDX-License-Identifier: Apache-2.0
//! Looks through the whole decode.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_test_support::appearance::{shown_color, stated_color};

use crate::loss::SolidcraftLossCode;
use crate::SolidcraftCodec;

#[test]
fn a_look_with_an_opacity_outside_the_unit_interval_is_opaque_and_is_named() {
    let bytes = crate::test_support::cached_design_editing(|document| {
        document["appearances"] = json!({
            "bodies": {"Body1": {"name": "Custom", "color": [255, 0, 0], "opacity": 1.5}},
            "faces": [{"body": "Body1", "point": [10.0, 0.0, 2.0], "name": "F2:side",
                       "look": {"name": "Blue", "color": [0, 0, 255], "opacity": 0.25}}]
        });
    });
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let geometry = &result.ir().geometry;
    let body = shown_color(result.ir(), &geometry.bodies[0].id).unwrap();
    assert_eq!(
        (body.r(), body.g(), body.b(), body.a()),
        (1.0, 0.0, 0.0, 1.0)
    );
    let face = geometry
        .faces
        .iter()
        .find_map(|face| stated_color(result.ir(), &face.id))
        .unwrap();
    assert_eq!((face.b(), face.a()), (1.0, 0.25));
    let mut opacities: Vec<_> = result
        .ir()
        .model
        .appearances
        .iter()
        .map(|look| (look.name.as_deref(), look.base_color.unwrap().a()))
        .collect();
    opacities.sort_by_key(|(name, _)| *name);
    assert_eq!(opacities, [(Some("Blue"), 0.25), (Some("Custom"), 1.0)]);
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SolidcraftLossCode::LookOpacityUnread.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        losses,
        ["looks whose opacity is not in 0 to 1 are read as opaque: \"Custom\" (1.5)"]
    );
}

/// The decode of the cached design with `edit` applied to its document: the
/// texts of its look losses, and its unread `appearances` classes.
fn looks(edit: impl FnOnce(&mut serde_json::Value)) -> (CadIr, Vec<String>, bool) {
    let bytes = crate::test_support::cached_design_editing(edit);
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    let unread = !super::unread_content::marks(&result, "appearances").is_empty();
    (result.ir().clone(), codes, unread)
}

#[test]
fn a_look_that_finds_no_body_or_face_is_reported() {
    let red = json!({"color": [255, 0, 0], "opacity": 1.0});
    let code = SolidcraftLossCode::LookUnplaced.kind().to_string();
    for appearances in [
        json!({"faces": [{"body": "Body1", "name": "F1:missing", "look": red}]}),
        json!({"faces": [{"body": "Body1", "point": [10.0, 0.0, 2.0], "look": red}]}),
        json!({"faces": [{"body": "Gone", "name": "F2:side", "look": red}]}),
        json!({"faces": [{"name": "F2:side", "look": red}]}),
        json!({"faces": [{"body": "Body1", "name": "F2:side", "look": {"color": "red"}}]}),
        json!({"bodies": {"Gone": red}}),
        json!({"bodies": {"Body1": {"color": [255, 0]}}}),
    ] {
        let (ir, codes, unread) = looks(|document| document["appearances"] = appearances.clone());
        assert!(codes.contains(&code), "{appearances}: {codes:?}");
        assert!(unread, "{appearances}");
        assert!(ir.model.appearance_bindings.is_empty(), "{appearances}");
    }
    let (_, codes, unread) = looks(|document| {
        document["appearances"] = json!({"bodies": {"Body1": red},
            "faces": [{"body": "Body1", "name": "F2:side", "look": red}]});
    });
    assert!(!codes.contains(&code) && !unread, "{codes:?}");
}

#[test]
fn a_look_keeps_each_numeric_parameter_and_reports_the_others() {
    let code = SolidcraftLossCode::LookParameterUnread.kind().to_string();
    let body = |pbr: serde_json::Value| {
        looks(move |document| {
            document["appearances"] =
                json!({"bodies": {"Body1": {"color": [255, 0, 0], "pbr": pbr}}});
        })
    };
    let (ir, codes, unread) = body(json!({"metallic": 1, "roughness": 0.25}));
    let properties =
        cadmpeg_core::serde_erase::json::to_value(&ir.model.appearances[0].properties).unwrap();
    assert_eq!(properties, json!({"metallic": 1.0, "roughness": 0.25}));
    assert!(!codes.contains(&code) && !unread, "{codes:?}");
    let (ir, codes, unread) = body(json!({"metallic": 1, "map": "wood.png"}));
    assert_eq!(ir.model.appearances[0].properties.len(), 1);
    assert!(codes.contains(&code) && unread, "{codes:?}");
}

#[test]
fn an_opacity_that_is_not_a_number_is_opaque_and_is_named() {
    let code = SolidcraftLossCode::LookOpacityUnread.kind().to_string();
    let body = |opacity: serde_json::Value| {
        looks(move |document| {
            document["appearances"] =
                json!({"bodies": {"Body1": {"color": [255, 0, 0], "opacity": opacity}}});
        })
    };
    for opacity in [json!("0.5"), json!([0.5]), json!(-0.5)] {
        let (ir, codes, _) = body(opacity.clone());
        let look = &ir.model.appearances[0];
        assert_eq!(look.base_color.unwrap().a(), 1.0, "{opacity}");
        assert!(codes.contains(&code), "{opacity}: {codes:?}");
    }
    let (_, codes, _) = body(json!(null));
    assert!(!codes.contains(&code), "{codes:?}");
}

#[test]
fn a_material_whose_look_has_no_colour_that_reads_is_reported() {
    let code = SolidcraftLossCode::LookUnplaced.kind().to_string();
    let material = |color: serde_json::Value| {
        looks(move |document| {
            document["appearances"] = json!({});
            document["materials"] = json!({"Body1": "Brass"});
            document["user_materials"] =
                json!([{"name": "Brass", "density": 8.4, "appearance": {"color": color}}]);
        })
    };
    let (_, codes, _) = material(json!([255, 0, 300]));
    assert!(codes.contains(&code), "{codes:?}");
    let (_, codes, _) = material(json!([255, 0, 30]));
    assert!(!codes.contains(&code), "{codes:?}");
}

#[test]
fn a_look_of_a_design_without_cached_bodies_is_reported() {
    let mut document = crate::test_support::box_document("solidcraft/57");
    let code = SolidcraftLossCode::LookUnplaced.kind().to_string();
    let codes =
        |document: &serde_json::Value| super::loss_codes(&serde_json::to_vec(document).unwrap());
    assert!(!codes(&document).contains(&code));
    document["appearances"] = json!({"bodies": {"Body1": {"color": [255, 0, 0]}}});
    assert!(codes(&document).contains(&code));
}

#[test]
fn a_body_without_a_name_is_visible_where_the_design_states_visibility() {
    use cadmpeg_ir::topology::{Body, BodyKind};

    let document = json!({"visibility": {"hidden_bodies": ["Body1"]}});
    let mut looks = crate::look::Looks::new(document.as_object());
    let mut visible = |name: Option<&str>| {
        let mut body = Body {
            id: cadmpeg_ir::ids::BodyId::mint("synthetic:test:body#1").unwrap(),
            kind: BodyKind::General,
            transform: None,
            name: name.map(str::to_owned),
            color: None,
            visible: None,
            unstated: None,
        };
        looks.body(&mut body, &[], &[]);
        body.visible
    };
    assert_eq!(visible(None), Some(true));
    assert_eq!(visible(Some("Body1")), Some(false));
    assert_eq!(visible(Some("Body2")), Some(true));
}
