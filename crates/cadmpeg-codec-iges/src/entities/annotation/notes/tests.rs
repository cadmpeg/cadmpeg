// SPDX-License-Identifier: Apache-2.0
use crate::test_support::decode;
use std::io::Cursor;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm,
    VerticalAnchor,
};
use cadmpeg_ir::scalar::{Angle, Length};

use crate::ids::Stem;
use crate::loss::IgesLossCode;
use crate::test_support::test_cards::{
    card, directory_card, fixed_ascii_with_global, global_card_count, parameter_card,
};
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_colors, owned_test_file_with_fields,
    owned_test_file_with_global, owned_test_file_with_levels, DirectoryFields, OwnedTestEntity,
    FIXTURE_GLOBAL,
};
use crate::IgesCodec;

const INCH_GLOBAL: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,1,2HIN,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

fn note_entity(form: i64, status: &'static str, parameters: &str) -> OwnedTestEntity {
    OwnedTestEntity::new(212, form, "NOTE", status, parameters)
}

fn one_string(height: &str, font: &str, slant: &str, mirror: u8, vertical: u8) -> String {
    format!("212,1,5,10,{height},{font},{slant},0.5,{mirror},{vertical},1,2,3,5HHELLO;")
}

fn annotations(result: &DecodeResult) -> &[PmiAnnotation] {
    &result.ir().model.pmi
}

#[track_caller]
fn one_note(result: &DecodeResult) -> &PmiAnnotation {
    let [annotation] = annotations(result) else {
        panic!(
            "one note: {:#?} {:#?}",
            result.ir().model.pmi,
            result.report().losses
        );
    };
    annotation
}

fn presentation(annotation: &PmiAnnotation) -> &Presentation {
    let PmiDefinition::Presentation(presentation) = &annotation.definition else {
        panic!("a presentation: {annotation:#?}");
    };
    presentation
}

fn losses(result: &DecodeResult, code: IgesLossCode) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .cloned()
        .collect()
}

#[track_caller]
fn assert_note_code(result: &DecodeResult, code: IgesLossCode) {
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()),
        "{:#?}",
        result.report().losses
    );
}

fn note_losses(result: &DecodeResult) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string().contains("annotation."))
        .map(|loss| loss.code.clone())
        .collect()
}

/// The native option `name` of `annotation`.
fn option(annotation: &PmiAnnotation, name: &str) -> Option<NativeOption> {
    annotation
        .native_options
        .iter()
        .find(|(key, _)| key.to_string() == name)
        .map(|(_, option)| option.clone())
}

fn length(value: f64) -> NativeOption {
    NativeOption::Length(Dimension::Literal(Length::new(value).unwrap()))
}

fn angle(value: f64) -> NativeOption {
    NativeOption::Angle(Dimension::Literal(Angle::new(value).unwrap()))
}

fn integer(value: i64) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(value))
}

fn text(value: &str) -> NativeOption {
    NativeOption::Text(Dimension::Literal(NonBlankString::new(value).unwrap()))
}

fn set() -> NativeOption {
    NativeOption::Bool(Dimension::Literal(true))
}

fn plane(annotation: &PmiAnnotation) -> (cadmpeg_ir::transform::Transform, [f64; 2], f64) {
    let Some(Placement::Plane {
        plane,
        at: Some(at),
        rotation: Some(rotation),
    }) = &presentation(annotation).placement
    else {
        panic!("a plane placement: {annotation:#?}");
    };
    (*plane, at.get(), rotation.get())
}

#[test]
fn a_model_space_note_states_its_text_plane_height_and_font() {
    let result = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "18", "1.5707963267948966", 0, 0),
    )]));
    let annotation = one_note(&result);
    assert_eq!(
        annotation.id,
        crate::ids::pmi(&Stem::directory(1_u32).slot(1_usize))
    );
    assert_eq!(annotation.visible, Some(true));
    assert!(annotation.targets.is_empty());
    let presentation = presentation(annotation);
    assert_eq!(presentation.form, Some(PresentationForm::Note));
    assert_eq!(presentation.text.as_deref(), Some("HELLO"));
    let (plane, at, rotation) = plane(annotation);
    assert_eq!(plane.affine_rows()[2][3], 3.0);
    assert_eq!(at, [1.0, 2.0]);
    assert_eq!(rotation, 0.5);
    let anchor = presentation.anchor.expect("an anchor");
    assert_eq!(anchor.horizontal, HorizontalAnchor::Left);
    assert_eq!(anchor.vertical, VerticalAnchor::Baseline);
    let style = presentation.text_style.as_ref().expect("a text style");
    assert_eq!(
        style.height.map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(2.5)
    );
    assert_eq!(style.font_family.as_deref(), Some("Helvetica"));
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn note_lengths_follow_the_model_unit() {
    let result = decode(owned_test_file_with_global(
        &[note_entity(
            0,
            "00000100",
            &one_string("0.5", "1", "", 0, 0),
        )],
        INCH_GLOBAL,
    ));
    let annotation = one_note(&result);
    let (plane, at, _) = plane(annotation);
    assert!((plane.affine_rows()[2][3] - 76.2).abs() < 1.0e-9);
    assert!((at[0] - 25.4).abs() < 1.0e-9 && (at[1] - 50.8).abs() < 1.0e-9);
    let style = presentation(annotation).text_style.as_ref().unwrap();
    assert!((style.height.unwrap().get() - 12.7).abs() < 1.0e-9);
    assert_eq!(style.font_family, None);
    assert_eq!(option(annotation, "iges:box_width"), Some(length(254.0)));
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
    assert_eq!(
        option(one_note(&result), "iges:box_width"),
        Some(length(10.0 * 25.4))
    );
}

