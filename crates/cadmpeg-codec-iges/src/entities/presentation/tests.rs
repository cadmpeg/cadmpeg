// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{code_count, code_has_text, decode, reports_text, source_tag};

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_directory_fields, owned_test_file_with_global,
    owned_test_file_with_global_and_directory_fields, owned_test_file_with_global_and_line_weights,
    OwnedTestEntity,
};
use crate::test_support::test_solids_and_structure::{
    explicit_vertex_loop_file_with_face_properties, leveled_line_file, leveled_line_file_on,
};

use super::standard_color;

#[test]
fn line_font_first_digit_limit_handles_all_remainders_and_usize_max() {
    assert_eq!(super::line_font_first_digit_limit(0), None);
    assert_eq!(super::line_font_first_digit_limit(1), Some(2));
    assert_eq!(super::line_font_first_digit_limit(2), Some(4));
    assert_eq!(super::line_font_first_digit_limit(3), Some(8));
    assert_eq!(super::line_font_first_digit_limit(4), Some(16));
    assert_eq!(super::line_font_first_digit_limit(5), Some(2));
    assert_eq!(super::line_font_first_digit_limit(usize::MAX), Some(8));
}

const GLOBAL_V4: &[u8] =
    b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
const GLOBAL_V5_0: &[u8] =
    b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
const GLOBAL_V5_3: &[u8] =
    b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

fn text_template_entity(status: &'static str) -> OwnedTestEntity {
    OwnedTestEntity::new(
        312,
        0,
        "TEXTTPL",
        status,
        "312,4,2,1,1.5707963267948966,0,0,0,10,20,0;",
    )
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
        let result = decode(legacy_fields(global));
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

    let later = decode(owned_test_file_with_global(
        &[text_template_entity("00000200")],
        GLOBAL_V5_3,
    ));
    assert!(!later
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()));

    let rejected = decode(legacy_fields(GLOBAL_V5_3));
    assert!(rejected
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()));

    for status in ["00010200", "00000201"] {
        let rejected = decode(owned_test_file_with_global(
            &[text_template_entity(status)],
            GLOBAL_V5_3,
        ));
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
fn color_name_placekeeper_is_4_0_only() {
    let entity = || OwnedTestEntity::new(314, 0, "COLOR", "00000200", "314,20,40,60,0,0;");
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let v4 = decode(owned_test_file_with_global(&[entity()], global_v4));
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

    let v5 = decode(owned_test_file_with_global(&[entity()], global_v5));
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
fn color_definition_with_noncanonical_status_retains_color_with_warning() {
    for status in ["00010200", "00000000", "00010001"] {
        let result = decode(owned_test_file_with_directory_fields(
            &[
                OwnedTestEntity::new(314, 0, "COLOR", status, "314,20,40,60,6Hcustom;"),
                OwnedTestEntity::new(116, 0, "POINT", "00000000", "116,1,2,3,0;"),
            ],
            &[(3, -1)],
            &[],
            &[],
            &[],
            &[],
        ));

        assert!(
            reports_text(
                result.report(),
                IgesLossCode::DirectoryMetadataNoncanonical,
                "Type 314 status is not independent definition"
            ),
            "status {status}: {:#?}",
            result.report().losses
        );
        assert!(
            !result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()),
            "status {status}: {:#?}",
            result.report().losses
        );
        assert!(
            result
                .ir()
                .model
                .appearances
                .iter()
                .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"),
            "status {status}"
        );
    }
}

#[test]
fn line_weight_numbers_within_valid_gradations_do_not_report_out_of_range_when_width_is_invalid() {
    let global_zero_width = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,3,0.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = decode(owned_test_file_with_global_and_line_weights(
        &[
            OwnedTestEntity::new(116, 0, "OK", "00000000", "116,1,2,3,0;"),
            OwnedTestEntity::new(116, 0, "HIGH", "00000000", "116,4,5,6,0;"),
        ],
        global_zero_width,
        &[(1, 2), (3, 4)],
    ));

    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::LineWeightScaleUnavailable.kind()));
    let out_of_range = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == IgesLossCode::DisplayDataNotProjected.kind()
                && loss
                    .message
                    .contains("line-weight number is outside the Global gradation range")
        })
        .collect::<Vec<_>>();
    assert_eq!(out_of_range.len(), 1, "{out_of_range:#?}");
    assert_eq!(
        out_of_range[0]
            .provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref()),
        Some("directory_entry:D3")
    );
}

