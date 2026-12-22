// SPDX-License-Identifier: Apache-2.0

use crate::directory::{DirectoryEntry, SourceStatus};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::global::GlobalTable;
use crate::loss::IgesLossCode;
use crate::test_support::test_drawing_and_trimming::{
    view_list_associativity_file, view_list_associativity_file_with_global,
};
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_global, owned_test_file_with_global_and_directory_fields,
    OwnedTestEntity,
};
use crate::test_support::test_solids_and_structure::test_drawing_views::{
    clipped_view_file, placed_perspective_view, placed_view, reflected_view_file, sheet_file,
    sheet_file_with_global, transformed_view_file,
};
use crate::test_support::test_solids_and_structure::{
    defaulted_text_and_view_fields_file, distinct_drawing_sheet_ids_file,
    drawing_with_conflicting_size_properties_file, drawing_with_properties_file,
    duplicate_drawing_sheet_ids_file, malformed_view_parameter_type_file,
    out_of_table_depth_clipping_view_file, out_of_table_segmented_display_file,
    segmented_view_visibility_file, shared_drawing_sheet_id_file, view_forms_file,
    view_visibility_forms_file,
};
use crate::IgesCodec;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Sheet, View};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;

use super::view_frame;
use super::{
    clipping_plane_valid, depth_clipping_valid, display_flag_valid, drawing_directory_valid,
    drawing_property_value, has_in_plane_component, standard_color_valid, standard_line_font_valid,
    view_directory_valid, views_visible_directory_valid, DrawingPropertyValue,
};
use crate::parameter::{ParameterRecord, Token, TokenValue};

fn directory_entry(entity_type: i64, form: i64) -> DirectoryEntry {
    DirectoryEntry {
        source_offset: 0,
        source_length: Some(160),
        sequence: 1,
        entity_type,
        parameter_start: 0,
        structure: 0,
        line_font: Some(0),
        level: Some(0),
        view: Some(0),
        transform: 0,
        label_display: Some(0),
        status_padding_recovered: false,
        status: SourceStatus::from_codes([0, 0, 1, 0]),
        line_weight: Some(0),
        color: Some(0),
        parameter_line_count: 0,
        form,
        reserved: [[b' '; 8]; 2],
        label: [b' '; 8],
        subscript: Some(0),
    }
}