#[test]
fn an_omitted_box_width_is_charged_where_the_font_gives_no_widths() {
    for (font, charged) in [("1", true), ("18", false)] {
        let result = decode(owned_test_file(&[note_entity(
            0,
            "00000100",
            &format!("212,1,5,,2.5,{font},,0,0,0,1,2,3,5HHELLO;"),
        )]));
        let [annotation] = annotations(&result) else {
            panic!("one note: {:#?}", result.report().losses);
        };
        assert_eq!(option(annotation, "iges:box_width"), None);
        assert_eq!(
            losses(&result, IgesLossCode::NoteWidthNotStated).len(),
            usize::from(charged),
            "{font}"
        );
    }
}

#[test]
fn a_symbol_font_string_states_no_text() {
    for font in ["0", "1001"] {
        let result = decode(owned_test_file(&[note_entity(
            0,
            "00000100",
            &one_string("2.5", font, "", 0, 0),
        )]));
        let annotation = one_note(&result);
        assert_eq!(presentation(annotation).text, None, "{font}");
        assert_note_code(&result, IgesLossCode::NoteTextNotStated);
    }
}

#[test]
fn a_named_or_defined_font_states_its_family() {
    let named = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "19", "", 0, 0),
    )]));
    let annotation = one_note(&named);
    assert_eq!(
        presentation(annotation)
            .text_style
            .as_ref()
            .unwrap()
            .font_family
            .as_deref(),
        Some("OCR-B")
    );
    assert!(
        note_losses(&named).is_empty(),
        "{:#?}",
        named.report().losses
    );

    let font = |parameters: &str| OwnedTestEntity::new(310, 0, "FONT", "00000200", parameters);
    let defined = decode(owned_test_file(&[
        font("310,101,4HBASE,,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let annotation = one_note(&defined);
    assert_eq!(
        presentation(annotation)
            .text_style
            .as_ref()
            .unwrap()
            .font_family
            .as_deref(),
        Some("BASE")
    );
    assert!(
        note_losses(&defined).is_empty(),
        "{:#?}",
        defined.report().losses
    );
    assert_eq!(
        option(one_note(&defined), "iges:box_width"),
        Some(length(10.0))
    );

    let modifying = decode(owned_test_file(&[
        font("310,101,4HBASE,3,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let [annotation] = annotations(&modifying) else {
        panic!("one note: {:#?}", modifying.report().losses);
    };
    assert_eq!(
        option(annotation, "iges:modified_font_code"),
        Some(integer(3))
    );
    assert!(losses(&modifying, IgesLossCode::NoteFontNotStated).is_empty());
}

#[test]
fn slant_mirror_and_vertical_text_are_stated() {
    let result = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "1", "1.0", 1, 1),
    )]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(option(annotation, "iges:slant_angle"), Some(angle(1.0)));
    assert_eq!(option(annotation, "iges:mirror_flag"), Some(integer(1)));
    assert_eq!(option(annotation, "iges:vertical_text"), Some(set()));
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );

    let upright = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "18", "1.5708", 0, 0),
    )]));
    assert!(
        note_losses(&upright).is_empty(),
        "{:#?}",
        upright.report().losses
    );
    let [annotation] = annotations(&upright) else {
        panic!("one note: {:#?}", upright.report().losses);
    };
    for name in ["iges:slant_angle", "iges:mirror_flag", "iges:vertical_text"] {
        assert_eq!(option(annotation, name), None, "{name}");
    }
}

#[test]
fn a_form_that_relates_strings_states_each_string_and_the_form() {
    let result = decode(owned_test_file(&[note_entity(
        1,
        "00000100",
        "212,2,3,6,2,1,,0,0,0,0,10,0,3HTOP,3,6,2,1,,0,0,0,0,7,0,3HLOW;",
    )]));
    let texts = annotations(&result)
        .iter()
        .map(|annotation| presentation(annotation).text.clone())
        .collect::<Vec<_>>();
    assert_eq!(texts, [Some("TOP".to_owned()), Some("LOW".to_owned())]);
    for annotation in annotations(&result) {
        assert_eq!(option(annotation, "iges:note_form"), Some(integer(1)));
    }
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

fn transformed_note_file(form: &str, matrix: &[u8]) -> Vec<u8> {
    transformed_note_file_with_note(form, matrix, b"212,1,5,10,2.5,1,,0,0,0,1,2,3,5HHELLO;")
}

fn transformed_note_file_with_note(form: &str, matrix: &[u8], note: &[u8]) -> Vec<u8> {
    owned_test_file_with_fields(
        &[
            OwnedTestEntity::new(
                124,
                form.parse().expect("form number"),
                "FRAME",
                "00000000",
                matrix,
            ),
            OwnedTestEntity::new(212, 0, "NOTE", "00000100", note),
        ],
        FIXTURE_GLOBAL,
        DirectoryFields {
            transforms: &[(3, 1)],
            ..DirectoryFields::default()
        },
    )
}

#[test]
fn a_reflecting_transformation_states_the_plane_of_its_axes() {
    let result = decode(transformed_note_file("1", b"124,-1,0,0,0,0,1,0,0,0,0,1,0;"));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
    let (mirrored, at, _) = plane(annotation);
    let rows = mirrored.affine_rows();
    assert_eq!([rows[0][0], rows[1][1], rows[2][2]], [-1.0, 1.0, -1.0]);
    assert_eq!(at, [1.0, 2.0]);
    assert_eq!(option(annotation, "iges:reflected_plane"), Some(set()));
    assert!(losses(&result, IgesLossCode::NotePlacementNotStated).is_empty());

    let turned = decode(transformed_note_file("0", b"124,0,-1,0,5,1,0,0,0,0,0,1,0;"));
    let annotation = one_note(&turned);
    let (turned_plane, at, _) = plane(annotation);
    assert_eq!(turned_plane.affine_rows()[0][3], 5.0);
    assert_eq!(turned_plane.affine_rows()[2][3], 3.0);
    assert_eq!(at, [1.0, 2.0]);
    assert!(losses(&turned, IgesLossCode::NotePlacementNotStated).is_empty());
}

#[test]
fn the_start_depth_is_along_the_transformed_normal() {
    let result = decode(transformed_note_file("0", b"124,1,0,0,0,0,0,-1,0,0,1,0,0;"));
    let annotation = one_note(&result);
    let (plane, _, _) = plane(annotation);
    let rows = plane.affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [0.0, -3.0, 0.0]);
}

