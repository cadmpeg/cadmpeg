// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm,
    VerticalAnchor,
};
use cadmpeg_ir::scalar::Angle;

use crate::ids::Stem;
use crate::loss::IgesLossCode;
use crate::test_support::test_cards::{
    card, directory_card, fixed_ascii_with_global, global_card_count, parameter_card,
};
use crate::test_support::test_owned::{
    owned_test_file, owned_test_file_with_global, OwnedTestEntity,
};
use crate::IgesCodec;

/// A Global record of model unit inch and model scale 1.
const INCH_GLOBAL: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,64,38,6,308,15,0H,1.0,1,2HIN,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";

/// An independent Type 212 note of form `form` with the status `status` and
/// the Parameter Data `parameters`.
fn note_entity(form: i64, status: &'static str, parameters: &str) -> OwnedTestEntity {
    OwnedTestEntity {
        entity_type: 212,
        form,
        label: "NOTE".into(),
        status,
        parameters: parameters.into(),
    }
}

/// A one-string Form 0 note: `HELLO` with box height `height`, font `font`,
/// slant `slant`, rotation 0.5, mirror `mirror`, vertical flag `vertical`,
/// and start point (1, 2, 3).
fn one_string(height: &str, font: &str, slant: &str, mirror: u8, vertical: u8) -> String {
    format!("212,1,5,10,{height},{font},{slant},0.5,{mirror},{vertical},1,2,3,5HHELLO;")
}

fn decoded(bytes: Vec<u8>) -> DecodeResult {
    IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn annotations(result: &DecodeResult) -> &[PmiAnnotation] {
    &result.ir().model.pmi
}

fn presentation(annotation: &PmiAnnotation) -> &Presentation {
    let PmiDefinition::Presentation(presentation) = &annotation.definition else {
        panic!("a presentation: {annotation:#?}");
    };
    presentation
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

/// The losses of `result` whose code is in the `annotation` family.
fn note_losses(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string().contains("annotation."))
        .map(|loss| loss.message.clone())
        .collect()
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
    let result = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "18", "1.5707963267948966", 0, 0),
    )]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.ir().model.pmi);
    };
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
    let result = decoded(owned_test_file_with_global(
        &[note_entity(
            0,
            "00000100",
            &one_string("0.5", "1", "", 0, 0),
        )],
        INCH_GLOBAL,
    ));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.ir().model.pmi);
    };
    let (plane, at, _) = plane(annotation);
    assert!((plane.affine_rows()[2][3] - 76.2).abs() < 1.0e-9);
    assert!((at[0] - 25.4).abs() < 1.0e-9 && (at[1] - 50.8).abs() < 1.0e-9);
    let style = presentation(annotation).text_style.as_ref().unwrap();
    assert!((style.height.unwrap().get() - 12.7).abs() < 1.0e-9);
    assert_eq!(style.font_family, None);
    assert_eq!(
        note_losses(&result),
        ["string 1 states no box width: its font does not give the character widths"]
    );
}

#[test]
fn a_symbol_font_string_states_no_text() {
    for font in ["0", "1001"] {
        let result = decoded(owned_test_file(&[note_entity(
            0,
            "00000100",
            &one_string("2.5", font, "", 0, 0),
        )]));
        let [annotation] = annotations(&result) else {
            panic!("one note: {:#?}", result.ir().model.pmi);
        };
        assert_eq!(presentation(annotation).text, None, "{font}");
        assert_eq!(
            messages(&result, IgesLossCode::NoteTextNotStated),
            ["string 1 states no text: its font code selects a symbol font"]
        );
    }
}

