// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::{
    out_of_table_text_template_font_file, text_display_template_forms_file,
    text_font_definition_file,
};
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_colors, owned_test_file_with_directory_fields,
    owned_test_file_with_global, owned_test_file_with_global_and_directory_fields,
    owned_test_file_with_global_and_line_weights, OwnedTestEntity,
};
use crate::test_support::test_solids_and_structure::{
    colored_explicit_vertex_loop_file, definition_levels_file,
    explicit_vertex_loop_file_with_face_properties, leveled_line_file, leveled_line_file_on,
    line_font_definitions_file, weighted_line_file,
};
use crate::IgesCodec;

use super::{
    general_note_font_valid_for_global_table, mirror_flag_valid, standard_color,
    vertical_text_flag_valid,
};

const GLOBAL_V4: &[u8] =
    b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
const GLOBAL_V5_0: &[u8] =
    b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
const GLOBAL_V5_3: &[u8] =
    b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

fn text_template_entity(status: &'static str) -> OwnedTestEntity {
    OwnedTestEntity {
        entity_type: 312,
        form: 0,
        label: "TEXTTPL".into(),
        status,
        parameters: "312,4,2,1,1.5707963267948966,0,0,0,10,20,0;".into(),
    }
}

#[test]
fn text_template_directory_rules_follow_legacy_and_later_dialects() {
    let legacy_fields = |global| {
        owned_test_file_with_global_and_directory_fields(
            &[text_template_entity("00030101")],
            global,
            &[],
            &[(1, 1)],
            &[(1, 200)],
            &[(1, 1)],
            &[(1, 1)],
        )
    };
    for (global, global_table) in [
        (GLOBAL_V4, GlobalTable::V4_0),
        (GLOBAL_V5_0, GlobalTable::V5_0),
    ] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(legacy_fields(global)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(
            result.ir().native.namespace_any("iges").unwrap().arenas()["text_templates"].len(),
            1
        );
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code == IgesLossCode::DisplayDataNotProjected.kind() }),
            "legacy {global_table:?}: {:#?}",
            result.report().losses
        );
    }

    let later = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global(
                &[text_template_entity("00000200")],
                GLOBAL_V5_3,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(!later
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()));

    let rejected = IgesCodec
        .decode(
            &mut Cursor::new(legacy_fields(GLOBAL_V5_3)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(rejected
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()));

    for status in ["00010200", "00000201"] {
        let rejected = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global(
                    &[text_template_entity(status)],
                    GLOBAL_V5_3,
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(
            rejected
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()),
            "invalid later Type 312 status {status} was projected"
        );
    }
}

#[test]
fn presentation_enumerations_match_the_iges_tables() {
    let entries = BTreeMap::new();
    for value in [
        0, 1, 2, 3, 6, 12, 13, 14, 17, 18, 19, 1001, 1002, 1003, 2001, 3001,
    ] {
        assert!(
            general_note_font_valid_for_global_table(value, &entries, GlobalTable::V5Later),
            "font code {value}"
        );
    }
    for value in [-1, 4, 5, 7, 1000, 3002] {
        assert!(
            !general_note_font_valid_for_global_table(value, &entries, GlobalTable::V5Later),
            "font code {value}"
        );
    }

    for value in 0..=2 {
        assert!(mirror_flag_valid(value));
    }
    assert!(!mirror_flag_valid(-1));
    assert!(!mirror_flag_valid(3));

    for value in 0..=1 {
        assert!(vertical_text_flag_valid(value));
    }
    assert!(!vertical_text_flag_valid(-1));
    assert!(!vertical_text_flag_valid(2));

    assert!(standard_color(1).is_some());
    assert!(standard_color(8).is_some());
    assert!(standard_color(0).is_none());
    assert!(standard_color(9).is_none());
}

#[test]
fn general_note_font_codes_follow_the_declared_dialect() {
    let entries = BTreeMap::new();

    assert!(!general_note_font_valid_for_global_table(
        2001,
        &entries,
        GlobalTable::V4_0
    ));
    assert!(general_note_font_valid_for_global_table(
        2001,
        &entries,
        GlobalTable::V5_0
    ));
    assert!(!general_note_font_valid_for_global_table(
        3001,
        &entries,
        GlobalTable::V5_0
    ));
    assert!(general_note_font_valid_for_global_table(
        3001,
        &entries,
        GlobalTable::V5Later
    ));
}

#[test]
fn color_name_placekeeper_is_4_0_only() {
    let entity = || OwnedTestEntity {
        entity_type: 314,
        form: 0,
        label: "COLOR".into(),
        status: "00000200",
        parameters: "314,20,40,60,0,0;".into(),
    };
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let v4 = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global(&[entity()], global_v4)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(v4
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"));
    assert!(!v4
        .report()
        .losses
        .iter()
        .any(|loss| { loss.message.contains("optional color name is not a string") }));

    let v5 = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global(&[entity()], global_v5)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(!v5
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"));
    assert!(v5
        .report()
        .losses
        .iter()
        .any(|loss| { loss.message.contains("optional color name is not a string") }));
}

#[test]
fn color_definition_requires_definition_directory_fields() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 314,
                form: 0,
                label: "COLOR".into(),
                status: "00010200",
                parameters: "314,20,40,60,6Hcustom;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::DisplayDataNotProjected)
            && loss.message.contains("color definition Directory fields")
    }));
    assert!(!result
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"));
}