#[test]
fn drawing_presentation_directory_rules_match_the_iges_tables() {
    let mut drawing = directory_entry(404, 0);
    assert!(drawing_directory_valid(&drawing, GlobalTable::V4_0));
    assert!(drawing_directory_valid(&drawing, GlobalTable::V5_0));
    drawing.status.set_subordinate(1);
    assert!(!drawing_directory_valid(&drawing, GlobalTable::V4_0));
    assert!(!drawing_directory_valid(&drawing, GlobalTable::V5_0));
    drawing.status.set_subordinate(0);
    drawing.status.set_use_flag(2);
    assert!(drawing_directory_valid(&drawing, GlobalTable::V4_0));
    assert!(!drawing_directory_valid(&drawing, GlobalTable::V5_0));
    drawing.status.set_use_flag(0);
    assert!(!drawing_directory_valid(&drawing, GlobalTable::V4_0));
    assert!(!drawing_directory_valid(&drawing, GlobalTable::V5_0));
    drawing.status.set_use_flag(1);
    drawing.status.set_blank(1);
    drawing.status.set_hierarchy(3);
    assert!(drawing_directory_valid(&drawing, GlobalTable::V4_0));
    assert!(drawing_directory_valid(&drawing, GlobalTable::V5_0));

    for field in 0..4 {
        let mut candidate = directory_entry(404, 0);
        match field {
            0 => candidate.structure = 1,
            1 => candidate.line_font = Some(1),
            2 => candidate.line_weight = Some(1),
            _ => candidate.color = Some(1),
        }
        assert!(drawing_directory_valid(&candidate, GlobalTable::V4_0));
        assert!(!drawing_directory_valid(&candidate, GlobalTable::V5_0));
    }

    let mut view = directory_entry(410, 0);
    assert!(view_directory_valid(&view, GlobalTable::V4_0));
    view.status.set_subordinate(2);
    assert!(view_directory_valid(&view, GlobalTable::V4_0));
    view.status.set_subordinate(0);
    view.status.set_use_flag(2);
    assert!(view_directory_valid(&view, GlobalTable::V4_0));
    assert!(!view_directory_valid(&view, GlobalTable::V5_0));
    assert!(!view_directory_valid(&view, GlobalTable::V5Later));
    view.status.set_use_flag(1);
    view.status.set_blank(1);
    view.status.set_hierarchy(3);
    assert!(view_directory_valid(&view, GlobalTable::V4_0));
    assert!(view_directory_valid(&view, GlobalTable::V5_0));
    assert!(view_directory_valid(&view, GlobalTable::V5Later));
    for field in 0..4 {
        let mut candidate = directory_entry(410, 1);
        match field {
            0 => candidate.structure = 1,
            1 => candidate.line_font = Some(1),
            2 => candidate.line_weight = Some(1),
            _ => candidate.color = Some(1),
        }
        assert!(view_directory_valid(&candidate, GlobalTable::V4_0));
        assert!(view_directory_valid(&candidate, GlobalTable::V5Later));
    }
    view.level = Some(2);
    view.view = Some(3);
    view.label_display = Some(5);
    assert!(view_directory_valid(&view, GlobalTable::V4_0));
    assert!(view_directory_valid(&view, GlobalTable::V5Later));

    for form in [3, 4] {
        let mut visible = directory_entry(402, form);
        assert!(views_visible_directory_valid(&visible, GlobalTable::V4_0));
        assert!(views_visible_directory_valid(&visible, GlobalTable::V5_0));
        visible.status.set_subordinate(1);
        assert!(!views_visible_directory_valid(&visible, GlobalTable::V4_0));
        assert!(!views_visible_directory_valid(&visible, GlobalTable::V5_0));
        visible.status.set_subordinate(0);
        visible.status.set_use_flag(0);
        assert!(views_visible_directory_valid(&visible, GlobalTable::V4_0));
        assert!(!views_visible_directory_valid(&visible, GlobalTable::V5_0));
        visible.status.set_use_flag(2);
        assert!(views_visible_directory_valid(&visible, GlobalTable::V4_0));
        assert!(!views_visible_directory_valid(&visible, GlobalTable::V5_0));
        visible.status.set_use_flag(1);
        visible.status.set_blank(1);
        visible.status.set_hierarchy(3);
        assert!(views_visible_directory_valid(&visible, GlobalTable::V4_0));
        assert!(views_visible_directory_valid(&visible, GlobalTable::V5_0));
        for field in 0..4 {
            let mut candidate = directory_entry(402, form);
            match field {
                0 => candidate.structure = 1,
                1 => candidate.line_font = Some(1),
                2 => candidate.line_weight = Some(1),
                _ => candidate.color = Some(1),
            }
            assert!(views_visible_directory_valid(&candidate, GlobalTable::V4_0));
            assert!(views_visible_directory_valid(&candidate, GlobalTable::V5_0));
        }
        visible.level = Some(2);
        visible.view = Some(3);
        visible.transform = 5;
        visible.label_display = Some(7);
        assert!(views_visible_directory_valid(&visible, GlobalTable::V4_0));
        assert!(views_visible_directory_valid(&visible, GlobalTable::V5_0));
    }

    let segmented = directory_entry(402, 19);
    assert!(!views_visible_directory_valid(
        &segmented,
        GlobalTable::V4_0
    ));
    assert!(views_visible_directory_valid(&segmented, GlobalTable::V5_0));
    assert!(views_visible_directory_valid(
        &segmented,
        GlobalTable::V5Later
    ));
}

