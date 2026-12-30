// SPDX-License-Identifier: Apache-2.0

use crate::test_support::{
    assert_only_code, code_count, code_has_tag, decode, iges_arena, record_where, source_tag,
};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::view_list_associativity_file;
use crate::test_support::test_owned::{
    owned_spec, owned_test_file, owned_test_file_with_global,
    owned_test_file_with_global_and_directory_fields, OwnedTestEntity,
};
use crate::test_support::test_solids_and_structure::test_drawing_views::{
    clipped_view_file, placed_perspective_view, placed_view, reflected_view_file, sheet_file,
    sheet_file_with_global, transformed_view_file,
};
use crate::test_support::test_solids_and_structure::{
    drawing_with_conflicting_size_properties_file, drawing_with_properties_file,
    duplicate_drawing_sheet_ids_file, malformed_view_parameter_type_file,
    segmented_view_visibility_file, shared_drawing_sheet_id_file, view_forms_file,
    view_visibility_forms_file,
};
use crate::IgesCodec;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Sheet, View};
use cadmpeg_ir::topology::Unstated;

use super::has_in_plane_component;

fn decode_drawing_directory_case(
    global: &'static [u8],
    drawing_status: &'static str,
    nonzero_display_fields: bool,
) -> DecodeResult {
    const EMPTY: &[(u32, i64)] = &[];
    const NONZERO: &[(u32, i64)] = &[(5, 1)];
    let fields = if nonzero_display_fields {
        (NONZERO, NONZERO, NONZERO, NONZERO)
    } else {
        (EMPTY, EMPTY, EMPTY, EMPTY)
    };
    decode(owned_test_file_with_global_and_directory_fields(
        &[
            OwnedTestEntity::new(410, 0, "VIEW", "00020200", "410,1,1,0,0,0,0,0,0;"),
            OwnedTestEntity::new(116, 0, "NOTELOC", "00010100", "116,5,6,0,0;"),
            OwnedTestEntity::new(404, 0, "DRAWING", drawing_status, "404,1,1,10,20,1,3;"),
        ],
        global,
        fields.0,
        fields.1,
        EMPTY,
        fields.2,
        fields.3,
    ))
}

#[test]
fn decode_drawing_directory_contract_follows_the_declared_dialect() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let v4 = decode_drawing_directory_case(GLOBAL_V4, "00000200", true);
    let v4_drawings = &v4.ir().native.namespace_any("iges").unwrap().arenas()["drawings"];
    assert_eq!(v4_drawings.len(), 1);
    assert!(!code_has_tag(
        v4.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D5"
    ));

    let v5_use = decode_drawing_directory_case(GLOBAL_V5_0, "00000200", false);
    assert_eq!(
        v5_use.ir().native.namespace_any("iges").unwrap().arenas()["drawings"].len(),
        1
    );
    assert!(code_has_tag(
        v5_use.report(),
        IgesLossCode::DirectoryMetadataNoncanonical,
        "directory_entry:D5"
    ));
    assert!(!code_has_tag(
        v5_use.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D5"
    ));

    let v5_fields = decode_drawing_directory_case(GLOBAL_V5_0, "00000100", true);
    assert_eq!(
        v5_fields
            .ir()
            .native
            .namespace_any("iges")
            .unwrap()
            .arenas()["drawings"]
            .len(),
        1
    );
    assert!(code_has_tag(
        v5_fields.report(),
        IgesLossCode::DirectoryMetadataNoncanonical,
        "directory_entry:D5"
    ));
    assert!(!code_has_tag(
        v5_fields.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D5"
    ));

    let v5_geometry_use = decode_drawing_directory_case(GLOBAL_V5_0, "00000000", false);
    assert!(code_has_tag(
        v5_geometry_use.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D5"
    ));

    let v5_valid = decode_drawing_directory_case(GLOBAL_V5_0, "00000100", false);
    assert_eq!(
        v5_valid.ir().native.namespace_any("iges").unwrap().arenas()["drawings"].len(),
        1
    );
    assert!(!code_has_tag(
        v5_valid.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D5"
    ));
}