#[test]
fn a_named_or_defined_font_states_its_family() {
    let named = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "19", "", 0, 0),
    )]));
    let [annotation] = annotations(&named) else {
        panic!("one note: {:#?}", named.ir().model.pmi);
    };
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

    let font = |parameters: &str| OwnedTestEntity {
        entity_type: 310,
        form: 0,
        label: "FONT".into(),
        status: "00000200",
        parameters: parameters.into(),
    };
    let defined = decoded(owned_test_file(&[
        font("310,101,4HBASE,,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let [annotation] = annotations(&defined) else {
        panic!("one note: {:#?}", defined.report().losses);
    };
    assert_eq!(
        presentation(annotation)
            .text_style
            .as_ref()
            .unwrap()
            .font_family
            .as_deref(),
        Some("BASE")
    );
    assert_eq!(
        note_losses(&defined),
        ["string 1 states no box width: its font does not give the character widths"]
    );

    let modifying = decoded(owned_test_file(&[
        font("310,101,4HBASE,3,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    assert_eq!(
        messages(&modifying, IgesLossCode::NoteFontNotStated),
        [
            "string 1: its Type 310 font modifies the font of code 3, and the modification is \
          not stated"
        ]
    );
}

#[test]
fn slant_mirror_and_vertical_text_are_charged() {
    let result = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "1", "1.0", 1, 1),
    )]));
    assert_eq!(annotations(&result).len(), 1);
    assert_eq!(
        messages(&result, IgesLossCode::NoteSlantNotStated),
        ["string 1 is slanted at 1 radians, which is not stated"]
    );
    assert_eq!(
        messages(&result, IgesLossCode::NoteMirrorNotStated),
        ["string 1 is mirrored (flag 1), which is not stated"]
    );
    assert_eq!(
        messages(&result, IgesLossCode::NoteVerticalTextNotStated),
        ["string 1 is vertical text, which is not stated"]
    );

    let upright = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("2.5", "18", "1.5708", 0, 0),
    )]));
    assert!(
        note_losses(&upright).is_empty(),
        "{:#?}",
        upright.report().losses
    );
}

#[test]
fn a_form_that_relates_strings_states_each_string_and_charges_the_relation() {
    let result = decoded(owned_test_file(&[note_entity(
        1,
        "00000100",
        "212,2,3,6,2,1,,0,0,0,0,10,0,3HTOP,3,6,2,1,,0,0,0,0,7,0,3HLOW;",
    )]));
    let texts = annotations(&result)
        .iter()
        .map(|annotation| presentation(annotation).text.clone())
        .collect::<Vec<_>>();
    assert_eq!(texts, [Some("TOP".to_owned()), Some("LOW".to_owned())]);
    assert_eq!(
        messages(&result, IgesLossCode::NoteStringRelationNotStated),
        [
            "the relation that note form 1 gives its strings is not stated; each string is a note \
          of its own"
        ]
    );
}

/// A Type 124 at D1 with the Parameter Data `matrix` and a note at D3 whose
/// transformation it is.
fn transformed_note_file(form: &str, matrix: &[u8]) -> Vec<u8> {
    transformed_note_file_with_note(form, matrix, b"212,1,5,10,2.5,1,,0,0,0,1,2,3,5HHELLO;")
}

/// [`transformed_note_file`] with the note Parameter Data `note`.
fn transformed_note_file_with_note(form: &str, matrix: &[u8], note: &[u8]) -> Vec<u8> {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let mut bytes = fixed_ascii_with_global(global);
    bytes.truncate(bytes.len() - 81);
    bytes.extend(directory_card(
        ["124", "1", "0", "0", "0", "0", "0", "0", "00000000"],
        1,
    ));
    bytes.extend(directory_card(
        ["124", "0", "0", "1", form, "", "", "FRAME", "0"],
        2,
    ));
    bytes.extend(directory_card(
        ["212", "2", "0", "0", "0", "0", "1", "0", "00000100"],
        3,
    ));
    bytes.extend(directory_card(
        ["212", "0", "0", "1", "0", "", "", "NOTE", "0"],
        4,
    ));
    bytes.extend(parameter_card(matrix, 1, 1));
    bytes.extend(parameter_card(note, 3, 2));
    let global_cards = global_card_count(global);
    bytes.extend(card(
        format!("S0000001G{global_cards:07}D0000004P0000002").as_bytes(),
        b'T',
        1,
    ));
    bytes
}