#[track_caller]
fn assert_no_color_or_line_weight_loss(result: &cadmpeg_ir::codec::DecodeResult) {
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
    let result = decode(owned_test_file_with_global_and_directory_fields(
        &[
            OwnedTestEntity::new(124, 0, "XFORM", "00000000", "124,1,0,0,0,0,1,0,0,0,0,1,0;"),
            OwnedTestEntity::new(314, 0, "COLOR", "00000200", "314,20,40,60,6Hcustom;"),
        ],
        GLOBAL_V4,
        &[(1, -5)],
        &[],
        &[],
        &[(1, 999), (3, 999)],
        &[],
    ));

    assert_no_color_or_line_weight_loss(&result);
}

#[test]
fn color_definition_requires_a_standard_fallback_color() {
    let result = decode(owned_test_file_with_directory_fields(
        &[OwnedTestEntity::new(
            314,
            0,
            "COLOR",
            "00000200",
            "314,20,40,60,6Hcustom;",
        )],
        &[(1, 9)],
        &[],
        &[],
        &[],
        &[],
    ));

    assert!(reports_text(
        result.report(),
        IgesLossCode::DisplayDataNotProjected,
        "color definition Directory fields"
    ));
    assert!(!result
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id.as_str() == "iges:appearance:color#D1"));
}

#[test]
fn text_font_definition_requires_an_independent_directory_entry() {
    let result = decode(owned_test_file(&[OwnedTestEntity::new(
        310,
        0,
        "FONT",
        "00010200",
        "310,101,4HBASE,,10,1,65,8,0,0;",
    )]));

    assert!(code_has_text(
        result.report(),
        IgesLossCode::DisplayDataNotProjected,
        "font header"
    ));
}

#[test]
fn decode_keeps_raw_display_pointers_when_definition_targets_do_not_resolve() {
    let bytes = owned_test_file_with_directory_fields(
        &[
            OwnedTestEntity::new(116, 0, "SOURCE", "00000000", "116,1,2,3;"),
            OwnedTestEntity::new(304, 99, "BADFONT", "00000000", "304;"),
            OwnedTestEntity::new(116, 0, "FILLER", "00000000", "116,0,0,0;"),
            OwnedTestEntity::new(314, 9, "BADCOLOR", "00000000", "314,0,0,0;"),
        ],
        &[(1, -7)],
        &[(1, -3)],
        &[(1, -99)],
        &[],
        &[],
    );
    let result = decode(bytes);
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
    assert!(pointer_losses
        .iter()
        .all(|loss| { source_tag(loss) == Some("D1:directory") }));
}

#[test]
fn line_font_definition_applies_only_status_and_fallback_rules() {
    let cases = [
        ("subordinate", "00010200", &[(1, 1)][..]),
        ("fallback", "00000200", &[][..]),
    ];

    for (name, status, line_fonts) in cases {
        let result = decode(owned_test_file_with_directory_fields(
            &[OwnedTestEntity::new(
                304,
                2,
                "PATTERN",
                status,
                "304,2,1,2,1H3;",
            )],
            &[],
            line_fonts,
            &[],
            &[],
            &[],
        ));

        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == IgesLossCode::DisplayDataNotProjected.kind()
                    && loss.message.contains("line-font definition")
            }),
            "invalid {name} was projected: {:#?}",
            result.report().losses
        );
    }

    let result = decode(owned_test_file_with_directory_fields(
        &[OwnedTestEntity::new(
            304,
            2,
            "PATTERN",
            "00000200",
            "304,2,1,2,1H3;",
        )],
        &[(1, 9)],
        &[(1, 1)],
        &[(1, 4)],
        &[(1, 3)],
        &[(1, 7)],
    ));
    assert!(!result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::DisplayDataNotProjected.kind()
            && loss.message.contains("line-font definition")
    }));
}