#[test]
fn v5_view_retains_definition_use_flag_clipping_plane_with_noncanonical_warning() {
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let retained = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                108,
                0,
                "CLIP",
                "00010200",
                "108,1.0,0.0,0.0,10.0,0,0,0,0,0;",
            ),
            OwnedTestEntity::new(410, 0, "VIEW", "00020100", "410,1,1.0,1,0,0,0,0,0;"),
        ],
        GLOBAL_V5_0,
    ));
    assert_eq!(
        retained.ir().native.namespace_any("iges").unwrap().arenas()["views"].len(),
        1
    );
    assert!(code_has_tag(
        retained.report(),
        IgesLossCode::DirectoryMetadataNoncanonical,
        "directory_entry:D3"
    ));
    assert!(!code_has_tag(
        retained.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D3"
    ));

    let refused = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                108,
                0,
                "CLIP",
                "00010000",
                "108,1.0,0.0,0.0,10.0,0,0,0,0,0;",
            ),
            OwnedTestEntity::new(410, 0, "VIEW", "00020100", "410,1,1.0,1,0,0,0,0,0;"),
        ],
        GLOBAL_V5_0,
    ));
    assert!(code_has_tag(
        refused.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D3"
    ));
}

#[test]
fn decode_view_visibility_use_flag_follows_v4_and_v5_rules() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let decode = |global: &[u8], status: &'static str| {
        decode(owned_test_file_with_global(
            &[
                OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0,1,3,0;"),
                OwnedTestEntity::new(402, 3, "VISIBLE", status, "402,1,0,1;"),
            ],
            global,
        ))
    };

    let v4 = decode(GLOBAL_V4, "00000200");
    assert!(!code_has_tag(
        v4.report(),
        IgesLossCode::EntityNotProjected,
        "directory_entry:D3"
    ));
    assert_eq!(
        v4.ir().native.namespace_any("iges").unwrap().arenas()["view_visibility"].len(),
        1
    );

    let v5 = decode(GLOBAL_V5_0, "00000200");
    assert!(
        code_has_tag(
            v5.report(),
            IgesLossCode::EntityNotProjected,
            "directory_entry:D3"
        ),
        "{:#?}",
        v5.report().losses
    );
}

#[test]
fn decode_quarantines_presentation_entities_with_invalid_directory_contracts() {
    let cases = [
        (
            "drawing",
            vec![OwnedTestEntity::new(
                404,
                1,
                "DRAWING",
                "00000000",
                "404,1,1,0,0,0;",
            )],
            "directory_entry:D1",
        ),
        (
            "view",
            vec![OwnedTestEntity::new(
                410,
                0,
                "VIEW",
                "00000000",
                "410,1,1,0,0,0,0,0,0;",
            )],
            "directory_entry:D1",
        ),
        (
            "segmented visibility",
            vec![
                OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0;"),
                OwnedTestEntity::new(402, 19, "SEGMENTS", "00010000", "402,1,1,0.5,0,,,1;"),
            ],
            "directory_entry:D3",
        ),
        (
            "view visibility",
            vec![
                OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0,1,3,0;"),
                OwnedTestEntity::new(402, 3, "VISIBLE", "00010000", "402,1,0,1;"),
            ],
            "directory_entry:D3",
        ),
    ];

    for (kind, entities, expected_tag) in cases {
        let result = decode(owned_test_file(&entities));
        let losses = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
            .collect::<Vec<_>>();
        assert_eq!(losses.len(), 1, "{kind}: {:#?}", result.report().losses);
        assert_eq!(
            source_tag(losses[0]),
            Some(expected_tag),
            "{kind}: {:#?}",
            result.report().losses
        );
    }
}

#[test]
fn view_up_component_test_is_scale_invariant() {
    assert!(has_in_plane_component(
        [0.0, 0.0, 1.0e-200],
        [0.0, 1.0e-200, 0.0]
    ));
    assert!(has_in_plane_component(
        [1.0e200, 0.0, 0.0],
        [1.0e200, 1.0e184, 0.0]
    ));
    assert!(!has_in_plane_component(
        [1.0e200, 0.0, 0.0],
        [1.0e200, 0.0, 0.0]
    ));
}

#[test]
fn decode_rejects_file_duplicate_drawing_sheet_ids() {
    let result = decode(duplicate_drawing_sheet_ids_file());
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 2, "{:#?}", result.report().losses);
    let tags = losses
        .iter()
        .map(|loss| source_tag(loss).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(tags, ["directory_entry:D3", "directory_entry:D9"]);
}

