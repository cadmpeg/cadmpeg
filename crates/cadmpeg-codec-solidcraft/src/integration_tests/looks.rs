// SPDX-License-Identifier: Apache-2.0
//! Looks through the whole decode.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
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
fn cacheless_body_looks_emit_unresolved_bindings_and_keep_unplaced_loss() {
    let mut document = crate::test_support::box_document("solidcraft/57");
    document["appearances"] = json!({
        "bodies": {
            "PartA": {"name": "Red", "color": [255, 0, 0], "opacity": 0.5},
            "PartB": {"name": "Red", "color": [255, 0, 0], "opacity": 0.5},
            "   ": {"name": "Blank", "color": [0, 255, 0], "opacity": 1.0},
            "Bad": {"color": [255, 0]}
        }
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(ir.model.appearance_bindings.len(), 2);
    let mut bound: Vec<_> = ir
        .model
        .appearance_bindings
        .iter()
        .map(|binding| (&binding.target.entity, binding.source_entity_id.as_deref()))
        .collect();
    bound.sort_by_key(|(_, source)| *source);
    assert_eq!(
        bound,
        [
            (
                &cadmpeg_ir::appearance::AppearanceTarget::Unresolved,
                Some("PartA")
            ),
            (
                &cadmpeg_ir::appearance::AppearanceTarget::Unresolved,
                Some("PartB")
            ),
        ]
    );
    let code = SolidcraftLossCode::LookUnplaced.kind().to_string();
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == code));
    assert!(!super::unread_content::marks(&result, "appearances").is_empty());
}

#[test]
fn migrated_format_2_body_looks_decode_and_note_inferred_fields() {
    let mut document = crate::test_support::box_document("solidcraft/2");
    document["appearances"] = json!({"Body1": [255, 128, 0]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.model.appearances.len(), 1);
    let appearance = &ir.model.appearances[0];
    assert_eq!(appearance.name.as_deref(), Some("Custom"));
    let color = appearance.base_color.unwrap();
    assert_eq!(color.a(), 1.0);
    let field_exactness = |field: &str| {
        result
            .source_fidelity()
            .annotations
            .exactness()
            .iter()
            .find(|(key, _)| key.owner() == appearance.id.as_str())
            .and_then(|(_, note)| {
                note.fields()
                    .iter()
                    .find(|(name, _)| name.as_str() == field)
                    .map(|(_, exactness)| *exactness)
            })
    };
    assert_eq!(
        field_exactness("name"),
        Some(cadmpeg_ir::Exactness::Inferred)
    );
    assert_eq!(
        field_exactness("base_color"),
        Some(cadmpeg_ir::Exactness::Inferred)
    );
    assert_eq!(ir.model.appearance_bindings.len(), 1);
    assert_eq!(
        ir.model.appearance_bindings[0].source_entity_id.as_deref(),
        Some("Body1")
    );
}

#[test]
fn a_body_without_a_name_is_visible_where_the_design_states_visibility() {
    use cadmpeg_ir::topology::{Body, BodyKind};

    let document = json!({"visibility": {"hidden_bodies": ["Body1"]}});
    let mut looks = crate::look::Looks::new(document.as_object());
    let mut visible = |name: Option<&str>| {
        let mut body = Body {
            name: name.map(str::to_owned),
            ..Body::new(
                cadmpeg_ir::ids::BodyId::mint("synthetic:test:body#1").unwrap(),
                BodyKind::General,
            )
        };
        looks.body(&mut body, &[], &[]);
        body.visible
    };
    assert_eq!(visible(None), Some(true));
    assert_eq!(visible(Some("Body1")), Some(false));
    assert_eq!(visible(Some("Body2")), Some(true));
}

#[test]
fn a_hidden_body_is_written_as_hidden() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry.bodies[0].visible = Some(false);
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let document: serde_json::Value = cadmpeg_core::serde_erase::json::from_slice(&bytes).unwrap();
    assert_eq!(document["visibility"]["hidden_bodies"], json!(["Body1"]));
}

#[test]
fn a_material_or_hidden_name_that_finds_no_body_is_reported() {
    let code = SolidcraftLossCode::LookUnplaced.kind().to_string();
    for (section, value) in [
        ("materials", json!({"Gone": "Steel"})),
        ("visibility", json!({"hidden_bodies": ["Gone"]})),
    ] {
        let bytes = crate::test_support::cached_design_editing(|document| {
            document[section] = value.clone();
        });
        let result = SolidcraftCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .unwrap();
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == code),
            "{section}"
        );
        // The material names stay in the document record.
        let record = match section {
            "materials" => "document.json",
            section => section,
        };
        assert!(
            super::unread_content::marks(&result, record)
                .contains(&cadmpeg_core::decode::ArenaClass::Model),
            "{section}"
        );
    }
}

#[test]
fn a_user_material_look_that_does_not_read_marks_the_user_materials() {
    let bytes = crate::test_support::cached_design_editing(|document| {
        document["materials"] = json!({"Body1": "Mine"});
        document["user_materials"] = json!([{"name": "Mine", "appearance": {"name": "x"}}]);
    });
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert!(!super::unread_content::marks(&result, "user_materials").is_empty());
    assert!(super::unread_content::marks(&result, "appearances").is_empty());
}