#[test]
fn a_rotation_stored_to_seven_digits_states_a_rigid_text_plane() {
    let result = decode(transformed_note_file(
        "0",
        b"124,0.8660254,-0.5,0,0,0.5,0.8660254,0,0,0,0,1,0;",
    ));
    let annotation = one_note(&result);
    let (plane, _, _) = plane(annotation);
    assert!(plane.is_proper_rigid());
    assert!((plane.affine_rows()[0][0] - 0.866_025_4).abs() < 1.0e-6);
}

#[test]
fn a_text_plane_that_is_not_finite_states_no_placement() {
    let result = decode(transformed_note_file_with_note(
        "0",
        b"124,1,0,0,0,0,1,0,0,0,0,1,1.0D308;",
        b"212,1,5,10,2.5,18,,0,0,0,1,2,1.0D308,5HHELLO;",
    ));
    let annotation = one_note(&result);
    assert_eq!(presentation(annotation).placement, None);
    assert_note_code(&result, IgesLossCode::NotePlacementNotStated);
}

#[test]
fn a_zero_box_height_states_no_text_height() {
    let result = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("0", "1", "", 0, 0),
    )]));
    let annotation = one_note(&result);
    assert_eq!(presentation(annotation).text_style, None);
    assert_note_code(&result, IgesLossCode::NoteValueUnusable);
}

#[test]
fn a_start_point_that_is_not_finite_in_millimetres_states_the_plane_alone() {
    let result = decode(owned_test_file_with_global(
        &[note_entity(
            0,
            "00000100",
            "212,1,5,10,0.5,18,,0,0,0,1.0D308,2,3,5HHELLO;",
        )],
        INCH_GLOBAL,
    ));
    let annotation = one_note(&result);
    let Some(Placement::Plane {
        plane,
        at,
        rotation,
    }) = &presentation(annotation).placement
    else {
        panic!("a plane placement: {annotation:#?}");
    };
    assert_eq!(*at, None);
    assert_eq!(rotation.map(Angle::get), Some(0.0));
    assert!((plane.affine_rows()[2][3] - 76.2).abs() < 1.0e-9);
    assert_eq!(presentation(annotation).anchor, None);
    assert_note_code(&result, IgesLossCode::NoteValueUnusable);
}

#[test]
fn a_dependent_note_or_an_empty_string_states_no_presentation() {
    let dependent = decode(owned_test_file(&[note_entity(
        0,
        "00010100",
        &one_string("2.5", "1", "", 0, 0),
    )]));
    assert!(annotations(&dependent).is_empty());
    assert!(
        note_losses(&dependent).is_empty(),
        "{:#?}",
        dependent.report().losses
    );

    let empty = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,0,0,2.5,1,,0,0,0,1,2,3,0H;",
    )]));
    assert!(
        annotations(&empty).is_empty(),
        "{:#?}",
        empty.report().losses
    );
}

#[test]
fn a_geometry_depth_decode_states_the_same_notes() {
    let bytes = owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "1", "", 0, 0),
    )]);
    let decode_at = |depth: cadmpeg_core::decode::DecodeDepth| {
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.as_slice()),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap()
    };
    let geometry = decode_at(cadmpeg_core::decode::DecodeDepth::Geometry);
    let design = decode_at(cadmpeg_core::decode::DecodeDepth::Design);
    assert_eq!(annotations(&geometry).len(), 1);
    assert_eq!(annotations(&geometry), annotations(&design));
}

#[test]
fn a_spent_entity_budget_leaves_out_the_last_strings_and_the_decode_goes_on() {
    let bytes = owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,2,3,6,2,1,,0,0,0,0,10,0,3HTOP,3,6,2,1,,0,0,0,0,7,0,3HLOW;",
    )]);
    let stated = |max_entities| {
        let mut options = DecodeOptions::default();
        options.policy.limits.max_entities = max_entities;
        IgesCodec
            .decode(&mut Cursor::new(bytes.as_slice()), &options)
            .ok()
    };
    let (mut low, mut high) = (0, 1 << 16);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if stated(middle).is_some_and(|result| result.ir().model.pmi.len() == 2) {
            high = middle;
        } else {
            low = middle;
        }
    }
    let one_short = stated(high - 1).expect("the model decodes with one note string");
    let texts = annotations(&one_short)
        .iter()
        .map(|annotation| presentation(annotation).text.clone())
        .collect::<Vec<_>>();
    assert_eq!(texts, [Some("TOP".to_owned())]);
    assert_note_code(&one_short, IgesLossCode::NoteNotStated);
    let none = stated(high - 2).expect("the model decodes with no note string");
    assert!(annotations(&none).is_empty());
}