#[test]
fn decode_rejects_drawing_sheet_id_referenced_by_two_drawings() {
    let result = decode(shared_drawing_sheet_id_file());
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1, "{:#?}", result.report().losses);
    assert_eq!(source_tag(losses[0]), Some("directory_entry:D3"));
}

#[test]
fn decode_types_orthographic_and_perspective_views() {
    let result = decode(view_forms_file());
    let views = iges_arena(&result, "views");
    assert_eq!(views.len(), 3);
    assert_eq!(
        views[0].fields().unwrap()["projection"],
        "orthographic_parallel"
    );
    assert!(views[0].fields().unwrap()["scale"].is_null());
    assert_eq!(
        views[0].fields().unwrap()["clipping_planes"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(views[1].fields().unwrap()["projection"], "perspective");
    assert_eq!(views[1].fields().unwrap()["view_plane_normal"][2], 1.0);
    assert_eq!(views[1].fields().unwrap()["center_of_projection"][2], 10.0);
    assert_eq!(views[1].fields().unwrap()["clipping_window"][0], -2.0);
    assert_eq!(views[1].fields().unwrap()["depth_clipping"], 3);
    assert_eq!(views[2].fields().unwrap()["view_plane_normal"][2], 1.0e-200);
    assert_eq!(views[2].fields().unwrap()["view_up"][1], 1.0e-200);
    let codes: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    assert_eq!(
        codes,
        vec![
            IgesLossCode::ViewScaleUnitAssumed.kind(),
            IgesLossCode::DrawingRecordNotProjected.kind(),
            IgesLossCode::DrawingRecordNotProjected.kind(),
        ],
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_does_not_default_wrong_typed_view_fields() {
    let result = decode(malformed_view_parameter_type_file());
    let losses = code_count(result.report(), IgesLossCode::EntityNotProjected);
    assert_eq!(losses, 1, "{:#?}", result.report().losses);
}

#[test]
fn decode_types_view_visibility_and_display_overrides() {
    let result = decode(view_visibility_forms_file());
    let visibility = iges_arena(&result, "view_visibility");
    assert_eq!(visibility.len(), 2);
    assert_eq!(visibility[0].fields().unwrap()["form"], 3);
    assert_eq!(
        visibility[0].fields().unwrap()["displays"][0]["view"],
        "iges:presentation:view#D1"
    );
    assert!(visibility[0].fields().unwrap()["displays"][0]["line_font"].is_null());
    assert_eq!(visibility[1].fields().unwrap()["form"], 4);
    assert_eq!(
        visibility[1].fields().unwrap()["displays"][0]["line_font"],
        1
    );
    assert_eq!(visibility[1].fields().unwrap()["displays"][0]["color"], 2);
    assert_eq!(
        visibility[1].fields().unwrap()["displays"][0]["line_weight"],
        3
    );
    assert_only_code(&result, IgesLossCode::ViewScaleUnitAssumed);
}

#[test]
fn a_view_display_names_only_the_definition_forms_of_a_color_and_a_line_font() {
    for (color_form, font_form, projected) in [(0, 2, true), (1, 2, false), (0, 3, false)] {
        let result = decode(owned_spec(&format!(
            "\
VIEW@00000100 410,1,1,0,0,0,0,0,0,1,5,0;
SEGMENTS/19@00000100 402,1,1,0.5,0,-7,-9,1;
VISIBLE/4@00000100 402,1,0,1,0,9,-7,3;
COLOR/{color_form}@00000200 314,0,0,0;
FONT/{font_form}@00000200 304,2,1,1,1H1;",
        )));
        for tag in ["directory_entry:D3", "directory_entry:D5"] {
            let refused = result.report().losses.iter().any(|loss| {
                loss.code == IgesLossCode::EntityNotProjected.kind()
                    && source_tag(loss) == Some(tag)
            });
            assert_eq!(refused, !projected, "{tag} {color_form} {font_form}");
        }
    }
}

#[test]
fn decode_view_visibility_entity_count_requirement_follows_dialect() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let decode = |global: &[u8], visible_parameters: &str| {
        decode(owned_test_file_with_global(
            &[
                OwnedTestEntity::new(410, 0, "VIEW", "00000100", "410,1,1,0,0,0,0,0,0,1,3,0;"),
                OwnedTestEntity::new(402, 3, "VISIBLE", "00000100", visible_parameters),
            ],
            global,
        ))
    };

    let v4 = decode(GLOBAL_V4, "402,1,,1;");
    let v4_losses = v4
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(v4_losses.len(), 1, "{:#?}", v4.report().losses);
    assert_eq!(source_tag(v4_losses[0]), Some("directory_entry:D3"));

    let v5 = decode(GLOBAL_V5_0, "402,1,,1;");
    assert!(
        v5.report()
            .losses
            .iter()
            .all(|loss| loss.code != IgesLossCode::EntityNotProjected.kind()),
        "{:#?}",
        v5.report().losses
    );
    let visibility = &v5.ir().native.namespace_any("iges").unwrap().arenas()["view_visibility"];
    assert_eq!(visibility.len(), 1);
    assert_eq!(
        visibility[0].fields().unwrap()["displays"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(visibility[0].fields().unwrap()["entities"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn decode_preserves_ordered_segmented_view_display() {
    let result = decode(segmented_view_visibility_file());
    let segmented = &iges_arena(&result, "segmented_visibility")[0];
    assert_eq!(
        segmented.fields().unwrap()["blocks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(segmented.fields().unwrap()["blocks"][0]["breakpoint"], 0.5);
    assert_eq!(
        segmented.fields().unwrap()["blocks"][0]["color"]["kind"],
        "omitted"
    );
    assert_eq!(segmented.fields().unwrap()["blocks"][1]["breakpoint"], 1.0);
    assert_eq!(
        segmented.fields().unwrap()["blocks"][1]["color"]["value"],
        2
    );
    assert_eq!(
        segmented.fields().unwrap()["blocks"][1]["line_font"]["value"],
        3
    );
    assert_only_code(&result, IgesLossCode::ViewScaleUnitAssumed);
}

#[test]
fn decode_types_drawing_view_placement_annotations_and_sheet_properties() {
    let result = decode(drawing_with_properties_file());
    let drawing = &iges_arena(&result, "drawings")[0];
    assert_eq!(drawing.fields().unwrap()["form"], 1);
    assert_eq!(
        drawing.fields().unwrap()["views"][0]["view"],
        "iges:presentation:view#D1"
    );
    assert_eq!(drawing.fields().unwrap()["views"][0]["origin"][0], 10.0);
    assert_eq!(drawing.fields().unwrap()["views"][0]["rotation"], 0.5);
    assert_eq!(
        drawing.fields().unwrap()["annotations"][0],
        "iges:entity:directory#3"
    );
    assert_eq!(drawing.fields().unwrap()["size"][0], 210.0);
    assert_eq!(drawing.fields().unwrap()["size"][1], 297.0);
    assert_eq!(drawing.fields().unwrap()["units_flag"], 2);
    assert_eq!(
        u64::from(crate::test_support::native_bytes(&drawing.fields().unwrap()["units_name"])[0]),
        77
    );
    assert_eq!(
        u64::from(crate::test_support::native_bytes(&drawing.fields().unwrap()["name"])[0]),
        68
    );
    let codes: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    assert_eq!(
        codes,
        vec![IgesLossCode::DrawingAnnotationsNotProjected.kind(); 1],
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_reports_conflicting_drawing_property_values() {
    let result = decode(drawing_with_conflicting_size_properties_file());
    let drawing = &iges_arena(&result, "drawings")[0];

    assert!(drawing.fields().unwrap()["size"].is_null());
    assert_eq!(drawing.fields().unwrap()["ambiguous_property_forms"][0], 16);
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == IgesLossCode::DrawingPropertyAmbiguous.kind())
        .expect("ambiguous drawing property loss");
    assert_eq!(source_tag(loss), Some("directory_entry:D13"));
}

#[test]
fn decode_types_view_list_with_required_back_pointers() {
    let result = decode(view_list_associativity_file(true));
    let view_list = record_where(iges_arena(&result, "associativities"), "kind", "view_list");
    assert_eq!(view_list.fields().unwrap()["declared_visible_count"], 1);
    assert_eq!(
        view_list.fields().unwrap()["view"],
        "iges:entity:directory#1"
    );
    assert_eq!(
        view_list.fields().unwrap()["visible_entities"][0],
        "iges:entity:directory#5"
    );
    assert_only_code(&result, IgesLossCode::ViewScaleUnitAssumed);

    let missing = decode(view_list_associativity_file(false));
    assert!(missing.report().losses.iter().any(|loss| {
        loss.message.contains("entity type 402 form 6")
            && loss.message.contains("predefined associativity")
    }));
}

fn drawing_record<'a>(result: &'a DecodeResult, id: &str) -> &'a Drawing {
    result
        .ir()
        .model
        .drawings
        .iter()
        .find(|drawing| drawing.id.to_string() == id)
        .unwrap_or_else(|| panic!("{id}: {:#?}", result.ir().model.drawings))
}

fn sheet_of(drawing: &Drawing) -> &Sheet {
    let DrawingDefinition::Sheet(sheet) = &drawing.definition else {
        panic!("a sheet: {drawing:#?}");
    };
    sheet
}

fn view_of(drawing: &Drawing) -> &View {
    let DrawingDefinition::View(view) = &drawing.definition else {
        panic!("a view: {drawing:#?}");
    };
    view
}

fn messages(result: &DecodeResult, code: IgesLossCode) -> Vec<String> {
    cadmpeg_test_support::losses::charged_kind(&result.report().losses, &code.kind())
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn position(sheet: &Sheet) -> Option<[f64; 2]> {
    sheet.items[0]
        .position
        .map(cadmpeg_ir::scalar::FiniteVector::get)
}

fn size(sheet: &Sheet) -> Option<[f64; 2]> {
    sheet.size.map(|size| [size.width.get(), size.height.get()])
}

#[test]
fn a_drawing_projects_as_a_sheet_that_places_its_view() {
    let result = decode(drawing_with_properties_file());
    let drawing = drawing_record(&result, "iges:model:drawing#D11");
    let sheet = sheet_of(drawing);
    assert_eq!(drawing.name.as_deref(), Some("DETAIL1"));
    assert_eq!(size(sheet), Some([210.0, 297.0]));
    assert_eq!(sheet.items.len(), 1);
    assert_eq!(sheet.items[0].drawing.to_string(), "iges:model:drawing#D1");
    assert_eq!(position(sheet), Some([10.0, 20.0]));
    assert_eq!(
        sheet.items[0].rotation.map(cadmpeg_ir::scalar::Angle::get),
        Some(0.5)
    );
    assert_eq!(drawing.unstated, Some(Unstated::Members));
    assert_eq!(
        messages(&result, IgesLossCode::DrawingAnnotationsNotProjected).len(),
        1
    );
    let view = view_of(drawing_record(&result, "iges:model:drawing#D1"));
    assert_eq!(
        view.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(1.0)
    );
    assert_eq!(
        view.direction.map(|axis| *axis.as_raw()),
        Some([0.0, 0.0, 1.0])
    );
    assert_eq!(
        view.x_direction.map(|axis| *axis.as_raw()),
        Some([1.0, 0.0, 0.0])
    );
    assert_eq!(
        view.origin.map(|origin| {
            let point = origin.get();
            [point.x, point.y, point.z]
        }),
        Some([0.0, 0.0, 0.0])
    );
}

#[test]
fn drawing_lengths_take_the_drawing_units_property() {
    let result = decode(sheet_file(
        placed_view(),
        &[(16, "406,2,10,20;"), (17, "406,2,1,2HIN;")],
    ));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D7"));
    assert_eq!(position(sheet), Some([254.0, 508.0]));
    assert_eq!(size(sheet), Some([254.0, 508.0]));
    let view = view_of(drawing_record(&result, "iges:model:drawing#D1"));
    assert_eq!(
        view.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(25.4)
    );
}

#[test]
fn conflicting_units_properties_state_no_placement_or_size() {
    let result = decode(sheet_file(
        placed_view(),
        &[
            (16, "406,2,210,297;"),
            (17, "406,2,1,2HIN;"),
            (17, "406,2,2,2HMM;"),
        ],
    ));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D9"));
    assert_eq!(position(sheet), None);
    assert_eq!(size(sheet), None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingUnitsUnresolved),
        [
            "the drawing names drawing-units properties that do not state one unit; the view \
             placements and the size are not stated",
            "the decoded drawings that place the view resolve no one drawing unit, so the view \
             states no scale"
        ]
    );
}

#[test]
fn a_size_property_that_is_not_positive_states_no_size() {
    let result = decode(sheet_file(
        placed_view(),
        &[(16, "406,2,0,297;"), (17, "406,2,2,2HMM;")],
    ));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D7"));
    assert_eq!(size(sheet), None);
    assert_eq!(position(sheet), Some([10.0, 20.0]));
    assert_eq!(
        messages(&result, IgesLossCode::DrawingSizeUnusable),
        ["the drawing-size property is not positive"]
    );
}

#[test]
fn a_placed_perspective_view_is_a_native_sheet_item() {
    let result = decode(sheet_file(
        placed_perspective_view(),
        &[(17, "406,2,2,2HMM;")],
    ));
    let view = drawing_record(&result, "iges:model:drawing#D1");
    assert!(
        matches!(
            &view.definition,
            DrawingDefinition::Native { native_type: Some(name) } if name.as_str() == "Perspective View"
        ),
        "{view:#?}"
    );
    let drawing = drawing_record(&result, "iges:model:drawing#D5");
    assert_eq!(sheet_of(drawing).items.len(), 1);
    assert_eq!(position(sheet_of(drawing)), Some([10.0, 20.0]));
    assert_eq!(drawing.unstated, None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingRecordNotProjected),
        [
            "the view is a native drawing record: the perspective view entity is untested in IGES \
          5.3, so the decoder states no reading of it"
        ]
    );
}

#[test]
fn a_view_with_clipping_planes_projects_without_them() {
    let result = decode(clipped_view_file());
    let drawing = drawing_record(&result, "iges:model:drawing#D3");
    assert_eq!(drawing.unstated, Some(Unstated::Members));
    let view = view_of(drawing);
    assert_eq!(
        view.direction.map(|axis| *axis.as_raw()),
        Some([0.0, 0.0, 1.0])
    );
    assert_eq!(
        messages(&result, IgesLossCode::ViewClippingNotProjected),
        ["the view's clipping planes are not stated"]
    );
}

#[test]
fn a_view_frame_comes_from_its_model_to_view_transformation() {
    let result = decode(transformed_view_file(b"124,1,0,0,5,0,0,-1,6,0,1,0,7;"));
    let view = view_of(drawing_record(&result, "iges:model:drawing#D3"));
    assert_eq!(
        view.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(2.0)
    );
    assert_eq!(
        view.direction.map(|axis| *axis.as_raw()),
        Some([0.0, 1.0, 0.0])
    );
    assert_eq!(
        view.x_direction.map(|axis| *axis.as_raw()),
        Some([1.0, 0.0, 0.0])
    );
    assert_eq!(
        view.origin.map(|origin| {
            let point = origin.get();
            [point.x, point.y, point.z]
        }),
        Some([-5.0, -7.0, 6.0])
    );
}

#[test]
fn a_model_whose_entity_budget_has_no_room_for_its_drawings_decodes_without_them() {
    let decode_with = |max_entities| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_entities = max_entities;
        IgesCodec.decode(&mut Cursor::new(drawing_with_properties_file()), &options)
    };
    let has_drawings =
        |limit| decode_with(limit).is_ok_and(|result| result.ir().model.drawings.len() == 2);
    let (mut low, mut high) = (0, 1 << 16);
    assert!(has_drawings(high));
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if has_drawings(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    let short = decode_with(high - 1).expect("the model decodes without a drawing");
    assert!(short.ir().model.drawings.len() < 2);
    assert!(messages(&short, IgesLossCode::DrawingRecordNotProjected)
        .iter()
        .any(|message| message.ends_with("the entities budget left by the model cannot hold it")));
}

#[test]
fn a_view_that_drawings_of_different_units_place_states_no_scale() {
    let property = |form, parameters: &str| {
        OwnedTestEntity::new(406, form, "PROPERTY", "00010000", parameters)
    };
    let drawing =
        |parameters: &str| OwnedTestEntity::new(404, 0, "DRAWING", "00000100", parameters);
    let result = decode(owned_test_file(&[
        placed_view(),
        property(17, "406,2,1,2HIN;"),
        property(17, "406,2,2,2HMM;"),
        drawing("404,1,1,10,20,0,0,1,3;"),
        drawing("404,1,1,10,20,0,0,1,5;"),
    ]));
    let view = view_of(drawing_record(&result, "iges:model:drawing#D1"));
    assert_eq!(view.scale, None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingUnitsUnresolved),
        [
            "the decoded drawings that place the view resolve no one drawing unit, so the view \
             states no scale"
        ]
    );
    let inch = sheet_of(drawing_record(&result, "iges:model:drawing#D7"));
    assert_eq!(position(inch), Some([254.0, 508.0]));
}

#[test]
fn a_geometry_depth_decode_states_drawings_without_native_records() {
    let decode_at = |depth: cadmpeg_core::decode::DecodeDepth| {
        IgesCodec
            .decode(
                &mut Cursor::new(drawing_with_properties_file()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap()
    };
    let geometry = decode_at(cadmpeg_core::decode::DecodeDepth::Geometry);
    assert_eq!(geometry.ir().model.drawings.len(), 2);
    assert!(geometry
        .ir()
        .model
        .drawings
        .iter()
        .all(|drawing| drawing.native_ref.is_none()));
    assert!(
        messages(&geometry, IgesLossCode::ProjectionInvalid).is_empty(),
        "{:#?}",
        geometry.report().losses
    );
    let full = decode_at(cadmpeg_core::decode::DecodeDepth::Design);
    assert!(full
        .ir()
        .model
        .drawings
        .iter()
        .all(|drawing| drawing.native_ref.is_some()));
}

#[test]
fn view_scales_and_drawing_lengths_follow_the_model_unit_and_scale() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,0.5,1,2HIN,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = decode(sheet_file_with_global(global, placed_view(), &[]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D3"));
    assert_eq!(
        position(sheet),
        Some([254.0, 508.0]),
        "{:#?}",
        result.report().losses
    );
    let view = view_of(drawing_record(&result, "iges:model:drawing#D1"));
    assert_eq!(
        view.scale.map(cadmpeg_ir::scalar::PositiveReal::get),
        Some(0.5)
    );
}

#[test]
fn a_view_origin_that_is_not_finite_in_millimetres_is_charged() {
    let result = decode(owned_test_file(&[
        placed_view(),
        OwnedTestEntity::new(406, 17, "UNITS", "00010000", "406,2,7,2HKM;"),
        OwnedTestEntity::new(404, 0, "DRAWING", "00000100", "404,1,1,1.0D303,20,0,0,1,3;"),
    ]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D5"));
    assert_eq!(position(sheet), None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingValueUnusable),
        ["the origin of view D1 is not finite in sheet millimetres"]
    );
}

#[test]
fn a_reflected_model_to_view_transformation_gives_no_view_record() {
    let result = decode(reflected_view_file());
    assert!(result.ir().model.drawings.is_empty());
    assert_eq!(
        messages(&result, IgesLossCode::DrawingRecordNotProjected),
        [
            "the view has no neutral view record: the model-to-view transformation reflects, so \
          its view frame is not right-handed"
        ]
    );
}

#[test]
fn a_property_that_does_not_read_is_not_a_candidate() {
    let result = decode(sheet_file(
        placed_view(),
        &[
            (17, "406,2,12,2HIN;"),
            (17, "406,2,1,2HIN;"),
            (16, "406,3,100,100,1;"),
            (16, "406,2,10,5;"),
        ],
    ));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D11"));
    assert_eq!(position(sheet), Some([254.0, 508.0]));
    assert_eq!(size(sheet), Some([254.0, 127.0]));
    assert!(
        messages(&result, IgesLossCode::DrawingUnitsUnresolved).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn a_spent_entity_budget_refuses_the_sheet_before_any_view_it_places() {
    let stated = |max_entities| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_entities = max_entities;
        IgesCodec
            .decode(&mut Cursor::new(drawing_with_properties_file()), &options)
            .ok()
            .map(|result| {
                result
                    .ir()
                    .model
                    .drawings
                    .iter()
                    .map(|drawing| drawing.id.to_string())
                    .collect::<Vec<_>>()
            })
    };
    let (mut low, mut high) = (0, 1 << 16);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if stated(middle).is_some_and(|drawings| drawings.len() == 2) {
            high = middle;
        } else {
            low = middle;
        }
    }
    assert_eq!(
        stated(high - 1).expect("the model decodes with one drawing record"),
        ["iges:model:drawing#D1"]
    );
    assert!(stated(high - 2)
        .expect("the model decodes with no drawing record")
        .is_empty());
}