#[test]
fn color_definition_ignores_nonsemantic_directory_fields() {
    let entity = || OwnedTestEntity {
        entity_type: 314,
        form: 0,
        label: "COLOR".into(),
        status: "00000200",
        parameters: "314,20,40,60,6Hcustom;".into(),
    };
    for global in [GLOBAL_V4, GLOBAL_V5_0] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global_and_directory_fields(
                    &[entity()],
                    global,
                    &[],
                    &[(1, 1)],
                    &[],
                    &[(1, 1)],
                    &[(1, 1)],
                )),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert!(
            result
                .ir()
                .model
                .appearances
                .iter()
                .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"),
            "color definition was not projected: {:#?}",
            result.report().losses
        );
        assert!(!result.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::DisplayDataNotProjected.kind()
                && loss.message.contains("color definition Directory fields")
        }));
    }
}

#[test]
fn v4_property_display_fields_are_ignored_by_presentation_projection() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_directory_fields(
                &[OwnedTestEntity {
                    entity_type: 406,
                    form: 15,
                    label: "NAME".into(),
                    status: "00000000",
                    parameters: "406,1,7HBRACKET;".into(),
                }],
                GLOBAL_V4,
                &[(1, -5)],
                &[],
                &[],
                &[(1, 999)],
                &[],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    let properties =
        &result.ir().native.namespace_any("iges").unwrap().arenas()["product_properties"];
    assert_eq!(properties.len(), 1);
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && (loss
                .message
                .contains("Directory color number or definition pointer is invalid")
                || loss
                    .message
                    .contains("line-weight number is outside the Global gradation range"))
    }));
}

#[test]
fn v4_transformation_and_color_definition_line_weights_are_ignored() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_directory_fields(
                &[
                    OwnedTestEntity {
                        entity_type: 124,
                        form: 0,
                        label: "XFORM".into(),
                        status: "00000000",
                        parameters: "124,1,0,0,0,0,1,0,0,0,0,1,0;".into(),
                    },
                    OwnedTestEntity {
                        entity_type: 314,
                        form: 0,
                        label: "COLOR".into(),
                        status: "00000200",
                        parameters: "314,20,40,60,6Hcustom;".into(),
                    },
                ],
                GLOBAL_V4,
                &[(1, -5)],
                &[],
                &[],
                &[(1, 999), (3, 999)],
                &[],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && (loss
                .message
                .contains("Directory color number or definition pointer is invalid")
                || loss
                    .message
                    .contains("line-weight number is outside the Global gradation range"))
    }));
}

#[test]
fn color_definition_requires_a_standard_fallback_color() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_directory_fields(
                &[OwnedTestEntity {
                    entity_type: 314,
                    form: 0,
                    label: "COLOR".into(),
                    status: "00000200",
                    parameters: "314,20,40,60,6Hcustom;".into(),
                }],
                &[(1, 9)],
                &[],
                &[],
                &[],
                &[],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::DisplayDataNotProjected)
            && loss.message.contains("color definition Directory fields")
    }));
    assert!(!result
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"));
}

#[test]
fn text_font_definition_requires_an_independent_directory_entry() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&[OwnedTestEntity {
                entity_type: 310,
                form: 0,
                label: "FONT".into(),
                status: "00010200",
                parameters: "310,101,4HBASE,,10,1,65,8,0,0;".into(),
            }])),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && loss.message.contains("font header")
    }));
}

#[test]
fn text_font_definition_ignores_unrelated_directory_fields() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_directory_fields(
                &[OwnedTestEntity {
                    entity_type: 310,
                    form: 0,
                    label: "FONT".into(),
                    status: "00000200",
                    parameters: "310,101,4HBASE,,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;".into(),
                }],
                &[(1, 9)],
                &[(1, 7)],
                &[(1, 4)],
                &[(1, 3)],
                &[(1, 8)],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && loss.message.contains("font header")
    }));
}