#[test]
fn drawing_size_accepts_finite_zero_extents() {
    let record = ParameterRecord::from_test_tokens(
        1,
        1..2,
        Vec::new(),
        4,
        vec![
            Token {
                value: TokenValue::Integer(406),
                span: 0..0,
            },
            Token {
                value: TokenValue::Integer(2),
                span: 0..0,
            },
            Token {
                value: TokenValue::real(0.0),
                span: 0..0,
            },
            Token {
                value: TokenValue::real(0.0),
                span: 0..0,
            },
        ],
        Vec::new(),
    );

    assert_eq!(
        drawing_property_value(16, &record),
        Some(DrawingPropertyValue::Size(
            cadmpeg_ir::units::FiniteVector::new([0.0, 0.0]).expect("finite size")
        ))
    );
}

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
    IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_directory_fields(
                &[
                    OwnedTestEntity {
                        entity_type: 410,
                        form: 0,
                        label: "VIEW".into(),
                        status: "00020200",
                        parameters: "410,1,1,0,0,0,0,0,0;".into(),
                    },
                    OwnedTestEntity {
                        entity_type: 116,
                        form: 0,
                        label: "NOTELOC".into(),
                        status: "00010100",
                        parameters: "116,5,6,0,0;".into(),
                    },
                    OwnedTestEntity {
                        entity_type: 404,
                        form: 0,
                        label: "DRAWING".into(),
                        status: drawing_status,
                        parameters: "404,1,1,10,20,1,3;".into(),
                    },
                ],
                global,
                fields.0,
                fields.1,
                EMPTY,
                fields.2,
                fields.3,
            )),
            &DecodeOptions::default(),
        )
        .unwrap()
}

#[test]
fn decode_drawing_directory_contract_follows_the_declared_dialect() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    let v4 = decode_drawing_directory_case(GLOBAL_V4, "00000200", true);
    let v4_drawings = &v4.ir().native.namespace_any("iges").unwrap().arenas()["drawings"];
    assert_eq!(v4_drawings.len(), 1);
    assert!(!v4.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::EntityNotProjected.kind()
            && loss
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                == Some("directory_entry:D5")
    }));

    let v5_use = decode_drawing_directory_case(GLOBAL_V5_0, "00000200", false);
    assert!(v5_use.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::EntityNotProjected.kind()
            && loss
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                == Some("directory_entry:D5")
    }));

    let v5_fields = decode_drawing_directory_case(GLOBAL_V5_0, "00000100", true);
    assert!(v5_fields.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::EntityNotProjected.kind()
            && loss
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                == Some("directory_entry:D5")
    }));

    let v5_valid = decode_drawing_directory_case(GLOBAL_V5_0, "00000100", false);
    assert_eq!(
        v5_valid.ir().native.namespace_any("iges").unwrap().arenas()["drawings"].len(),
        1
    );
    assert!(!v5_valid.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::EntityNotProjected.kind()
            && loss
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                == Some("directory_entry:D5")
    }));
}

#[test]
fn decode_view_visibility_use_flag_follows_v4_and_v5_rules() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let decode = |global: &[u8], status: &'static str| {
        IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global(
                    &[
                        OwnedTestEntity {
                            entity_type: 410,
                            form: 0,
                            label: "VIEW".into(),
                            status: "00000100",
                            parameters: "410,1,1,0,0,0,0,0,0,1,3,0;".into(),
                        },
                        OwnedTestEntity {
                            entity_type: 402,
                            form: 3,
                            label: "VISIBLE".into(),
                            status,
                            parameters: "402,1,0,1;".into(),
                        },
                    ],
                    global,
                )),
                &DecodeOptions::default(),
            )
            .unwrap()
    };

    let v4 = decode(GLOBAL_V4, "00000200");
    assert!(v4.report().losses.iter().all(|loss| {
        loss.code != IgesLossCode::EntityNotProjected.kind()
            || loss
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                != Some("directory_entry:D3")
    }));
    assert_eq!(
        v4.ir().native.namespace_any("iges").unwrap().arenas()["view_visibility"].len(),
        1
    );

    let v5 = decode(GLOBAL_V5_0, "00000200");
    assert!(
        v5.report().losses.iter().any(|loss| {
            loss.code == IgesLossCode::EntityNotProjected.kind()
                && loss
                    .provenance
                    .as_ref()
                    .and_then(|provenance| provenance.tag.as_deref())
                    == Some("directory_entry:D3")
        }),
        "{:#?}",
        v5.report().losses
    );
}