#[test]
fn latin_1_strings_state_their_characters_and_kanji_strings_none() {
    let kanji = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,8,10,2.5,2001,,0,0,0,1,2,3,8H34413B7A;",
    )]));
    let annotation = one_note(&kanji);
    assert_eq!(presentation(annotation).text, None);
    assert_eq!(
        note_losses(&kanji),
        [IgesLossCode::NoteTextNotStated.kind()]
    );
    assert_eq!(option(annotation, "iges:font_code"), Some(integer(2001)));
    assert_eq!(
        option(annotation, "iges:font_characters"),
        Some(text("34413B7A"))
    );
    assert_note_code(&kanji, IgesLossCode::NoteTextNotStated);
    assert_eq!(
        option(one_note(&kanji), "iges:box_width"),
        Some(length(10.0))
    );

    let latin = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,14,10,2.5,3001,,0,0,0,1,2,3,14H d.i j.`   v u;",
    )]));
    let annotation = one_note(&latin);
    assert_eq!(presentation(annotation).text.as_deref(), Some("déjà vu"));
    assert!(
        note_losses(&latin).is_empty(),
        "{:#?}",
        latin.report().losses
    );
    assert_eq!(
        option(one_note(&latin), "iges:box_width"),
        Some(length(10.0))
    );

    let odd = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,3,10,2.5,3001,,0,0,0,1,2,3,3H AB;",
    )]));
    let annotation = one_note(&odd);
    assert_eq!(presentation(annotation).text.as_deref(), Some(" AB"));
    assert_note_code(&odd, IgesLossCode::NoteTextAssumed);
}

/// The note of every dimension of the file is the string `A` at the origin.
#[test]
fn a_note_of_a_decoded_owner_states_its_strings() {
    let result = decode(crate::test_support::test_drawing_and_trimming::dimension_forms_file());
    let id = crate::ids::pmi(&Stem::directory(1_u32).slot(1_usize));
    let annotation = annotations(&result)
        .iter()
        .find(|annotation| annotation.id == id)
        .unwrap_or_else(|| panic!("the note: {:#?}", result.ir().model.pmi));
    assert_eq!(presentation(annotation).text.as_deref(), Some("A"));
    let (_, at, rotation) = plane(annotation);
    assert_eq!(at, [0.0, 0.0]);
    assert_eq!(rotation, 0.0);
    assert!(losses(&result, IgesLossCode::NoteOwnerNotStated).is_empty());
}

#[test]
fn a_note_that_a_drawing_lists_states_its_text_on_the_sheet() {
    for (form, owner) in [(0, "404,0,1,1;"), (0, "404,,1,1;"), (1, "404,0,1,1;")] {
        let result = decode(owned_test_file(&[
            note_entity(0, "00010100", &one_string("2.5", "18", "", 0, 0)),
            OwnedTestEntity::new(404, form, "DRAWING", "00000100", owner),
        ]));
        let [annotation] = annotations(&result) else {
            panic!("{owner}: one note: {:#?}", result.report().losses);
        };
        assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
        let (on, _, _) = sheet_placement(annotation);
        assert_eq!(on, "iges:model:drawing#D3");
        assert!(losses(&result, IgesLossCode::NoteOwnerNotStated).is_empty());
        assert!(losses(&result, IgesLossCode::DrawingAnnotationsNotProjected).is_empty());
    }
}

#[test]
fn a_note_of_an_undecoded_flag_note_keeps_its_model_placement() {
    let result = decode(owned_test_file(&[
        note_entity(0, "00000100", &one_string("2.5", "18", "", 0, 0)),
        OwnedTestEntity {
            entity_type: 208,
            form: 0,
            label: "FLAG".into(),
            status: "00000100",
            parameters: "208,0,0,0,0,1;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert!(presentation(annotation).placement.is_some());
    assert_eq!(losses(&result, IgesLossCode::NoteOwnerNotStated).len(), 1);
}

#[test]
fn a_drawing_view_count_that_does_not_read_lists_no_note() {
    let result = decode(owned_test_file(&[
        note_entity(0, "00000100", &one_string("2.5", "18", "", 0, 0)),
        OwnedTestEntity {
            entity_type: 404,
            form: 0,
            label: "DRAWING".into(),
            status: "00000100",
            parameters: "404,-1,1,1;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert!(presentation(annotation).placement.is_some());
    assert!(losses(&result, IgesLossCode::NoteOwnerNotStated).is_empty());
}

#[test]
fn an_entity_of_a_form_no_pass_admits_owns_no_note() {
    let result = decode(owned_test_file(&[
        note_entity(0, "00000100", &one_string("2.5", "18", "", 0, 0)),
        OwnedTestEntity {
            entity_type: 216,
            form: 3,
            label: "DIM".into(),
            status: "00000100",
            parameters: "216,1,0,0,0,0;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert!(presentation(annotation).placement.is_some());
}

#[test]
fn a_type_310_font_that_is_not_decoded_reads_its_text_as_ascii() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity {
            entity_type: 310,
            form: 0,
            label: "FONT".into(),
            status: "00000200",
            parameters: "310,101,,18,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;".into(),
        },
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
    assert_eq!(
        presentation(annotation)
            .text_style
            .as_ref()
            .unwrap()
            .font_family,
        None
    );
    assert_eq!(losses(&result, IgesLossCode::NoteTextAssumed).len(), 1);
}

#[test]
fn a_type_310_font_that_modifies_a_symbol_font_states_no_text() {
    let font = |parameters: &str| OwnedTestEntity {
        entity_type: 310,
        form: 0,
        label: "FONT".into(),
        status: "00000200",
        parameters: parameters.into(),
    };
    let direct = decode(owned_test_file(&[
        font("310,101,4HSYMB,1001,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", "212,1,1,10,2.5,-1,,0,0,0,1,2,3,1Hn;"),
    ]));
    let [annotation] = annotations(&direct) else {
        panic!("one note: {:#?}", direct.report().losses);
    };
    assert_eq!(presentation(annotation).text, None);
    assert_eq!(losses(&direct, IgesLossCode::NoteTextNotStated).len(), 1);

    let chained = decode(owned_test_file(&[
        font("310,101,4HSYMB,1001,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        font("310,102,4HMINE,-1,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", "212,1,1,10,2.5,-3,,0,0,0,1,2,3,1Hn;"),
    ]));
    let [annotation] = annotations(&chained) else {
        panic!("one note: {:#?}", chained.report().losses);
    };
    assert_eq!(presentation(annotation).text, None);
    assert_eq!(
        presentation(annotation)
            .text_style
            .as_ref()
            .unwrap()
            .font_family
            .as_deref(),
        Some("MINE")
    );
    assert_eq!(
        option(annotation, "iges:modified_font_code"),
        Some(integer(1001))
    );
    assert_eq!(option(annotation, "iges:font_characters"), Some(text("n")));
    assert!(losses(&chained, IgesLossCode::NoteFontNotStated).is_empty());
}

#[test]
fn a_kanji_null_string_states_nothing() {
    let null = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,1,10,2.5,2001,,0,0,0,1,2,3,1H ;",
    )]));
    assert!(annotations(&null).is_empty(), "{:#?}", null.report().losses);
}

#[test]
fn note_properties_state_a_name_spacing_and_line_ranges() {
    let property = |form: i64, parameters: &str| OwnedTestEntity {
        entity_type: 406,
        form,
        label: "PROPERTY".into(),
        status: "00010000",
        parameters: parameters.into(),
    };
    let result = decode(owned_test_file(&[
        note_entity(
            0,
            "00000100",
            "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,4,3,5,7,9;",
        ),
        property(15, "406,1,6HLABEL1;"),
        property(34, "406,7,2,1,1,2,1,4,5;"),
        property(35, "406,4,1,2,1,5;"),
        property(18, "406,1,0.2;"),
    ]));
    let annotation = one_note(&result);
    assert_eq!(annotation.name.as_deref(), Some("LABEL1"));
    let range = |first: i64, last: i64| NativeOption::List(vec![integer(first), integer(last)]);
    assert_eq!(
        option(annotation, "iges:underscore"),
        Some(NativeOption::List(vec![range(1, 2), range(4, 5)]))
    );
    assert_eq!(option(annotation, "iges:overscore"), None);
    assert_eq!(
        option(annotation, "iges:intercharacter_spacing"),
        Some(NativeOption::Real(Dimension::Literal(
            cadmpeg_ir::scalar::FiniteReal::new(0.2).unwrap()
        )))
    );
    assert!(losses(&result, IgesLossCode::NotePropertyNotStated).is_empty());

    let inverted = decode(owned_test_file(&[
        note_entity(
            0,
            "00000100",
            "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,1,3;",
        ),
        property(34, "406,4,1,1,5,1;"),
    ]));
    assert_eq!(
        losses(&inverted, IgesLossCode::NotePropertyNotStated).len(),
        1
    );

    let names = decode(owned_test_file(&[
        note_entity(
            0,
            "00000100",
            "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,3,3,5,7;",
        ),
        property(15, "406,1,6HLABEL1;"),
        property(15, "406,1,6HLABEL2;"),
        property(15, "406,2,6HLABEL3;"),
    ]));
    let annotation = one_note(&names);
    assert_eq!(annotation.name, None);
    let name_losses = losses(&names, IgesLossCode::NotePropertyNotStated);
    assert_eq!(name_losses.len(), 2, "{name_losses:#?}");
    assert!(name_losses.iter().all(|loss| loss.provenance.is_some()));

    let unread = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,1,9;",
    )]));
    assert_note_code(&unread, IgesLossCode::NotePropertyNotStated);
}

fn card_file(entities: &[([&str; 9], [&str; 9], &[u8])]) -> Vec<u8> {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let mut bytes = fixed_ascii_with_global(global);
    bytes.truncate(bytes.len() - 81);
    for (index, (first, second, _)) in entities.iter().enumerate() {
        let sequence = u32::try_from(2 * index + 1).unwrap();
        let mut first = *first;
        let pointer = (index + 1).to_string();
        first[1] = &pointer;
        bytes.extend(directory_card(first, sequence));
        bytes.extend(directory_card(*second, sequence + 1));
    }
    for (index, (_, _, parameters)) in entities.iter().enumerate() {
        let sequence = u32::try_from(2 * index + 1).unwrap();
        bytes.extend(parameter_card(parameters, sequence, sequence.div_ceil(2)));
    }
    let global_cards = global_card_count(global);
    bytes.extend(card(
        format!(
            "S0000001G{global_cards:07}D{:07}P{:07}",
            2 * entities.len(),
            entities.len()
        )
        .as_bytes(),
        b'T',
        1,
    ));
    bytes
}

const NOTE_TEXT: &[u8] = b"212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO;";

#[test]
fn a_dependent_note_takes_the_matrix_of_the_entity_it_is_part_of() {
    let result = decode(card_file(&[
        (
            ["124", "", "0", "0", "0", "0", "0", "0", "00000000"],
            ["124", "0", "0", "1", "0", "", "", "SHIFT", "0"],
            b"124,1,0,0,10,0,1,0,0,0,0,1,0;",
        ),
        (
            ["212", "", "0", "0", "0", "0", "0", "0", "00010100"],
            ["212", "0", "0", "1", "0", "", "", "NOTE", "0"],
            NOTE_TEXT,
        ),
        (
            ["208", "", "0", "0", "0", "0", "1", "0", "00000100"],
            ["208", "0", "0", "1", "0", "", "", "FLAG", "0"],
            b"208,0,0,0,0,3;",
        ),
    ]));
    let annotation = one_note(&result);
    let (plane, at, _) = plane(annotation);
    let rows = plane.affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [10.0, 0.0, 3.0]);
    assert_eq!(at, [1.0, 2.0]);
}

fn sheet_placement(annotation: &PmiAnnotation) -> (String, [f64; 2], f64) {
    let Some(Placement::Drawing {
        on,
        at: Some(at),
        rotation: Some(rotation),
    }) = &presentation(annotation).placement
    else {
        panic!("a sheet placement: {annotation:#?}");
    };
    (on.to_string(), at.get(), rotation.get())
}

/// The matrix `x -> -x` of the note takes its start point (1, 2) to (-1, 2)
/// and its base line to the direction of -x.
#[test]
fn a_mirrored_note_whose_undecoded_owner_a_drawing_lists_lies_on_its_sheet() {
    let result = decode(card_file(&[
        (
            ["124", "", "0", "0", "0", "0", "0", "0", "00000000"],
            ["124", "0", "0", "1", "1", "", "", "MIRROR", "0"],
            b"124,-1,0,0,0,0,1,0,0,0,0,1,0;",
        ),
        (
            ["212", "", "0", "0", "0", "0", "1", "0", "00010100"],
            ["212", "0", "0", "1", "0", "", "", "NOTE", "0"],
            NOTE_TEXT,
        ),
        (
            ["216", "", "0", "0", "0", "0", "0", "0", "00010100"],
            ["216", "0", "0", "1", "0", "", "", "DIM", "0"],
            b"216,3;",
        ),
        (
            ["404", "", "0", "0", "0", "0", "0", "0", "00000100"],
            ["404", "0", "0", "1", "0", "", "", "DRAWING", "0"],
            b"404,0,1,5;",
        ),
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    let (on, at, rotation) = sheet_placement(annotation);
    assert_eq!(on, "iges:model:drawing#D7");
    assert_eq!(at, [-1.0, 2.0]);
    assert!((rotation - std::f64::consts::PI).abs() < 1.0e-12);
    assert_eq!(option(annotation, "iges:mirrored_on_sheet"), Some(set()));
    assert_eq!(losses(&result, IgesLossCode::NoteOwnerNotStated).len(), 1);
    assert!(losses(&result, IgesLossCode::NotePlacementNotStated).is_empty());
}

#[test]
fn a_note_that_a_decoded_drawing_lists_lies_on_its_sheet() {
    let result = decode(owned_test_file(&[
        note_entity(0, "00010100", &one_string("2.5", "18", "", 0, 0)),
        OwnedTestEntity {
            entity_type: 404,
            form: 0,
            label: "DRAWING".into(),
            status: "00000100",
            parameters: "404,0,1,1;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    let (on, at, rotation) = sheet_placement(annotation);
    assert_eq!(on, "iges:model:drawing#D3");
    assert_eq!(at, [1.0, 2.0]);
    assert_eq!(rotation, 0.5);
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
    assert!(losses(&result, IgesLossCode::DrawingAnnotationsNotProjected).is_empty());
    assert_eq!(result.ir().model.drawings[0].unstated, None);
}

/// The drawing unit is the inch and the model unit the millimetre.
#[test]
fn a_note_on_a_sheet_takes_the_drawing_unit() {
    let result = decode(owned_test_file(&[
        note_entity(0, "00010100", &one_string("0.5", "18", "", 0, 0)),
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
            parameters: "404,0,1,1,0,1,3;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    let (_, at, _) = sheet_placement(annotation);
    assert!((at[0] - 25.4).abs() < 1.0e-9 && (at[1] - 50.8).abs() < 1.0e-9);
    let style = presentation(annotation).text_style.as_ref().unwrap();
    assert!((style.height.unwrap().get() - 12.7).abs() < 1.0e-9);
}

/// The first string of the new note of the file: `TOL!` in ASCII with
/// control codes `TUNL`, fixed characters 2 wide and 3 high at the spacing
/// -0.5, in a box 12 wide at (2, 18).
#[test]
fn a_new_general_note_states_its_strings_and_its_containment_area() {
    let result = decode(crate::test_support::test_solids_and_structure::text_annotation_file());
    let id = crate::ids::pmi(&Stem::directory(3_u32).slot(1_usize));
    let annotation = annotations(&result)
        .iter()
        .find(|annotation| annotation.id == id)
        .unwrap_or_else(|| panic!("the new note: {:#?}", result.ir().model.pmi));
    assert_eq!(presentation(annotation).text.as_deref(), Some("TOL!"));
    let style = presentation(annotation).text_style.as_ref().unwrap();
    assert_eq!(style.height.unwrap().get(), 3.0);
    assert_eq!(style.font_family.as_deref(), Some("Helvetica"));
    let (_, at, _) = plane(annotation);
    assert_eq!(at, [2.0, 18.0]);
    for (name, expected) in [
        ("iges:justification", integer(2)),
        ("iges:containment_width", length(40.0)),
        ("iges:containment_height", length(20.0)),
        ("iges:interline_spacing", length(-5.0)),
        ("iges:variable_width_flag", integer(0)),
        ("iges:character_width", length(2.0)),
        ("iges:character_spacing", length(-0.5)),
        ("iges:control_codes", text("TUNL")),
        ("iges:box_width", length(12.0)),
        ("iges:box_height", length(3.0)),
    ] {
        assert_eq!(option(annotation, name), Some(expected), "{name}");
    }
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn a_note_with_no_stated_string_charges_nothing() {
    let result = decode(owned_test_file(&[
        note_entity(0, "00000100", "212,1,0,0,2.5,1,,0,0,0,1,2,3,0H;"),
        OwnedTestEntity {
            entity_type: 208,
            form: 0,
            label: "FLAG".into(),
            status: "00000100",
            parameters: "208,0,0,0,0,1;".into(),
        },
    ]));
    assert!(annotations(&result).is_empty());
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn type_310_chains_follow_decoded_fonts_only() {
    let font = |parameters: &str| OwnedTestEntity {
        entity_type: 310,
        form: 0,
        label: "FONT".into(),
        status: "00000200",
        parameters: parameters.into(),
    };
    let unmodified = decode(owned_test_file(&[
        font("310,101,4HMINE,0,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let [annotation] = annotations(&unmodified) else {
        panic!("one note: {:#?}", unmodified.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
    assert!(losses(&unmodified, IgesLossCode::NoteFontNotStated).is_empty());

    let complete = decode(owned_test_file(&[
        font("310,101,4HBASE,,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        font("310,102,4HMINE,-1,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-3", "", 0, 0)),
    ]));
    assert_eq!(losses(&complete, IgesLossCode::NoteFontNotStated).len(), 0);
    let [annotation] = annotations(&complete) else {
        panic!("one note: {:#?}", complete.report().losses);
    };
    assert_eq!(option(annotation, "iges:modified_font"), Some(text("BASE")));

    let looping = decode(owned_test_file(&[
        font("310,101,4HMINE,-3,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        font("310,102,,-5,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        font("310,103,,-3,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let [annotation] = annotations(&looping) else {
        panic!("one note: {:#?}", looping.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
    assert_eq!(
        note_losses(&looping),
        [IgesLossCode::NoteTextAssumed.kind()]
    );
}

#[test]
fn an_empty_property_group_reads_as_no_properties() {
    let result = decode(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0;",
    )]));
    assert_eq!(annotations(&result).len(), 1);
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

/// The Type 106 centerline, section lines, or witness line of form `form`.
fn lines_entity(form: i64, status: &'static str, parameters: &str) -> OwnedTestEntity {
    OwnedTestEntity {
        entity_type: 106,
        form,
        label: "LINES".into(),
        status,
        parameters: parameters.into(),
    }
}

/// The ends of each curve that `annotation` draws.
fn drawn_segments(result: &DecodeResult, annotation: &PmiAnnotation) -> Vec<[[f64; 3]; 2]> {
    presentation(annotation)
        .curves
        .iter()
        .map(|id| {
            let curve = result
                .ir()
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == *id)
                .expect("a curve of the model");
            let Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(line)) =
                curve.geometry.solved()
            else {
                panic!("a degree-one segment: {curve:#?}");
            };
            assert_eq!(line.degree(), 1);
            let ends = line
                .control_points()
                .into_iter()
                .map(|point| {
                    let point = point.get();
                    [point.x, point.y, point.z]
                })
                .collect::<Vec<_>>();
            ends.try_into().expect("two ends")
        })
        .collect()
}

#[test]
fn centerlines_and_section_lines_draw_one_segment_for_each_point_pair() {
    for form in [20, 21, 31, 32, 33, 34, 35, 36, 37, 38] {
        let result = decode(owned_test_file(&[lines_entity(
            form,
            "00000100",
            "106,1,6,2,0,0,3,4,1,1,1,1,1,0,4,4;",
        )]));
        let [annotation] = annotations(&result) else {
            panic!("form {form}: one display: {:#?}", result.report().losses);
        };
        assert_eq!(
            drawn_segments(&result, annotation),
            [
                [[0.0, 0.0, 2.0], [3.0, 4.0, 2.0]],
                [[1.0, 0.0, 2.0], [4.0, 4.0, 2.0]]
            ]
        );
        assert_eq!(option(annotation, "iges:line_form"), Some(integer(form)));
        assert!(result.ir().geometry.edges.is_empty());
        assert!(
            result.report().losses.is_empty(),
            "{:#?}",
            result.report().losses
        );
        let validation = cadmpeg_check::validate::validate_neutral(result.ir())
            .expect("validate the neutral model");
        assert!(validation.is_ok(), "{:#?}", validation.findings);
    }
}

/// A general symbol without a note draws the two segments of its centerline,
/// and the centerline has no display of its own.
#[test]
fn a_symbol_draws_the_segments_of_its_centerline() {
    let result = decode(owned_test_file(&[
        lines_entity(20, "00010100", "106,1,4,2,0,0,3,4,1,1,5,1;"),
        OwnedTestEntity {
            entity_type: 228,
            form: 0,
            label: "SYMBOL".into(),
            status: "00000100",
            parameters: "228,0,1,1,0;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one display: {:#?}", result.report().losses);
    };
    assert_eq!(
        drawn_segments(&result, annotation),
        [
            [[0.0, 0.0, 2.0], [3.0, 4.0, 2.0]],
            [[1.0, 1.0, 2.0], [5.0, 1.0, 2.0]]
        ]
    );
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn a_witness_line_draws_no_segment_from_its_first_point() {
    let result = decode(owned_test_file(&[lines_entity(
        40,
        "00000100",
        "106,1,5,0,0,0,1,0,2,0,3,0,5,0;",
    )]));
    let [annotation] = annotations(&result) else {
        panic!("one display: {:#?}", result.report().losses);
    };
    assert_eq!(
        drawn_segments(&result, annotation),
        [
            [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
            [[3.0, 0.0, 0.0], [5.0, 0.0, 0.0]]
        ]
    );
}

#[test]
fn section_lines_that_a_drawing_lists_state_their_points_on_its_sheet() {
    let result = decode(owned_test_file(&[
        lines_entity(31, "00010100", "106,1,2,0,1,2,3,4;"),
        OwnedTestEntity {
            entity_type: 404,
            form: 0,
            label: "DRAWING".into(),
            status: "00000100",
            parameters: "404,0,1,1;".into(),
        },
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one display: {:#?}", result.report().losses);
    };
    let Some(Placement::Drawing { on, .. }) = &presentation(annotation).placement else {
        panic!("a sheet placement: {annotation:#?}");
    };
    assert_eq!(on.to_string(), "iges:model:drawing#D3");
    assert!(presentation(annotation).curves.is_empty());
    let point = |x: f64, y: f64| {
        NativeOption::Point(
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, 0.0))
                .unwrap(),
        )
    };
    assert_eq!(
        option(annotation, "iges:line_segments"),
        Some(NativeOption::List(vec![NativeOption::List(vec![
            point(1.0, 2.0),
            point(3.0, 4.0)
        ])]))
    );
    assert!(losses(&result, IgesLossCode::DrawingAnnotationsNotProjected).is_empty());
}

#[test]
fn a_dependent_line_display_that_nothing_names_is_charged() {
    let result = decode(owned_test_file(&[lines_entity(
        31,
        "00010100",
        "106,1,2,0,1,2,3,4;",
    )]));
    assert!(annotations(&result).is_empty());
    assert_eq!(
        losses(&result, IgesLossCode::DisplayDataNotProjected).len(),
        1
    );
}

#[test]
fn a_line_display_of_zero_length_segments_is_charged() {
    let result = decode(owned_test_file(&[lines_entity(
        20,
        "00000100",
        "106,1,2,0,1,2,1,2;",
    )]));
    assert!(annotations(&result).is_empty());
    assert_eq!(
        losses(&result, IgesLossCode::AnnotationGeometryNotStated).len(),
        1
    );
}

/// The centerline at D3 lies on the levels 2 and 7 of the Definition Levels
/// property at D1, the line at D5 on level 7, and the centerline at D7, which
/// the symbol at D9 draws, on level 4.
#[test]
fn the_segments_of_a_line_display_lie_on_its_levels() {
    let entity = |entity_type, form, status, parameters: &str| OwnedTestEntity {
        entity_type,
        form,
        label: "ENTITY".into(),
        status,
        parameters: parameters.into(),
    };
    let result = decode(owned_test_file_with_levels(
        &[
            entity(406, 1, "00000200", "406,2,2,7;"),
            lines_entity(20, "00000100", "106,1,4,2,0,0,3,4,1,1,5,1;"),
            entity(110, 0, "00000000", "110,0,0,0,1,0,0;"),
            lines_entity(20, "00010100", "106,1,2,0,0,0,3,4;"),
            entity(228, 0, "00000100", "228,0,1,7,0;"),
        ],
        &[(3, -1), (5, 7), (7, 4), (9, 4)],
    ));
    let layers = result
        .ir()
        .model
        .presentation_layers
        .iter()
        .map(|layer| {
            let curves = layer
                .items
                .iter()
                .map(|item| match &item.entity {
                    cadmpeg_ir::presentation::PresentationItem::Curve { curve } => curve.as_str(),
                    other => panic!("a curve: {other:#?}"),
                })
                .collect::<std::collections::BTreeSet<_>>();
            (layer.name.as_str(), curves)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        layers,
        [
            (
                "2",
                ["iges:model:curve#D3:1", "iges:model:curve#D3:2"].into()
            ),
            ("4", ["iges:model:curve#D9:7:1"].into()),
            (
                "7",
                [
                    "iges:model:curve#D3:1",
                    "iges:model:curve#D3:2",
                    "iges:model:curve#D5"
                ]
                .into()
            ),
        ]
    );
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

/// The centerline at D1 has the standard color 2, red, and the one at D3,
/// which the symbol at D5 draws, has the standard color 4, blue.
#[test]
fn the_segments_of_a_line_display_have_its_color() {
    let result = decode(owned_test_file_with_colors(
        &[
            lines_entity(20, "00000100", "106,1,2,0,0,0,3,4;"),
            lines_entity(20, "00010100", "106,1,2,0,1,0,3,4;"),
            OwnedTestEntity {
                entity_type: 228,
                form: 0,
                label: "SYMBOL".into(),
                status: "00000100",
                parameters: "228,0,1,3,0;".into(),
            },
        ],
        &[(1, 2), (3, 4)],
    ));
    let model = &result.ir().model;
    let color_of = |curve: &str| {
        let target = cadmpeg_ir::references::InstanceTarget::new(
            cadmpeg_ir::appearance::AppearanceTarget::Curve(
                cadmpeg_ir::ids::CurveId::mint(curve).unwrap(),
            ),
        );
        let binding = model
            .appearance_bindings
            .iter()
            .find(|binding| binding.target == target)
            .unwrap_or_else(|| panic!("{curve}: {:#?}", model.appearance_bindings));
        binding.appearance.clone()
    };
    let standard = |number: i64| crate::ids::appearance_standard(&Stem::number(number));
    assert_eq!(color_of("iges:model:curve#D1:1"), standard(2));
    assert_eq!(color_of("iges:model:curve#D5:3:1"), standard(4));
    assert_eq!(model.appearance_bindings.len(), 2);
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

#[test]
fn a_v5_0_general_note_one_blank_string_states_nothing() {
    use crate::test_support::test_owned::owned_test_file_with_global;
    use crate::test_support::GLOBAL_V5_0;

    let result = decode(owned_test_file_with_global(
        &[note_entity(
            0,
            "00000100",
            "212,1,1,10,2.5,1,,0,0,0,1,2,3,1H ;",
        )],
        GLOBAL_V5_0,
    ));
    assert!(
        annotations(&result).is_empty(),
        "V5.0 RP 45 single-blank General Note should project no PMI note: {:#?}",
        annotations(&result)
    );
}