#[test]
fn decode_applies_standard_body_color_and_face_color_override() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(colored_explicit_vertex_loop_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let body = result
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str() == "iges:model:body#D11")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    assert_eq!(
        body.color,
        Some(cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0).expect("valid color"))
    );
    assert_eq!(body.visible, Some(true));
    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "iges:model:face#D11:D9")
        .unwrap();
    assert_eq!(
        face.color,
        Some(cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 1.0).expect("valid color"))
    );
    assert!(result
        .ir()
        .model
        .appearances
        .iter()
        .any(
            |appearance| appearance.id.as_str() == "iges:appearance:color#D13"
                && appearance.name.as_deref() == Some("custom")
        ));
    assert_eq!(result.ir().model.appearance_bindings.len(), 2);
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert_eq!(native.arenas()["colors"].len(), 1);
    assert_eq!(
        native.arenas()["colors"][0].id(),
        "iges:presentation:color#D13"
    );
    assert_eq!(
        native.arenas()["colors"][0].fields().unwrap()["red_percent"],
        20.0
    );
    assert_eq!(native.arenas()["display_attributes"].len(), 7);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn decode_keeps_raw_display_pointers_when_definition_targets_do_not_resolve() {
    let bytes = owned_test_file_with_directory_fields(
        &[
            OwnedTestEntity {
                entity_type: 116,
                form: 0,
                label: "SOURCE".into(),
                status: "00000000",
                parameters: "116,1,2,3;".into(),
            },
            OwnedTestEntity {
                entity_type: 304,
                form: 99,
                label: "BADFONT".into(),
                status: "00000000",
                parameters: "304;".into(),
            },
            OwnedTestEntity {
                entity_type: 116,
                form: 0,
                label: "FILLER".into(),
                status: "00000000",
                parameters: "116,0,0,0;".into(),
            },
            OwnedTestEntity {
                entity_type: 314,
                form: 9,
                label: "BADCOLOR".into(),
                status: "00000000",
                parameters: "314,0,0,0;".into(),
            },
        ],
        &[(1, -7)],
        &[(1, -3)],
        &[(1, -99)],
        &[],
        &[],
    );
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let display = result.ir().native.namespace_any("iges").unwrap().arenas()["display_attributes"]
        .iter()
        .find(|record| record.id() == "iges:presentation:display-attributes#D1")
        .unwrap();
    assert_eq!(display.fields().unwrap()["line_font_number"], -3);
    assert!(display.fields().unwrap()["line_font_definition"].is_null());
    assert_eq!(display.fields().unwrap()["level_number"], -99);
    assert!(display.fields().unwrap()["level_definition"].is_null());
    assert_eq!(display.fields().unwrap()["color_number"], -7);
    assert!(display.fields().unwrap()["color_definition"].is_null());

    let pointer_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::IgesLossCode::PointerUnresolved.kind())
        .collect::<Vec<_>>();
    assert_eq!(pointer_losses.len(), 3);
    assert!(pointer_losses.iter().all(|loss| {
        loss.provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref())
            == Some("D1")
    }));
}

#[test]
fn decode_types_template_and_visible_blank_line_fonts() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(line_font_definitions_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = result.ir().native.namespace_any("iges").unwrap();
    let line_fonts = &native.arenas()["line_fonts"];
    assert_eq!(line_fonts.len(), 2);
    assert_eq!(line_fonts[0].id(), "iges:presentation:line-font#D3");
    assert_eq!(line_fonts[0].fields().unwrap()["kind"], "template");
    assert_eq!(line_fonts[0].fields().unwrap()["tangent_oriented"], true);
    assert_eq!(
        line_fonts[0].fields().unwrap()["template"],
        "iges:entity:directory#1"
    );
    assert_eq!(
        line_fonts[1].fields().unwrap()["kind"],
        "visible_blank_pattern"
    );
    assert_eq!(line_fonts[1].fields().unwrap()["segment_count"], 5);
    assert_eq!(
        crate::test_support::native_bytes(&line_fonts[1].fields().unwrap()["hexadecimal_pattern"])
            .into_iter()
            .map(u64::from)
            .collect::<Vec<_>>(),
        vec![49, 54]
    );
    let line_display = native.arenas()["display_attributes"]
        .iter()
        .find(|record| record.id() == "iges:presentation:display-attributes#D7")
        .unwrap();
    assert_eq!(line_display.fields().unwrap()["line_font_number"], -5);
    assert_eq!(
        line_display.fields().unwrap()["line_font_definition"],
        "iges:presentation:line-font#D5"
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn line_font_definition_applies_only_status_and_fallback_rules() {
    let cases = [
        ("subordinate", "00010200", &[(1, 1)][..]),
        ("fallback", "00000200", &[][..]),
    ];

    for (name, status, line_fonts) in cases {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_directory_fields(
                    &[OwnedTestEntity {
                        entity_type: 304,
                        form: 2,
                        label: "PATTERN".into(),
                        status,
                        parameters: "304,2,1,2,1H3;".into(),
                    }],
                    &[],
                    line_fonts,
                    &[],
                    &[],
                    &[],
                )),
                &DecodeOptions::default(),
            )
            .unwrap();

        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == IgesLossCode::DisplayDataNotProjected.kind()
                    && loss.message.contains("line-font definition")
            }),
            "invalid {name} was projected: {:#?}",
            result.report().losses
        );
    }

    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_directory_fields(
                &[OwnedTestEntity {
                    entity_type: 304,
                    form: 2,
                    label: "PATTERN".into(),
                    status: "00000200",
                    parameters: "304,2,1,2,1H3;".into(),
                }],
                &[(1, 9)],
                &[(1, 1)],
                &[(1, 4)],
                &[(1, 3)],
                &[(1, 7)],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && loss.message.contains("line-font definition")
    }));
}