#[test]
fn a_reflecting_transformation_states_no_placement() {
    let result = decoded(transformed_note_file("1", b"124,-1,0,0,0,0,1,0,0,0,0,1,0;"));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
    assert_eq!(presentation(annotation).placement, None);
    assert_eq!(
        messages(&result, IgesLossCode::NotePlacementNotStated),
        [
            "the note's transformation reflects, and a note presentation states no mirrored \
          placement, so its strings state no placement"
        ]
    );

    let turned = decoded(transformed_note_file("0", b"124,0,-1,0,5,1,0,0,0,0,0,1,0;"));
    let [annotation] = annotations(&turned) else {
        panic!("one note: {:#?}", turned.report().losses);
    };
    let (turned_plane, at, _) = plane(annotation);
    assert_eq!(turned_plane.affine_rows()[0][3], 5.0);
    assert_eq!(turned_plane.affine_rows()[2][3], 3.0);
    assert_eq!(at, [1.0, 2.0]);
    assert!(messages(&turned, IgesLossCode::NotePlacementNotStated).is_empty());
}

#[test]
fn the_start_depth_is_along_the_transformed_normal() {
    let result = decoded(transformed_note_file("0", b"124,1,0,0,0,0,0,-1,0,0,1,0,0;"));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    let (plane, _, _) = plane(annotation);
    let rows = plane.affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [0.0, -3.0, 0.0]);
}

#[test]
fn a_rotation_stored_to_seven_digits_states_a_rigid_text_plane() {
    let result = decoded(transformed_note_file(
        "0",
        b"124,0.8660254,-0.5,0,0,0.5,0.8660254,0,0,0,0,1,0;",
    ));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    let (plane, _, _) = plane(annotation);
    assert!(plane.is_proper_rigid());
    assert!((plane.affine_rows()[0][0] - 0.866_025_4).abs() < 1.0e-6);
}

#[test]
fn a_text_plane_that_is_not_finite_states_no_placement() {
    let result = decoded(transformed_note_file_with_note(
        "0",
        b"124,1,0,0,0,0,1,0,0,0,0,1,1.0D308;",
        b"212,1,5,10,2.5,18,,0,0,0,1,2,1.0D308,5HHELLO;",
    ));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(presentation(annotation).placement, None);
    assert_eq!(
        messages(&result, IgesLossCode::NotePlacementNotStated),
        [
            "the note's transformation gives no finite text plane, so its strings state no \
          placement"
        ]
    );
}

#[test]
fn a_zero_box_height_states_no_text_height() {
    let result = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        &one_string("0", "1", "", 0, 0),
    )]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.ir().model.pmi);
    };
    assert_eq!(presentation(annotation).text_style, None);
    assert_eq!(
        messages(&result, IgesLossCode::NoteValueUnusable),
        [
            "string 1 states no text height: its box height is not positive and finite in \
          millimetres"
        ]
    );
}

#[test]
fn a_start_point_that_is_not_finite_in_millimetres_states_the_plane_alone() {
    let result = decoded(owned_test_file_with_global(
        &[note_entity(
            0,
            "00000100",
            "212,1,5,10,0.5,18,,0,0,0,1.0D308,2,3,5HHELLO;",
        )],
        INCH_GLOBAL,
    ));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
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
    assert_eq!(
        messages(&result, IgesLossCode::NoteValueUnusable),
        ["string 1 states no start point: it is not finite in millimetres"]
    );
}