#[test]
fn decode_accepts_v5_relative_directory_line_weights() {
    let entities = [OwnedTestEntity::new(
        110,
        0,
        "LINE",
        "00000000",
        "110,0,0,0,1,0,0;",
    )];
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,3,0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let result = decode(owned_test_file_with_global_and_line_weights(
        &entities,
        global,
        &[(1, 3)],
    ));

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
fn decode_reports_conflicting_body_name_properties() {
    let entities = [
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "MODEL",
            "00010000",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "PCURVE",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(141, 0, "BOUNDARY", "00010000", "141,1,3,1,1,3,1,1,5;"),
        OwnedTestEntity::new(143, 0, "BOUNDED", "00000000", "143,1,1,1,7,0,2,11,13;"),
        OwnedTestEntity::new(406, 15, "NAME_A", "00010000", "406,1,5HFIRST;"),
        OwnedTestEntity::new(406, 15, "NAME_B", "00010000", "406,1,6HSECOND;"),
    ];
    let decoded = decode(owned_test_file(&entities));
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
fn a_v4_body_name_keeps_its_control_character() {
    let square = "106,1,5,0,0,0,1,0,1,1,0,1,0,0;";
    let entities = [
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(106, 63, "MODEL", "00010000", square),
        OwnedTestEntity::new(106, 63, "PCURVE", "00010500", square),
        OwnedTestEntity::new(142, 0, "ON_SURF", "00010000", "142,0,1,5,3,3;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,7,0,1,11;"),
        OwnedTestEntity::new(406, 15, "NAME", "00010000", "406,1,3HA\tB;"),
    ];
    let decoded = decode(owned_test_file_with_global(&entities, GLOBAL_V4));
    let names: Vec<_> = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .filter_map(|body| body.name.as_deref())
        .collect();
    assert_eq!(names, ["A\tB"]);
}

#[test]
fn free_carriers_state_color_blank_status_label_and_level() {
    let blanked_line =
        |label: &str| OwnedTestEntity::new(110, 0, label, "01000000", "110,0.,0.,0.,1.,0.,0.;");
    let result = decode(owned_test_file_with_directory_fields(
        &[blanked_line("EDGE1"), blanked_line("EDGE2")],
        &[(1, 2)],
        &[],
        &[(1, 5), (3, 7)],
        &[],
        &[],
    ));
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

fn level_functions(bytes: Vec<u8>) -> (Vec<(String, Option<String>)>, Vec<String>) {
    let result = decode(bytes);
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
fn a_level_function_describes_a_level_without_geometry() {
    let (layers, unread) = level_functions(leveled_line_file(&[(3, "406,2,0,5HBOLTS;", 7)]));
    assert_eq!(layers, [layer("5", None), layer("7", Some("BOLTS"))]);
    assert!(unread.is_empty(), "{unread:?}");
}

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
fn a_level_function_on_definition_levels_describes_each_listed_level() {
    let (layers, unread) = level_functions(leveled_line_file(&[
        (1, "406,2,5,7;", 0),
        (3, "406,2,0,5HBOLTS;", -3),
    ]));
    assert_eq!(
        layers,
        [layer("5", Some("BOLTS")), layer("7", Some("BOLTS"))]
    );
    assert!(unread.is_empty(), "{unread:?}");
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

fn face_name(names: &[&str]) -> (Option<String>, Vec<String>) {
    let result = decode(explicit_vertex_loop_file_with_face_properties(names));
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
fn type314_with_zero_length_hollerith_name_retains_rgb_and_colors_referencing_entity() {
    let bytes = owned_test_file_with_global_and_directory_fields(
        &[
            OwnedTestEntity::new(314, 0, "COLOR", "00000200", "314,60.,40.,20.,0H;"),
            OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,5,0,0;"),
        ],
        GLOBAL_V5_3,
        &[(3, -1)],
        &[],
        &[],
        &[],
        &[],
    );
    let result = decode(bytes);
    assert_eq!(
        code_count(result.report(), IgesLossCode::ParameterLiteralUnusable),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        code_count(result.report(), IgesLossCode::DisplayDataNotProjected),
        0,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.ir().model.appearances.len(), 1);
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert_eq!(result.ir().model.appearances[0].name, None);
    let color = result.ir().model.appearances[0]
        .base_color
        .expect("retained RGB base_color");
    assert!((color.r.get() - 0.6).abs() < 1e-12);
    assert!((color.g.get() - 0.4).abs() < 1e-12);
    assert!((color.b.get() - 0.2).abs() < 1e-12);
}