#[test]
fn decode_rejects_out_of_table_text_template_font() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(out_of_table_text_template_font_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::IgesLossCode::DisplayDataNotProjected.kind()));
}

#[test]
fn decode_types_definition_levels_and_directory_level_links() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(definition_levels_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = result.ir().native.namespace_any("iges").unwrap();
    let levels = &native.arenas()["definition_levels"];
    assert_eq!(levels.len(), 1);
    assert_eq!(levels[0].id(), "iges:presentation:definition-levels#D1");
    assert_eq!(levels[0].fields().unwrap()["declared_count"], 3);
    assert_eq!(
        levels[0].fields().unwrap()["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![2, 7, 11]
    );
    let line = native.arenas()["display_attributes"]
        .iter()
        .find(|record| record.id() == "iges:presentation:display-attributes#D3")
        .unwrap();
    assert_eq!(line.fields().unwrap()["level_number"], -1);
    assert_eq!(
        line.fields().unwrap()["level_definition"],
        "iges:presentation:definition-levels#D1"
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_resolves_directory_line_weight_to_millimetres() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(weighted_line_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let display =
        &result.ir().native.namespace_any("iges").unwrap().arenas()["display_attributes"][0];
    assert_eq!(display.fields().unwrap()["line_weight_number"], 1);
    assert_eq!(display.fields().unwrap()["line_weight_mm"], 1.0);
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_accepts_v5_relative_directory_line_weights() {
    let entities = [OwnedTestEntity {
        entity_type: 110,
        form: 0,
        label: "LINE".into(),
        status: "00000000",
        parameters: "110,0,0,0,1,0,0;".into(),
    }];
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,3,0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_line_weights(
                &entities,
                global,
                &[(1, 3)],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();

    let display =
        &result.ir().native.namespace_any("iges").unwrap().arenas()["display_attributes"][0];
    assert_eq!(display.fields().unwrap()["line_weight_number"], 3);
    assert_eq!(
        display.fields().unwrap()["line_weight_mm"],
        serde_json::Value::Null
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::LineWeightScaleUnavailable.kind()
            || loss.code == crate::loss::IgesLossCode::DisplayDataNotProjected.kind()
    }));
}

#[test]
fn decode_distinguishes_absolute_and_incremental_text_templates() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(text_display_template_forms_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let templates = &result.ir().native.namespace_any("iges").unwrap().arenas()["text_templates"];
    assert_eq!(templates.len(), 2);
    let absolute = templates
        .iter()
        .find(|template| template.fields().unwrap()["form"] == 0)
        .unwrap();
    assert_eq!(absolute.fields().unwrap()["origin_or_increment"][0], 10.0);
    assert_eq!(absolute.fields().unwrap()["origin_or_increment"][1], 20.0);
    let incremental = templates
        .iter()
        .find(|template| template.fields().unwrap()["form"] == 1)
        .unwrap();
    assert_eq!(incremental.fields().unwrap()["font_code"], 18);
    assert_eq!(incremental.fields().unwrap()["mirror"], 1);
    assert_eq!(incremental.fields().unwrap()["vertical"], 1);
    assert_eq!(incremental.fields().unwrap()["origin_or_increment"][0], 2.0);
    assert_eq!(
        incremental.fields().unwrap()["origin_or_increment"][1],
        -1.0
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_preserves_text_font_glyphs_and_supersession() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(text_font_definition_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let fonts = &result.ir().native.namespace_any("iges").unwrap().arenas()["text_fonts"];
    assert_eq!(fonts.len(), 2);
    let base = fonts
        .iter()
        .find(|font| font.fields().unwrap()["font_code"] == 101)
        .unwrap();
    assert_eq!(
        base.fields().unwrap()["characters"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        base.fields().unwrap()["characters"][0]["character_code"],
        65
    );
    assert_eq!(
        base.fields().unwrap()["characters"][0]["motions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert!(base.fields().unwrap()["characters"][0]["motions"][0]["pen_up"].is_null());
    assert_eq!(
        base.fields().unwrap()["characters"][0]["motions"][1]["pen_up"],
        false
    );
    assert_eq!(
        base.fields().unwrap()["characters"][1]["declared_motion_count"],
        0
    );
    let modification = fonts
        .iter()
        .find(|font| font.fields().unwrap()["font_code"] == 102)
        .unwrap();
    assert_eq!(
        modification.fields().unwrap()["supersedes_definition"],
        "iges:presentation:text-font#D1"
    );
    assert_eq!(
        modification.fields().unwrap()["characters"][0]["motions"][0]["pen_up"],
        true
    );
    let template = &result.ir().native.namespace_any("iges").unwrap().arenas()["text_templates"][0];
    assert_eq!(
        template.fields().unwrap()["font_definition"],
        "iges:presentation:text-font#D3"
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn a_free_curve_keeps_its_directory_color_in_its_native_entity() {
    let file = owned_test_file_with_colors(
        &[OwnedTestEntity {
            entity_type: 110,
            form: 0,
            label: "LINE".into(),
            status: "00010000",
            parameters: "110,0.,0.,0.,1.,0.,0.;".into(),
        }],
        &[(1, 2)],
    );
    let result = IgesCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .unwrap();
    let curve = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "iges:model:curve#D1")
        .unwrap_or_else(|| panic!("losses={:#?}", result.report().losses));
    let source = curve
        .source_object
        .as_ref()
        .expect("a projected line names its source entity");
    assert_eq!(source.object_id.as_str(), "D1");
    let entity = result
        .ir()
        .native
        .namespace_any("iges")
        .expect("IGES native")
        .arenas()["entities"]
        .iter()
        .find(|record| record.id() == "iges:entity:directory#1")
        .expect("native Directory entity");
    assert_eq!(
        entity.field("color").and_then(|value| value.as_i64()),
        Some(2)
    );
}

#[test]
fn decode_reports_conflicting_body_name_properties() {
    let entities = [
        OwnedTestEntity {
            entity_type: 108,
            form: 0,
            label: "PLANE".into(),
            status: "00010000",
            parameters: "108,0,0,1,0,0,0,0,0,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 106,
            form: 63,
            label: "MODEL".into(),
            status: "00010000",
            parameters: "106,1,5,0,0,0,1,0,1,1,0,1,0,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 106,
            form: 63,
            label: "PCURVE".into(),
            status: "00010500",
            parameters: "106,1,5,0,0,0,1,0,1,1,0,1,0,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 141,
            form: 0,
            label: "BOUNDARY".into(),
            status: "00010000",
            parameters: "141,1,3,1,1,3,1,1,5;".into(),
        },
        OwnedTestEntity {
            entity_type: 143,
            form: 0,
            label: "BOUNDED".into(),
            status: "00000000",
            parameters: "143,1,1,1,7,0,2,11,13;".into(),
        },
        OwnedTestEntity {
            entity_type: 406,
            form: 15,
            label: "NAME_A".into(),
            status: "00010000",
            parameters: "406,1,5HFIRST;".into(),
        },
        OwnedTestEntity {
            entity_type: 406,
            form: 15,
            label: "NAME_B".into(),
            status: "00010000",
            parameters: "406,1,6HSECOND;".into(),
        },
    ];
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&entities)),
            &DecodeOptions::default(),
        )
        .expect("conflicting property file decodes");
    let body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.kind == cadmpeg_ir::topology::BodyKind::Sheet)
        .expect("sheet body");
    assert_eq!(body.name, None);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == IgesLossCode::BodyNameAmbiguous.kind() }));
    assert_eq!(
        decoded
            .ir()
            .native
            .namespace_any("iges")
            .expect("native IGES")
            .arenas()["properties"]
            .len(),
        2
    );
}

#[test]
fn decode_keeps_unattached_name_property_in_native_records() {
    let entities = [
        OwnedTestEntity {
            entity_type: 116,
            form: 0,
            label: "POINT".into(),
            status: "00000000",
            parameters: "116,0,0,0,0,0,1,3;".into(),
        },
        OwnedTestEntity {
            entity_type: 406,
            form: 15,
            label: "NAME".into(),
            status: "00010000",
            parameters: "406,1,5HPOINT;".into(),
        },
    ];
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file(&entities)),
            &DecodeOptions::default(),
        )
        .expect("point property file decodes");
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.name.as_deref() != Some("POINT")));
    assert_eq!(
        decoded
            .ir()
            .native
            .namespace_any("iges")
            .expect("native IGES")
            .arenas()["properties"]
            .len(),
        1
    );
}