#[test]
fn a_dependent_note_or_an_empty_string_states_no_presentation() {
    let dependent = decoded(owned_test_file(&[note_entity(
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

    let empty = decoded(owned_test_file(&[note_entity(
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
fn a_blanked_note_is_not_visible() {
    let result = decoded(owned_test_file(&[note_entity(
        0,
        "01000100",
        &one_string("2.5", "1", "", 0, 0),
    )]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(annotation.visible, Some(false));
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
    assert_eq!(
        messages(&one_short, IgesLossCode::NoteNotStated),
        [
            "string 2 of the note is not stated: the entities budget left by the model cannot \
             hold it"
        ]
    );
    let none = stated(high - 2).expect("the model decodes with no note string");
    assert!(annotations(&none).is_empty());
}

#[test]
fn a_symbol_or_drafting_font_string_states_no_text() {
    for (font, reason) in [
        ("1002", "its font code selects a symbol font"),
        ("1003", "its font code selects the drafting font"),
    ] {
        let result = decoded(owned_test_file(&[note_entity(
            0,
            "00000100",
            &one_string("2.5", font, "", 0, 0),
        )]));
        assert_eq!(
            messages(&result, IgesLossCode::NoteTextNotStated),
            [format!("string 1 states no text: {reason}")]
        );
    }
}

#[test]
fn latin_1_strings_state_their_characters_and_kanji_strings_none() {
    let kanji = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,8,10,2.5,2001,,0,0,0,1,2,3,8H34413B7A;",
    )]));
    let [annotation] = annotations(&kanji) else {
        panic!("one note: {:#?}", kanji.report().losses);
    };
    assert_eq!(presentation(annotation).text, None);
    assert_eq!(
        note_losses(&kanji),
        [
            "string 1 states no text: its font code selects Kanji",
            "string 1 states no box width: its font does not give the character widths"
        ]
    );

    let latin = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,14,10,2.5,3001,,0,0,0,1,2,3,14H d.i j.`   v u;",
    )]));
    let [annotation] = annotations(&latin) else {
        panic!("one note: {:#?}", latin.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("déjà vu"));
    assert_eq!(
        note_losses(&latin),
        ["string 1 states no box width: its font does not give the character widths"]
    );

    let odd = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,3,10,2.5,3001,,0,0,0,1,2,3,3H AB;",
    )]));
    let [annotation] = annotations(&odd) else {
        panic!("one note: {:#?}", odd.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some(" AB"));
    assert_eq!(
        messages(&odd, IgesLossCode::NoteTextAssumed),
        ["string 1: its bytes are not ISO 8859-1 pairs of font code 3001, so it is read as ASCII \
          text, as for font code 1"]
    );
}

#[test]
fn a_note_of_a_decoded_owner_is_part_of_it() {
    let result = decoded(crate::test_support::test_drawing_and_trimming::dimension_forms_file());
    assert!(
        annotations(&result).is_empty(),
        "{:#?}",
        result.ir().model.pmi
    );
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn a_note_that_an_undecoded_drawing_lists_states_its_text_alone() {
    for (form, owner) in [(0, "404,0,1,1;"), (0, "404,,1,1;"), (1, "404,0,1,1;")] {
        let result = decoded(owned_test_file(&[
            note_entity(0, "00000100", &one_string("2.5", "18", "", 0, 0)),
            OwnedTestEntity {
                entity_type: 404,
                form,
                label: "DRAWING".into(),
                status: "00000100",
                parameters: owner.into(),
            },
        ]));
        let [annotation] = annotations(&result) else {
            panic!("{owner}: one note: {:#?}", result.report().losses);
        };
        assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
        assert_eq!(presentation(annotation).placement, None);
        assert_eq!(
            messages(&result, IgesLossCode::NoteOwnerNotStated),
            [
                "the note is part of D3, which is not decoded, and lies in drawing space, so its \
              strings state no placement"
            ],
            "{owner}"
        );
    }
}

#[test]
fn a_note_of_an_undecoded_flag_note_keeps_its_model_placement() {
    let result = decoded(owned_test_file(&[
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
    assert_eq!(
        messages(&result, IgesLossCode::NoteOwnerNotStated),
        ["the note is part of D3, which is not decoded, so its strings are stated on their own"]
    );
}

#[test]
fn a_drawing_view_count_that_does_not_read_lists_no_note() {
    let result = decoded(owned_test_file(&[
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
    assert!(messages(&result, IgesLossCode::NoteOwnerNotStated).is_empty());
}

#[test]
fn an_entity_of_a_form_no_pass_admits_owns_no_note() {
    let result = decoded(owned_test_file(&[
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
    let result = decoded(owned_test_file(&[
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
    assert_eq!(
        messages(&result, IgesLossCode::NoteTextAssumed),
        ["string 1: its Type 310 font is not decoded, so its text is read as ASCII and states no \
          font family"]
    );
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
    let direct = decoded(owned_test_file(&[
        font("310,101,4HSYMB,1001,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", "212,1,1,10,2.5,-1,,0,0,0,1,2,3,1Hn;"),
    ]));
    let [annotation] = annotations(&direct) else {
        panic!("one note: {:#?}", direct.report().losses);
    };
    assert_eq!(presentation(annotation).text, None);
    assert_eq!(
        messages(&direct, IgesLossCode::NoteTextNotStated),
        ["string 1 states no text: its font code selects a symbol font"]
    );

    let chained = decoded(owned_test_file(&[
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
        messages(&chained, IgesLossCode::NoteFontNotStated),
        [
            "string 1: its Type 310 font modifies the font of code 1001, and the modification is \
          not stated"
        ]
    );
}

#[test]
fn a_kanji_null_string_states_nothing() {
    let null = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,1,10,2.5,2001,,0,0,0,1,2,3,1H ;",
    )]));
    assert!(annotations(&null).is_empty(), "{:#?}", null.report().losses);
}

#[test]
fn note_properties_state_a_name_and_charge_the_rest() {
    let property = |form: i64, parameters: &str| OwnedTestEntity {
        entity_type: 406,
        form,
        label: "PROPERTY".into(),
        status: "00010000",
        parameters: parameters.into(),
    };
    let result = decoded(owned_test_file(&[
        note_entity(
            0,
            "00000100",
            "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,4,3,5,7,9;",
        ),
        property(15, "406,1,6HLABEL1;"),
        property(34, "406,4,1,1,1,5;"),
        property(35, "406,4,1,1,1,5;"),
        property(18, "406,1,0.2;"),
    ]));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(annotation.name.as_deref(), Some("LABEL1"));
    assert_eq!(
        messages(&result, IgesLossCode::NotePropertyNotStated),
        [
            "the note's underscore property D5 (Type 406 Form 34) is not stated",
            "the note's overscore property D7 (Type 406 Form 35) is not stated",
            "the note's intercharacter spacing property D9 (Type 406 Form 18) is not stated"
        ]
    );

    let names = decoded(owned_test_file(&[
        note_entity(
            0,
            "00000100",
            "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,3,3,5,7;",
        ),
        property(15, "406,1,6HLABEL1;"),
        property(15, "406,1,6HLABEL2;"),
        property(15, "406,2,6HLABEL3;"),
    ]));
    let [annotation] = annotations(&names) else {
        panic!("one note: {:#?}", names.report().losses);
    };
    assert_eq!(annotation.name, None);
    assert_eq!(
        messages(&names, IgesLossCode::NotePropertyNotStated),
        [
            "the note's name property D7 does not read",
            "the note's Type 406 Form 15 names do not state one name"
        ]
    );

    let unread = decoded(owned_test_file(&[note_entity(
        0,
        "00000100",
        "212,1,5,10,2.5,18,,0,0,0,1,2,3,5HHELLO,0,1,9;",
    )]));
    assert_eq!(
        messages(&unread, IgesLossCode::NotePropertyNotStated),
        [
            "the property pointers of the note do not read, so its name and properties are not \
          stated"
        ]
    );
}

#[test]
fn a_start_depth_that_is_not_finite_states_no_placement() {
    let result = decoded(owned_test_file_with_global(
        &[note_entity(
            0,
            "00000100",
            "212,1,5,10,0.5,18,,0,0,0,1,2,1.0D308,5HHELLO;",
        )],
        INCH_GLOBAL,
    ));
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    assert_eq!(presentation(annotation).placement, None);
    assert_eq!(
        messages(&result, IgesLossCode::NoteValueUnusable),
        ["string 1 states no placement: its start depth is not finite in millimetres"]
    );
}

/// A file of the entities `entities`, each its two Directory cards and its
/// Parameter Data, at D1, D3, and so on.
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
    let result = decoded(card_file(&[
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
    let [annotation] = annotations(&result) else {
        panic!("one note: {:#?}", result.report().losses);
    };
    let (plane, at, _) = plane(annotation);
    let rows = plane.affine_rows();
    assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [10.0, 0.0, 3.0]);
    assert_eq!(at, [1.0, 2.0]);
}

#[test]
fn a_note_whose_undecoded_owner_a_drawing_lists_lies_in_drawing_space() {
    let result = decoded(card_file(&[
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
    assert_eq!(presentation(annotation).placement, None);
    assert_eq!(
        messages(&result, IgesLossCode::NoteOwnerNotStated),
        [
            "the note is part of D5, which is not decoded, and lies in drawing space, so its \
          strings state no placement"
        ]
    );
    assert!(messages(&result, IgesLossCode::NotePlacementNotStated).is_empty());
}

#[test]
fn a_note_that_a_decoded_drawing_lists_is_part_of_it_whatever_else_names_it() {
    let result = decoded(owned_test_file(&[
        note_entity(0, "00010100", &one_string("2.5", "18", "", 0, 0)),
        OwnedTestEntity {
            entity_type: 208,
            form: 0,
            label: "FLAG".into(),
            status: "00000100",
            parameters: "208,0,0,0,0,1;".into(),
        },
        OwnedTestEntity {
            entity_type: 404,
            form: 0,
            label: "DRAWING".into(),
            status: "00000100",
            parameters: "404,0,1,1;".into(),
        },
    ]));
    assert!(
        annotations(&result).is_empty(),
        "{:#?}",
        result.ir().model.pmi
    );
    assert!(
        note_losses(&result).is_empty(),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn a_note_with_no_stated_string_charges_nothing() {
    let result = decoded(owned_test_file(&[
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
    let unmodified = decoded(owned_test_file(&[
        font("310,101,4HMINE,0,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-1", "", 0, 0)),
    ]));
    let [annotation] = annotations(&unmodified) else {
        panic!("one note: {:#?}", unmodified.report().losses);
    };
    assert_eq!(presentation(annotation).text.as_deref(), Some("HELLO"));
    assert!(messages(&unmodified, IgesLossCode::NoteFontNotStated).is_empty());

    let complete = decoded(owned_test_file(&[
        font("310,101,4HBASE,,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        font("310,102,4HMINE,-1,10,2,65,8,0,3,,0,0,0,4,10,0,8,0,66,8,0,0;"),
        note_entity(0, "00000100", &one_string("2.5", "-3", "", 0, 0)),
    ]));
    assert_eq!(
        messages(&complete, IgesLossCode::NoteFontNotStated),
        [
            "string 1: its Type 310 font modifies the Type 310 font D1, and the modification is \
          not stated"
        ]
    );

    let looping = decoded(owned_test_file(&[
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
        [
            "string 1: its Type 310 font is not decoded, so its text is read as ASCII and states \
             no font family",
            "string 1 states no box width: its font does not give the character widths"
        ]
    );
}

#[test]
fn an_empty_property_group_reads_as_no_properties() {
    let result = decoded(owned_test_file(&[note_entity(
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