#[test]
fn decode_quarantines_presentation_entities_with_invalid_directory_contracts() {
    let cases = [
        (
            "drawing",
            vec![OwnedTestEntity {
                entity_type: 404,
                form: 1,
                label: "DRAWING".into(),
                status: "00000000",
                parameters: "404,1,1,0,0,0;".into(),
            }],
            "directory_entry:D1",
        ),
        (
            "view",
            vec![OwnedTestEntity {
                entity_type: 410,
                form: 0,
                label: "VIEW".into(),
                status: "00000000",
                parameters: "410,1,1,0,0,0,0,0,0;".into(),
            }],
            "directory_entry:D1",
        ),
        (
            "segmented visibility",
            vec![
                OwnedTestEntity {
                    entity_type: 410,
                    form: 0,
                    label: "VIEW".into(),
                    status: "00000100",
                    parameters: "410,1,1,0,0,0,0,0,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 402,
                    form: 19,
                    label: "SEGMENTS".into(),
                    status: "00010000",
                    parameters: "402,1,1,0.5,0,,,1;".into(),
                },
            ],
            "directory_entry:D3",
        ),
        (
            "view visibility",
            vec![
                OwnedTestEntity {
                    entity_type: 410,
                    form: 0,
                    label: "VIEW".into(),
                    status: "00000100",
                    parameters: "410,1,1,0,0,0,0,0,0,1,3,0;".into(),
                },
                OwnedTestEntity {
                    entity_type: 402,
                    form: 3,
                    label: "VISIBLE".into(),
                    status: "00010000",
                    parameters: "402,1,0,1;".into(),
                },
            ],
            "directory_entry:D3",
        ),
    ];

    for (kind, entities, expected_tag) in cases {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file(&entities)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let losses = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
            .collect::<Vec<_>>();
        assert_eq!(losses.len(), 1, "{kind}: {:#?}", result.report().losses);
        assert_eq!(
            losses[0]
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref()),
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
fn drawing_enumerations_match_the_iges_tables() {
    for value in 0..=3 {
        assert!(depth_clipping_valid(value));
    }
    assert!(!depth_clipping_valid(-1));
    assert!(!depth_clipping_valid(4));

    for value in 0..=1 {
        assert!(display_flag_valid(value));
    }
    assert!(!display_flag_valid(-1));
    assert!(!display_flag_valid(2));

    for value in 1..=5 {
        assert!(standard_line_font_valid(value));
    }
    assert!(!standard_line_font_valid(0));
    assert!(!standard_line_font_valid(6));

    for value in 0..=8 {
        assert!(standard_color_valid(value));
    }
    assert!(!standard_color_valid(-1));
    assert!(!standard_color_valid(9));
}

#[test]
fn clipping_plane_use_flag_follows_the_declared_dialect() {
    let mut target = DirectoryEntry {
        source_offset: 0,
        source_length: Some(160),
        sequence: 1,
        entity_type: 108,
        parameter_start: 0,
        structure: 0,
        line_font: Some(0),
        level: Some(0),
        view: Some(0),
        transform: 0,
        label_display: Some(0),
        status_padding_recovered: false,
        status: SourceStatus::from_codes([0, 0, 0, 0]),
        line_weight: Some(0),
        color: Some(0),
        parameter_line_count: 0,
        form: 0,
        reserved: [[b' '; 8]; 2],
        label: [b' '; 8],
        subscript: Some(0),
    };
    for use_flag in [0, 1, 2, 5] {
        target.status.set_use_flag(use_flag);
        assert!(
            clipping_plane_valid(&target, GlobalTable::V4_0),
            "{use_flag}"
        );
    }
    for use_flag in [3, 4] {
        target.status.set_use_flag(use_flag);
        assert!(
            !clipping_plane_valid(&target, GlobalTable::V4_0),
            "{use_flag}"
        );
    }
    assert!(!clipping_plane_valid(&target, GlobalTable::V5_0));
    target.status.set_use_flag(1);
    assert!(clipping_plane_valid(&target, GlobalTable::V5_0));
}

#[test]
fn decode_rejects_file_duplicate_drawing_sheet_ids() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(duplicate_drawing_sheet_ids_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 2, "{:#?}", result.report().losses);
    let tags = losses
        .iter()
        .map(|loss| {
            loss.provenance
                .as_ref()
                .and_then(|provenance| provenance.tag.as_deref())
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(tags, ["directory_entry:D3", "directory_entry:D9"]);
}

#[test]
fn decode_accepts_distinct_drawing_sheet_id_pairs() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(distinct_drawing_sheet_ids_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_rejects_drawing_sheet_id_referenced_by_two_drawings() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(shared_drawing_sheet_id_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(losses.len(), 1, "{:#?}", result.report().losses);
    assert_eq!(
        losses[0]
            .provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref()),
        Some("directory_entry:D3")
    );
}

#[test]
fn decode_types_orthographic_and_perspective_views() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(view_forms_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let views = &result.ir().native.namespace_any("iges").unwrap().arenas()["views"];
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
fn decode_rejects_out_of_table_depth_clipping_indicator() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(out_of_table_depth_clipping_view_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
}

#[test]
fn decode_rejects_out_of_table_segmented_display_flag() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(out_of_table_segmented_display_file()),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
}

#[test]
fn decode_applies_defaults_and_accepts_zero_text_box_dimensions() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(defaulted_text_and_view_fields_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(
        result.report().losses.iter().all(|loss| {
            loss.code == IgesLossCode::ViewScaleUnitAssumed.kind()
                || loss.code == IgesLossCode::NoteWidthNotStated.kind()
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_does_not_default_wrong_typed_view_fields() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(malformed_view_parameter_type_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .count();
    assert_eq!(losses, 1, "{:#?}", result.report().losses);
}

#[test]
fn decode_types_view_visibility_and_display_overrides() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(view_visibility_forms_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let visibility = &result.ir().native.namespace_any("iges").unwrap().arenas()["view_visibility"];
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
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == IgesLossCode::ViewScaleUnitAssumed.kind()),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_view_visibility_defaults_omitted_entity_count_and_color() {
    for (form, parameters) in [(3, "402,1,,1;"), (4, "402,1,,1,1,0,,1;")] {
        let bytes = owned_test_file(&[
            OwnedTestEntity {
                entity_type: 410,
                form: 0,
                label: "VIEW".into(),
                status: "00000100",
                parameters: "410,1,1,0,0,0,0,0,0,1,3,0;".into(),
            },
            OwnedTestEntity {
                entity_type: 402,
                form,
                label: "VISIBLE".into(),
                status: "00000100",
                parameters: parameters.into(),
            },
        ]);
        let result = IgesCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let visibility =
            &result.ir().native.namespace_any("iges").unwrap().arenas()["view_visibility"];
        let fields = visibility[0].fields().unwrap();
        assert_eq!(fields["declared_view_count"], 1, "form={form}");
        assert!(fields["declared_entity_count"].is_null(), "form={form}");
        assert_eq!(
            fields["displays"].as_array().unwrap().len(),
            1,
            "form={form}"
        );
        assert!(
            fields["entities"].as_array().unwrap().is_empty(),
            "form={form}"
        );
        assert!(
            result
                .report()
                .losses
                .iter()
                .all(|loss| loss.code == IgesLossCode::ViewScaleUnitAssumed.kind()),
            "form={form}: {:#?}",
            result.report().losses
        );
    }
}

#[test]
fn decode_view_visibility_entity_count_requirement_follows_dialect() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let decode = |global: &[u8], visible_parameters: &str| {
        IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global(
                    &[
                        OwnedTestEntity {
                            entity_type: 410,
                            form: 0,
                            label: "VIEW".into(),
                            status: "00000100",
                            parameters: "410,1,1,0,0,0,0,0,0,1,3,0;".into(),
                        },
                        OwnedTestEntity {
                            entity_type: 402,
                            form: 3,
                            label: "VISIBLE".into(),
                            status: "00000100",
                            parameters: visible_parameters.into(),
                        },
                    ],
                    global,
                )),
                &DecodeOptions::default(),
            )
            .unwrap()
    };

    let v4 = decode(GLOBAL_V4, "402,1,,1;");
    let v4_losses = v4
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::EntityNotProjected.kind())
        .collect::<Vec<_>>();
    assert_eq!(v4_losses.len(), 1, "{:#?}", v4.report().losses);
    assert_eq!(
        v4_losses[0]
            .provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref()),
        Some("directory_entry:D3")
    );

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
    let result = IgesCodec
        .decode(
            &mut Cursor::new(segmented_view_visibility_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let segmented =
        &result.ir().native.namespace_any("iges").unwrap().arenas()["segmented_visibility"][0];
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
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == IgesLossCode::ViewScaleUnitAssumed.kind()),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn decode_types_drawing_view_placement_annotations_and_sheet_properties() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(drawing_with_properties_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let drawing = &result.ir().native.namespace_any("iges").unwrap().arenas()["drawings"][0];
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
    let result = IgesCodec
        .decode(
            &mut Cursor::new(drawing_with_conflicting_size_properties_file()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let drawing = &result.ir().native.namespace_any("iges").unwrap().arenas()["drawings"][0];

    assert!(drawing.fields().unwrap()["size"].is_null());
    assert_eq!(drawing.fields().unwrap()["ambiguous_property_forms"][0], 16);
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == IgesLossCode::DrawingPropertyAmbiguous.kind())
        .expect("ambiguous drawing property loss");
    assert_eq!(
        loss.provenance
            .as_ref()
            .and_then(|provenance| provenance.tag.as_deref()),
        Some("directory_entry:D13")
    );
}

#[test]
fn decode_types_view_list_with_required_back_pointers() {
    let result = IgesCodec
        .decode(
            &mut Cursor::new(view_list_associativity_file(true)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let view_list = result.ir().native.namespace_any("iges").unwrap().arenas()["associativities"]
        .iter()
        .find(|value| value.fields().unwrap()["kind"] == "view_list")
        .unwrap();
    assert_eq!(view_list.fields().unwrap()["declared_visible_count"], 1);
    assert_eq!(
        view_list.fields().unwrap()["view"],
        "iges:entity:directory#1"
    );
    assert_eq!(
        view_list.fields().unwrap()["visible_entities"][0],
        "iges:entity:directory#5"
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == IgesLossCode::ViewScaleUnitAssumed.kind()),
        "{:#?}",
        result.report().losses
    );

    let missing = IgesCodec
        .decode(
            &mut Cursor::new(view_list_associativity_file(false)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(missing.report().losses.iter().any(|loss| {
        loss.message.contains("entity type 402 form 6")
            && loss.message.contains("predefined associativity")
    }));
}

#[test]
fn decode_types_v4_view_list_with_required_back_pointers() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = IgesCodec
        .decode(
            &mut Cursor::new(view_list_associativity_file_with_global(true, GLOBAL_V4)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let view_list = result.ir().native.namespace_any("iges").unwrap().arenas()["associativities"]
        .iter()
        .find(|value| value.fields().unwrap()["kind"] == "view_list")
        .unwrap();
    assert_eq!(view_list.fields().unwrap()["declared_visible_count"], 1);
    assert_eq!(
        view_list.fields().unwrap()["view"],
        "iges:entity:directory#1"
    );
    assert_eq!(
        view_list.fields().unwrap()["visible_entities"][0],
        "iges:entity:directory#5"
    );
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == IgesLossCode::ViewScaleUnitAssumed.kind()),
        "{:#?}",
        result.report().losses
    );
}

fn decoded(bytes: Vec<u8>) -> DecodeResult {
    IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// The drawing record of `result` with the id `id`.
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

/// The messages of the losses of `result` with the code `code`.
fn messages(result: &DecodeResult, code: IgesLossCode) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.clone())
        .collect()
}

fn position(sheet: &Sheet) -> Option<[f64; 2]> {
    sheet.items[0]
        .position
        .map(cadmpeg_ir::units::FiniteVector::get)
}

fn size(sheet: &Sheet) -> Option<[f64; 2]> {
    sheet.size.map(|size| [size.width.get(), size.height.get()])
}

#[test]
fn a_drawing_projects_as_a_sheet_that_places_its_view() {
    let result = decoded(drawing_with_properties_file());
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
    let result = decoded(sheet_file(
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
fn a_drawing_without_a_units_property_is_read_in_the_model_unit() {
    let result = decoded(sheet_file(placed_view(), &[(16, "406,2,210,297;")]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D5"));
    assert_eq!(position(sheet), Some([10.0, 20.0]));
    assert_eq!(size(sheet), Some([210.0, 297.0]));
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn conflicting_units_properties_state_no_placement_or_size() {
    let result = decoded(sheet_file(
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
fn a_units_property_that_names_no_known_unit_states_no_placement() {
    let result = decoded(sheet_file(placed_view(), &[(17, "406,2,3,5HFURLG;")]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D5"));
    assert_eq!(position(sheet), None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingUnitsUnresolved),
        [
            "the drawing-units property names no known unit; the view placements and the size \
          are not stated",
            "the decoded drawings that place the view resolve no one drawing unit, so the view \
             states no scale"
        ]
    );
}

#[test]
fn a_size_property_that_is_not_positive_states_no_size() {
    let result = decoded(sheet_file(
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
    let result = decoded(sheet_file(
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
    let result = decoded(clipped_view_file());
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
    let result = decoded(transformed_view_file(b"124,1,0,0,5,0,0,-1,6,0,1,0,7;"));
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
fn a_transformation_without_a_view_axis_gives_no_view_frame() {
    let flat = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ])
    .unwrap();
    assert!(view_frame(flat).is_err());
    assert!(view_frame(Transform::identity()).is_ok());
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
    let property = |form, parameters: &str| OwnedTestEntity {
        entity_type: 406,
        form,
        label: "PROPERTY".into(),
        status: "00010000",
        parameters: parameters.into(),
    };
    let drawing = |parameters: &str| OwnedTestEntity {
        entity_type: 404,
        form: 0,
        label: "DRAWING".into(),
        status: "00000100",
        parameters: parameters.into(),
    };
    let result = decoded(owned_test_file(&[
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

#[test]
fn view_scales_and_drawing_lengths_follow_the_model_unit_and_scale() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,0.5,1,2HIN,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let result = decoded(sheet_file_with_global(global, placed_view(), &[]));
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
fn a_units_property_that_does_not_read_states_no_placement() {
    let result = decoded(sheet_file(placed_view(), &[(17, "406,2,12,2HIN;")]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D5"));
    assert_eq!(position(sheet), None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingUnitsUnresolved)[0],
        "the drawing names no drawing-units property that reads; the view placements and the \
         size are not stated"
    );
}

#[test]
fn an_omitted_form_1_angle_is_no_rotation() {
    let result = decoded(owned_test_file(&[
        placed_view(),
        OwnedTestEntity {
            entity_type: 404,
            form: 1,
            label: "DRAWING".into(),
            status: "00000100",
            parameters: "404,1,1,10,20,,0;".into(),
        },
    ]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D3"));
    assert_eq!(
        sheet.items[0].rotation.map(cadmpeg_ir::scalar::Angle::get),
        Some(0.0)
    );
}

#[test]
fn a_view_origin_that_is_not_finite_in_millimetres_is_charged() {
    let result = decoded(owned_test_file(&[
        placed_view(),
        OwnedTestEntity {
            entity_type: 406,
            form: 17,
            label: "UNITS".into(),
            status: "00010000",
            parameters: "406,2,7,2HKM;".into(),
        },
        OwnedTestEntity {
            entity_type: 404,
            form: 0,
            label: "DRAWING".into(),
            status: "00000100",
            parameters: "404,1,1,1.0D303,20,0,0,1,3;".into(),
        },
    ]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D5"));
    assert_eq!(position(sheet), None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingValueUnusable),
        ["the origin of view D1 is not finite in sheet millimetres"]
    );
}

#[test]
fn a_view_that_no_drawing_places_reads_its_scale_in_the_model_unit() {
    let result = decoded(transformed_view_file(b"124,1,0,0,5,0,0,-1,6,0,1,0,7;"));
    assert_eq!(
        messages(&result, IgesLossCode::ViewScaleUnitAssumed),
        [
            "no decoded drawing places the view, so its scale is read with the model unit as its \
          drawing unit"
        ]
    );
}

#[test]
fn drawing_entity_finding_names_the_entity_and_gives_up_nothing() {
    let entry = directory_entry(404, 0);
    let mut losses = Vec::new();
    crate::entities::push_entity_finding(&mut losses, &entry, format_args!("missing"));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].message,
        "IGES entity type 404 form 0 was not projected: missing"
    );
}

#[test]
fn a_reflected_model_to_view_transformation_gives_no_view_record() {
    let result = decoded(reflected_view_file());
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
fn property_pointers_that_do_not_read_state_no_placement() {
    for parameters in ["404,1,1,10,20,0,0,1,3,9;", "404,1,1,10,20,0,0,1,1;"] {
        let result = decoded(owned_test_file(&[
            placed_view(),
            OwnedTestEntity {
                entity_type: 406,
                form: 17,
                label: "UNITS".into(),
                status: "00010000",
                parameters: "406,2,1,2HIN;".into(),
            },
            OwnedTestEntity {
                entity_type: 404,
                form: 0,
                label: "DRAWING".into(),
                status: "00000100",
                parameters: parameters.into(),
            },
        ]));
        let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D5"));
        assert_eq!(position(sheet), None, "{parameters}");
        assert_eq!(
            messages(&result, IgesLossCode::DrawingUnitsUnresolved)[0],
            "the property pointers of the drawing do not read; the view placements, the size, \
             and the name are not stated",
            "{parameters}"
        );
    }
}

#[test]
fn a_form_0_view_block_is_not_rotated() {
    let result = decoded(sheet_file(placed_view(), &[]));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D3"));
    assert_eq!(
        sheet.items[0].rotation.map(cadmpeg_ir::scalar::Angle::get),
        Some(0.0)
    );
}

#[test]
fn a_property_that_does_not_read_is_not_a_candidate() {
    let result = decoded(sheet_file(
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
fn a_view_scale_that_is_not_finite_in_millimetres_is_not_stated() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0D300,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let mut view = placed_view();
    view.parameters = "410,1,1.0D10,0,0,0,0,0,0;".into();
    let result = decoded(sheet_file_with_global(global, view, &[]));
    let view = view_of(drawing_record(&result, "iges:model:drawing#D1"));
    assert_eq!(view.scale, None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingValueUnusable),
        ["the view scale is not finite in sheet millimetres"]
    );
}

#[test]
fn a_drawing_size_that_is_not_finite_in_millimetres_is_not_stated() {
    let result = decoded(sheet_file(
        placed_view(),
        &[(17, "406,2,7,2HKM;"), (16, "406,2,1.0D303,10;")],
    ));
    let sheet = sheet_of(drawing_record(&result, "iges:model:drawing#D7"));
    assert_eq!(size(sheet), None);
    assert_eq!(
        messages(&result, IgesLossCode::DrawingValueUnusable),
        ["the drawing-size property is not finite in sheet millimetres"]
    );
}