#[test]
fn free_carriers_state_color_blank_status_label_and_level() {
    let blanked_line = |label: &str| OwnedTestEntity {
        entity_type: 110,
        form: 0,
        label: label.into(),
        status: "01000000",
        parameters: "110,0.,0.,0.,1.,0.,0.;".into(),
    };
    let result = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_directory_fields(
                &[blanked_line("EDGE1"), blanked_line("EDGE2")],
                &[(1, 2)],
                &[],
                &[(1, 5), (3, 7)],
                &[],
                &[],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let curve = |object: &str| {
        ir.geometry
            .curves
            .iter()
            .find(|curve| {
                curve
                    .source_object
                    .as_ref()
                    .is_some_and(|source| source.object_id.as_str() == object)
            })
            .map_or_else(
                || panic!("no curve of {object}: {:#?}", ir.geometry.curves),
                |curve| curve.id.clone(),
            )
    };
    let (colored, uncolored) = (curve("D1"), curve("D3"));

    let bindings = &ir.model.appearance_bindings;
    assert_eq!(bindings.len(), 1, "{bindings:#?}");
    assert_eq!(
        bindings[0].target.entity,
        cadmpeg_ir::appearance::AppearanceTarget::Curve(colored.clone())
    );
    assert_eq!(bindings[0].visible, Some(false));
    let appearance = ir
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == bindings[0].appearance)
        .unwrap();
    assert_eq!(appearance.base_color, standard_color(2));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::FreeGeometryBlankStatusNotStated.kind()));

    let names = ir
        .model
        .attributes
        .iter()
        .map(|attribute| (attribute.target.entity.clone(), attribute.values.clone()))
        .collect::<Vec<_>>();
    let name = |label: &str| {
        vec![Some(cadmpeg_ir::attributes::AttributeValue::String(
            label.into(),
        ))]
    };
    assert!(names.contains(&(
        cadmpeg_ir::attributes::AttributeTarget::Curve(colored.clone()),
        name("EDGE1")
    )));
    assert!(names.contains(&(
        cadmpeg_ir::attributes::AttributeTarget::Curve(uncolored.clone()),
        name("EDGE2")
    )));

    let layers = ir
        .model
        .presentation_layers
        .iter()
        .map(|layer| {
            (
                layer.name.as_str(),
                layer
                    .items
                    .iter()
                    .map(|item| item.entity.clone())
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        layers,
        [
            (
                "5",
                vec![cadmpeg_ir::presentation::PresentationItem::Curve { curve: colored }]
            ),
            (
                "7",
                vec![cadmpeg_ir::presentation::PresentationItem::Curve { curve: uncolored }]
            ),
        ]
    );
}

/// The description of each layer and the messages of the
/// `presentation.level-function-not-projected` losses of `bytes`.
fn level_functions(bytes: Vec<u8>) -> (Vec<(String, Option<String>)>, Vec<String>) {
    let result = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let layers = result
        .ir()
        .model
        .presentation_layers
        .iter()
        .map(|layer| (layer.name.clone(), layer.description.clone()))
        .collect();
    let unread = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::LevelFunctionNotProjected.kind())
        .map(|loss| loss.message.clone())
        .collect();
    (layers, unread)
}

fn layer(name: &str, description: Option<&str>) -> (String, Option<String>) {
    (name.to_owned(), description.map(str::to_owned))
}

#[test]
fn a_level_function_describes_the_layer_of_its_level() {
    let (layers, unread) = level_functions(leveled_line_file(&[(3, "406,2,0,5HBOLTS;", 5)]));
    assert_eq!(layers, [layer("5", Some("BOLTS"))]);
    assert!(unread.is_empty(), "{unread:?}");
}

#[test]
fn a_layer_without_a_level_function_states_no_description() {
    let (layers, unread) = level_functions(leveled_line_file(&[]));
    assert_eq!(layers, [layer("5", None)]);
    assert!(unread.is_empty(), "{unread:?}");
}

#[test]
fn a_zero_length_hollerith_description_refuses_the_property() {
    let (layers, unread) = level_functions(leveled_line_file(&[(3, "406,2,0,0H;", 5)]));
    assert_eq!(layers, [layer("5", None)]);
    assert!(unread.is_empty(), "{unread:?}");
}

#[test]
fn a_level_function_of_a_level_without_geometry_is_charged() {
    let (layers, unread) = level_functions(leveled_line_file(&[(3, "406,2,0,5HBOLTS;", 7)]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(
        unread,
        [
            "level function D3: no stated body, face, or carrier lies on level 7, so the level \
          has no layer to describe"
        ]
    );
}

/// The message of the level-function loss of property D`sequence` whose
/// description differs on level 5 from that of D`other`.
fn differs(sequence: u32, other: u32) -> String {
    format!(
        "level function D{sequence}: on level 5 its description differs from that of \
         D{other}, so the layer of that level states no description"
    )
}

#[test]
fn level_functions_that_differ_on_one_level_state_no_description() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (3, "406,2,0,5HBOLTS;", 5),
        (3, "406,2,0,4HNUTS;", 5),
        (3, "406,2,0,6HWASHER;", 5),
    ]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(unread, [differs(3, 5), differs(5, 3), differs(7, 3)]);
}

#[test]
fn a_level_function_that_agrees_with_the_first_names_the_first_that_differs() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (3, "406,2,0,5HBOLTS;", 5),
        (3, "406,2,0,5HBOLTS;", 5),
        (3, "406,2,0,4HNUTS;", 5),
    ]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(unread, [differs(3, 7), differs(5, 7), differs(7, 3)]);
}

#[test]
fn level_functions_that_agree_on_one_level_state_one_description() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (3, "406,2,0,5HBOLTS;", 5),
        (3, "406,2,1,5HBOLTS;", 5),
    ]));
    assert_eq!(layers, [layer("5", Some("BOLTS"))]);
    assert!(unread.is_empty(), "{unread:?}");
}

#[test]
fn a_level_function_on_definition_levels_describes_each_listed_level() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (1, "406,2,5,7;", 0),
        (3, "406,2,0,5HBOLTS;", -3),
    ]));
    assert_eq!(layers, [layer("5", Some("BOLTS"))]);
    assert_eq!(
        unread,
        [
            "level function D5: no stated body, face, or carrier lies on level 7, so the level \
          has no layer to describe"
        ]
    );
}

#[test]
fn a_level_function_whose_level_names_no_definition_levels_is_charged() {
    let (layers, unread) = level_functions(leveled_line_file(&[(3, "406,2,0,5HBOLTS;", -1)]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(
        unread,
        ["level function D3: its Directory level names no decoded Definition Levels property"]
    );
}

#[test]
fn a_level_function_description_byte_outside_ascii_refuses_the_property() {
    let mut bytes = leveled_line_file(&[(3, "406,2,0,1H~;", 5)]);
    let placeholder = bytes
        .iter()
        .position(|byte| *byte == b'~')
        .expect("the description byte");
    bytes[placeholder] = 0xe9;
    let (layers, unread) = level_functions(bytes);
    assert_eq!(layers, [layer("5", None)]);
    assert!(unread.is_empty(), "{unread:?}");
}

#[test]
fn a_level_function_on_several_levels_without_geometry_is_charged_once() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (1, "406,2,7,9;", 0),
        (3, "406,2,0,5HBOLTS;", -3),
    ]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(
        unread,
        ["level function D5: no stated body, face, or carrier lies on 2 of its levels, so those \
          levels have no layer to describe"]
    );
}

/// A Type 406 Form 3 Directory entry at D3 with the level `level`.
fn level_function_entry(level: Option<i64>) -> crate::directory::DirectoryEntry {
    crate::directory::DirectoryEntry {
        source_offset: 0,
        source_length: Some(160),
        sequence: 3,
        entity_type: 406,
        parameter_start: 1,
        structure: 0,
        line_font: Some(0),
        level,
        view: Some(0),
        transform: 0,
        label_display: Some(0),
        status_padding_recovered: false,
        status: crate::directory::SourceStatus::from_codes([0, 0, 2, 0]),
        line_weight: Some(0),
        color: Some(0),
        parameter_line_count: 1,
        form: 3,
        reserved: [[b' '; 8]; 2],
        label: [b' '; 8],
        subscript: Some(0),
    }
}

/// A Type 406 Form 3 record at D3 whose `FD` is `description`.
fn level_function_record(description: &[u8]) -> crate::parameter::ParameterRecord {
    use crate::parameter::{Token, TokenValue};
    let token = |value| Token { value, span: 0..0 };
    crate::parameter::ParameterRecord::from_test_tokens(
        3,
        1..2,
        Vec::new(),
        4,
        vec![
            token(TokenValue::Integer(406)),
            token(TokenValue::Integer(2)),
            token(TokenValue::Integer(0)),
            token(TokenValue::String(description.to_vec().into())),
        ],
        Vec::new(),
    )
}

/// The descriptions and loss messages that `level_functions` states for the
/// Form 3 property of `entry` and `record` against a layer on level 5.
fn described(
    entry: &crate::directory::DirectoryEntry,
    record: &crate::parameter::ParameterRecord,
) -> (BTreeMap<i64, String>, Vec<String>) {
    let entries = BTreeMap::from([(3, entry)]);
    let records = BTreeMap::from([(3, record)]);
    let decoded = std::collections::BTreeSet::new();
    let admitted = std::collections::BTreeSet::from([3]);
    let sequences = crate::entities::geometry::SourceSequences::default();
    let sources = super::carriers::Sources {
        entries: &entries,
        records: &records,
        decoded: &decoded,
        admitted: &admitted,
        sequences: &sequences,
    };
    let mut losses = Vec::new();
    let descriptions =
        super::carriers::level_functions(&sources, &BTreeMap::from([(5, 0_u8)]), &mut losses);
    (
        descriptions,
        losses.into_iter().map(|loss| loss.message).collect(),
    )
}

#[test]
fn an_empty_level_function_description_states_none_and_charges_nothing() {
    let (descriptions, unread) =
        described(&level_function_entry(Some(7)), &level_function_record(b""));
    assert!(descriptions.is_empty());
    assert!(unread.is_empty(), "{unread:?}");
    let (descriptions, _) = described(
        &level_function_entry(Some(5)),
        &level_function_record(b"BOLTS"),
    );
    assert_eq!(descriptions, BTreeMap::from([(5, "BOLTS".to_owned())]));
}

#[test]
fn a_level_function_with_an_unreadable_level_is_charged() {
    let (descriptions, unread) = described(
        &level_function_entry(None),
        &level_function_record(b"BOLTS"),
    );
    assert!(descriptions.is_empty());
    assert_eq!(
        unread,
        ["level function D3: its Directory level is unreadable"]
    );
}

#[test]
fn a_level_function_that_differs_on_several_levels_counts_them() {
    let (layers, unread) = level_functions(leveled_line_file_on(
        -3,
        &[
            (1, "406,2,5,6;", 0),
            (3, "406,2,0,5HBOLTS;", -3),
            (3, "406,2,0,4HNUTS;", -3),
        ],
    ));
    assert_eq!(layers, [layer("5", None), layer("6", None)]);
    let suffix = ", and so on 1 further level(s)";
    assert_eq!(
        unread,
        [
            format!("{}{suffix}", differs(5, 7)),
            format!("{}{suffix}", differs(7, 5))
        ]
    );
}

#[test]
fn a_level_function_charges_each_reason_once() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (1, "406,2,5,7;", 0),
        (3, "406,2,0,5HBOLTS;", -3),
        (3, "406,2,0,4HNUTS;", 5),
    ]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(
        unread,
        [
            "level function D5: no stated body, face, or carrier lies on level 7, so the level \
             has no layer to describe"
                .to_owned(),
            differs(5, 7),
            differs(7, 5)
        ]
    );
}

#[test]
fn a_level_function_names_its_lowest_differing_level() {
    let (_, unread) = level_functions(leveled_line_file_on(
        -3,
        &[
            (1, "406,2,6,5;", 0),
            (3, "406,2,0,5HBOLTS;", -3),
            (3, "406,2,0,4HNUTS;", -3),
        ],
    ));
    let suffix = ", and so on 1 further level(s)";
    assert_eq!(
        unread,
        [
            format!("{}{suffix}", differs(5, 7)),
            format!("{}{suffix}", differs(7, 5))
        ]
    );
}

#[test]
fn each_level_of_a_group_is_decided_on_its_own() {
    let (layers, unread) = level_functions(leveled_line_file_on(
        -3,
        &[
            (1, "406,2,5,6;", 0),
            (3, "406,2,0,5HBOLTS;", -3),
            (3, "406,2,0,4HNUTS;", 5),
        ],
    ));
    assert_eq!(layers, [layer("5", None), layer("6", Some("BOLTS"))]);
    assert_eq!(unread, [differs(5, 7), differs(7, 5)]);
}

#[test]
fn a_later_group_that_differs_after_agreeing_names_its_differing_member() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (1, "406,1,5;", 0),
        (3, "406,2,0,5HBOLTS;", 5),
        (3, "406,2,0,5HBOLTS;", -3),
        (3, "406,2,0,4HNUTS;", -3),
    ]));
    assert_eq!(layers, [layer("5", None)]);
    assert_eq!(unread, [differs(5, 9), differs(7, 9), differs(9, 5)]);
}

#[test]
fn a_level_function_with_an_omitted_code_describes_its_layer() {
    let (layers, unread) = level_functions(leveled_line_file(&[(3, "406,2,,5HBOLTS;", 5)]));
    assert_eq!(layers, [layer("5", Some("BOLTS"))]);
    assert!(unread.is_empty(), "{unread:?}");
}

/// The face name and the messages of the face-name losses of the explicit
/// vertex-loop shell whose face has the Name properties `names`.
fn face_name(names: &[&str]) -> (Option<String>, Vec<String>) {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(explicit_vertex_loop_file_with_face_properties(names)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let [face] = result.ir().geometry.faces.as_slice() else {
        panic!("one face: {:#?}", result.ir().geometry.faces);
    };
    let ambiguous = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::FaceNameAmbiguous.kind())
        .map(|loss| loss.message.clone())
        .collect();
    (face.name.clone(), ambiguous)
}

#[test]
fn a_name_property_names_its_face() {
    assert_eq!(
        face_name(&["406,1,4HHOLE;"]),
        (Some("HOLE".to_owned()), Vec::new())
    );
}

#[test]
fn a_face_without_a_name_property_has_no_name_whatever_its_label() {
    assert_eq!(face_name(&[]), (None, Vec::new()));
}

#[test]
fn conflicting_name_properties_leave_the_face_unnamed() {
    assert_eq!(
        face_name(&["406,1,1HA;", "406,1,1HB;"]),
        (
            None,
            vec!["IGES face D9 has conflicting valid Type 406 Form 15 names".to_owned()]
        )
    );
}

#[test]
fn agreeing_name_properties_name_the_face_once() {
    assert_eq!(
        face_name(&["406,1,1HA;", "406,1,1HA;"]),
        (Some("A".to_owned()), Vec::new())
    );
}

#[test]
fn a_name_property_with_another_count_is_not_a_face_name() {
    assert_eq!(face_name(&["406,2,1HA,1HB;"]), (None, Vec::new()));
}
