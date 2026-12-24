// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A wide discriminator-6 owned dimension parameter with the given wide
/// expression trailer.
fn wide_owned(trailer: [u8; 11]) -> Vec<u8> {
    let mut frame = owned_dimension_record();
    widen_discriminator(&mut frame, 6);
    let expression_end = 50 + 4 + 2 * "40.00 mm".len();
    frame.splice(expression_end..expression_end + 9, trailer);
    frame
}

/// A wide discriminator-6 document parameter with the given wide expression
/// trailer.
fn wide_document(trailer: [u8; 11]) -> Vec<u8> {
    let mut frame = parameter_record(None, "12 mm", "User Parameter", Some("mm"), "uf", 1.2);
    widen_discriminator(&mut frame, 6);
    let expression_end = 40 + 4 + 2 * "12 mm".len();
    frame.splice(expression_end..expression_end + 9, trailer);
    frame
}

#[test]
fn wide_expression_trailer_states_the_driven_and_favorite_flags() {
    let read = |trailer: [u8; 11]| {
        parse_design_parameter_record(&wide_owned(trailer)).map(|parameter| {
            let flags = parameter.flags();
            (flags.driven, flags.favorite, parameter.driving())
        })
    };
    assert_eq!(read([0; 11]), Some((false, false, None)));
    assert_eq!(
        read([0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]),
        Some((true, false, Some(false)))
    );
    assert_eq!(
        read([0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0]),
        Some((false, true, None))
    );
    assert_eq!(
        read([0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0]),
        Some((true, true, Some(false)))
    );
    // Reserved bytes, other flag values, and an owned parameter with the
    // document flag match no grammar.
    for refused in [
        [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
    ] {
        assert_eq!(read(refused), None, "{refused:?}");
    }
}

#[test]
fn the_first_flag_of_the_wide_trailer_stays_uninterpreted() {
    for (trailer, uninterpreted, detached) in [
        ([0; 11], false, false),
        ([0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0], false, false),
        ([0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0], true, false),
        ([0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0], false, true),
    ] {
        let parsed = super::super::parse_design_parameter(&wide_owned(trailer))
            .expect("no decode error")
            .expect("wide owned parameter");
        assert_eq!(
            parsed.trailer_flags.uninterpreted, uninterpreted,
            "{trailer:?}"
        );
        assert_eq!(parsed.trailer_flags.detached, detached, "{trailer:?}");
        assert!(!parsed.trailer_flags.assumed_driven, "{trailer:?}");
        assert_eq!(parsed.flags.driven, trailer[6] == 1, "{trailer:?}");
        assert_eq!(parsed.flags.favorite, trailer[8] == 1, "{trailer:?}");
    }
}

#[test]
fn a_wide_parameter_without_the_document_flag_can_have_the_null_owner() {
    for (trailer, kind) in [
        ([0; 11], DesignParameterKind::Feature),
        (
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0],
            DesignParameterKind::Feature,
        ),
        ([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1], DesignParameterKind::User),
    ] {
        let parameter = parse_design_parameter_record(&wide_document(trailer))
            .unwrap_or_else(|| panic!("null-owner parameter, {trailer:?}"));
        assert_eq!(parameter.owner_record_index(), None, "{trailer:?}");
        assert_eq!(parameter.kind(), kind, "{trailer:?}");
        assert_eq!(parameter.name(), "uf", "{trailer:?}");
    }
}

/// A wide owned dimension parameter with family discriminator `discriminator`
/// and the given expression trailer bytes.
fn wide_owned_with(discriminator: u64, trailer: &[u8]) -> Vec<u8> {
    let mut frame = owned_dimension_record();
    widen_discriminator(&mut frame, discriminator);
    let expression_end = 50 + 4 + 2 * "40.00 mm".len();
    frame.splice(expression_end..expression_end + 9, trailer.iter().copied());
    frame
}

/// A wide frame with discriminator 2 stores the eleven-byte wide trailer, and
/// its nine-byte reading keeps its meaning. Discriminators 1 and 3 store no
/// wide trailer.
#[test]
fn wide_frame_with_discriminator_2_reads_the_wide_trailer() {
    let read = |discriminator: u64, trailer: &[u8]| {
        parse_design_parameter_record(&wide_owned_with(discriminator, trailer)).map(|parameter| {
            let flags = parameter.flags();
            (
                parameter.family_discriminator().map(|d| d.value.code()),
                parameter.source_kind().as_str().to_owned(),
                parameter.owner_record_index(),
                flags.driven,
                flags.favorite,
            )
        })
    };
    let expected = |driven, favorite| {
        Some((
            Some(2),
            "Linear Dimension-2".to_owned(),
            Some(0xee),
            driven,
            favorite,
        ))
    };
    assert_eq!(read(2, &[0; 11]), expected(false, false));
    assert_eq!(
        read(2, &[0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0]),
        expected(true, true)
    );
    assert_eq!(read(2, &[0; 9]), expected(false, false));
    // Reserved bytes and the document flag of an owned parameter match no
    // grammar.
    for refused in [
        [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0],
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
    ] {
        assert_eq!(read(2, &refused), None, "{refused:?}");
    }
    for discriminator in [1, 3] {
        assert_eq!(read(discriminator, &[0; 11]), None, "{discriminator}");
    }
}

#[test]
fn wide_document_trailer_states_the_favorite_flag() {
    let parameter =
        parse_design_parameter_record(&wide_document([0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1]))
            .expect("favorite document parameter");
    assert_eq!(parameter.kind(), DesignParameterKind::User);
    assert!(parameter.flags().favorite);
    assert_eq!(parameter.driving(), None);
    let plain = parse_design_parameter_record(&wide_document([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]))
        .expect("document parameter");
    assert!(!plain.flags().favorite);
    // A document parameter has driven flag 0.
    assert!(
        parse_design_parameter_record(&wide_document([0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1])).is_none()
    );
}

#[test]
fn compact_owned_trailer_reads_the_third_and_fourth_flags() {
    let expression = "1.8150388199 mm";
    let read = |trailer: [u8; 5]| {
        let mut frame = compact_owned_parameter_record(
            0x454,
            0x0f,
            expression,
            "Linear Dimension-2",
            Some("mm"),
            "d15",
            0.181_503_881_99,
        );
        let expression_end = 41 + 4 + 2 * expression.len();
        frame[expression_end..expression_end + 5].copy_from_slice(&trailer);
        parse_design_parameter_record(&frame)
    };
    for trailer in [[0, 0, 1, 0, 0], [0, 0, 0, 1, 0], [0, 0, 1, 1, 0]] {
        let parameter = read(trailer).expect("compact owned parameter");
        assert_eq!(parameter.owner_record_index(), Some(0x454), "{trailer:?}");
        assert_eq!(parameter.expression(), expression);
        assert_eq!(parameter.source_kind(), "Linear Dimension-2");
        assert_eq!(parameter.name(), "d15");
        assert!(!parameter.flags().driven);
        assert!(!parameter.flags().favorite);
    }
    let driven = read([0, 1, 1, 1, 0]).expect("driven compact owned parameter");
    assert!(driven.flags().driven);
    assert!(!driven.flags().favorite);
    assert!(read([0, 0, 1, 1, 1]).is_none());
}

#[test]
fn compact_owned_trailer_states_the_driven_flag() {
    let read = |trailer: [u8; 5]| {
        let mut frame = compact_owned_parameter_record(
            0x454,
            0x0f,
            "1.8150388199 mm",
            "Linear Dimension-2",
            Some("mm"),
            "d15",
            0.181_503_881_99,
        );
        let expression_end = 41 + 4 + 2 * "1.8150388199 mm".len();
        frame[expression_end..expression_end + 5].copy_from_slice(&trailer);
        parse_design_parameter_record(&frame)
    };
    let driven = read([0, 1, 0, 0, 0]).expect("driven compact parameter");
    assert!(driven.flags().driven);
    assert_eq!(driven.driving(), Some(false));
    let driving = read([0; 5]).expect("driving compact parameter");
    assert!(!driving.flags().driven);
    assert_eq!(driving.driving(), None);
    let opaque = read([1, 0, 0, 0, 0]).expect("compact parameter with the opaque flag");
    assert!(!opaque.flags().driven);
    assert_eq!(opaque.source_kind(), "Linear Dimension-2");
    assert_eq!(opaque.owner_record_index(), Some(0x454));
    let both = read([1, 1, 0, 0, 0]).expect("driven compact parameter with the opaque flag");
    assert!(both.flags().driven);
    for refused in [
        [2, 0, 0, 0, 0],
        [0, 2, 0, 0, 0],
        [0, 0, 2, 0, 0],
        [0, 0, 0, 2, 0],
        [0, 0, 0, 0, 1],
    ] {
        assert!(read(refused).is_none(), "{refused:?}");
    }
}

#[test]
fn compact_owned_opaque_flag_frame_with_source_ordinal_three_keeps_its_owner() {
    let mut frame =
        compact_owned_parameter_record(0x454, 3, "1", "TangencyWeight", None, "d15", 1.0);
    frame[41 + 4 + 2] = 1;
    let parameter = parse_design_parameter_record(&frame).expect("compact owned parameter");
    assert_eq!(parameter.source_ordinal, 3);
    assert_eq!(parameter.owner_record_index(), Some(0x454));
    assert_eq!(parameter.expression(), "1");
    assert_eq!(parameter.source_kind(), "TangencyWeight");
    assert!(!parameter.flags().driven);
    assert!(parameter.comment().is_none());
}

/// A wide discriminator-6 text parameter with the given trailer and text value.
fn wide_text(owner: Option<u32>, trailer: [u8; 11], text: &str) -> Vec<u8> {
    let kind = if owner.is_some() {
        "Text1-Text"
    } else {
        "User Parameter"
    };
    let mut frame = parameter_record(owner, "'AB'", kind, Some("Text"), "tp", 0.0);
    widen_discriminator(&mut frame, 6);
    let expression_end = if owner.is_some() { 50 } else { 40 } + 4 + 2 * "'AB'".len();
    frame.splice(expression_end..expression_end + 9, trailer);
    let text_at = expression_end + 11 + 4 + 2 * kind.len();
    let mut field = Vec::new();
    lp_utf16(&mut field, text);
    frame.splice(text_at..text_at + 4, field);
    frame
}

#[test]
fn text_flag_admits_the_text_value_after_the_source_kind() {
    let document = [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    for text in ["AB", "", "Hello world 123"] {
        let parameter =
            parse_design_parameter_record(&wide_text(None, document, text)).expect("text");
        assert_eq!(parameter.kind(), DesignParameterKind::User);
        assert_eq!(parameter.text_value(), Some(text));
        assert_eq!(
            parameter.unit().map(|unit| unit.value.as_str()),
            Some("Text")
        );
        assert_eq!(parameter.name(), "tp");
    }
    let owned = parse_design_parameter_record(&wide_text(
        Some(0xf6),
        [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        "AB",
    ))
    .expect("owned text parameter");
    assert_eq!(owned.text_value(), Some("AB"));
    assert_eq!(owned.source_kind(), "Text1-Text");

    // Without the text flag, the field after the source kind is empty.
    let numeric = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    assert_eq!(
        parse_design_parameter_record(&wide_text(None, numeric, ""))
            .expect("numeric parameter")
            .text_value(),
        None
    );
    assert!(parse_design_parameter_record(&wide_text(None, numeric, "AB")).is_none());
    assert!(parse_design_parameter_record(&wide_text(
        None,
        [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        "AB"
    ))
    .is_none());
}

/// An eleven-byte discriminated parameter whose expression `1` is followed by
/// `trailer`.
fn discriminated(owner: Option<u32>, kind: &str, trailer: &[u8]) -> Vec<u8> {
    let mut frame = parameter_record(owner, "1", kind, None, "d4", 1.0);
    let expression_end = if owner.is_some() { 46 } else { 36 } + 4 + 2;
    frame.splice(expression_end..expression_end + 9, trailer.iter().copied());
    frame
}

#[test]
fn discriminated_frame_reads_the_nine_byte_and_the_ten_byte_trailer() {
    for trailer in [&[0; 9][..], &[0; 10][..]] {
        let owned = parse_design_parameter_record(&discriminated(
            Some(0x31),
            "Linear Dimension-2",
            trailer,
        ))
        .expect("owned parameter");
        assert_eq!(owned.owner_record_index(), Some(0x31));
        assert_eq!(owned.source_kind(), "Linear Dimension-2");
        assert_eq!(owned.text_value(), None);

        let mut document_trailer = trailer.to_vec();
        *document_trailer.last_mut().unwrap() = 1;
        let document = parse_design_parameter_record(&discriminated(
            None,
            "User Parameter",
            &document_trailer,
        ))
        .expect("document parameter");
        assert_eq!(document.kind(), DesignParameterKind::User);
    }
}

#[test]
fn ten_byte_trailer_keeps_a_parameter_with_a_set_flag_byte() {
    let tangency = parse_design_parameter_record(&discriminated(
        Some(0x5d),
        "TangencyWeight",
        &[0, 0, 0, 0, 0, 1, 0, 0, 0, 0],
    ))
    .expect("ten-byte trailer with its first flag byte set");
    assert_eq!(tangency.owner_record_index(), Some(0x5d));
    assert_eq!(tangency.source_kind(), "TangencyWeight");
    assert_eq!(tangency.driving(), None);

    let null_owner = parse_design_parameter_record(&discriminated(
        None,
        "Angular Dimension-2",
        &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0],
    ))
    .expect("ten-byte trailer with its fourth flag byte set");
    assert_eq!(null_owner.owner_record_index(), None);
    assert_eq!(null_owner.source_kind(), "Angular Dimension-2");

    let nine_byte = parse_design_parameter_record(&discriminated(
        Some(0x5d),
        "TangencyWeight",
        &[0, 0, 0, 0, 1, 0, 0, 0, 0],
    ))
    .expect("nine-byte trailer with its first flag byte set");
    assert_eq!(nine_byte.source_kind(), "TangencyWeight");

    for refused in [
        &[0, 0, 0, 0, 0, 2, 0, 0, 0, 0][..],
        &[0, 0, 1, 0, 0, 0, 0, 0, 0, 0][..],
        &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0][..],
        &[0, 0, 0, 0, 2, 0, 0, 0, 0][..],
    ] {
        assert!(
            parse_design_parameter_record(&discriminated(Some(0x5d), "TangencyWeight", refused))
                .is_none(),
            "{refused:?}"
        );
    }
}

#[test]
fn second_flag_byte_of_the_nine_and_ten_byte_trailers_is_the_driven_flag() {
    for trailer in [
        &[0, 0, 0, 0, 0, 1, 0, 0, 0][..],
        &[0, 0, 0, 0, 0, 0, 1, 0, 0, 0][..],
    ] {
        let driven = parse_design_parameter_record(&discriminated(
            Some(0x31),
            "Linear Dimension-2",
            trailer,
        ))
        .unwrap_or_else(|| panic!("driven dimension parameter, {trailer:?}"));
        assert!(driven.flags().driven, "{trailer:?}");
        assert_eq!(driven.driving(), Some(false), "{trailer:?}");
    }
    // A document parameter has driven flag 0, so the byte is not its
    // driven flag.
    let document = parse_design_parameter_record(&discriminated(
        None,
        "User Parameter",
        &[0, 0, 0, 0, 0, 0, 1, 0, 0, 1],
    ))
    .expect("document parameter");
    assert_eq!(document.kind(), DesignParameterKind::User);
    assert!(!document.flags().driven);
}

#[test]
fn ten_byte_text_flag_admits_the_text_value_after_the_source_kind() {
    let text_parameter = |trailer: [u8; 10], text: &str| {
        let kind = "Text1-Text";
        let mut frame = parameter_record(Some(0xf6), "'AB'", kind, Some("Text"), "tp", 0.0);
        let expression_end = 46 + 4 + 2 * "'AB'".len();
        frame.splice(expression_end..expression_end + 9, trailer);
        let text_at = expression_end + 10 + 4 + 2 * kind.len();
        let mut field = Vec::new();
        lp_utf16(&mut field, text);
        frame.splice(text_at..text_at + 4, field);
        parse_design_parameter_record(&frame)
    };
    let text =
        text_parameter([1, 0, 0, 0, 0, 0, 0, 0, 0, 0], "B6 Probe").expect("owned text parameter");
    assert_eq!(text.text_value(), Some("B6 Probe"));
    assert_eq!(text.source_kind(), "Text1-Text");
    assert_eq!(text.unit().map(|unit| unit.value.as_str()), Some("Text"));
    assert!(text_parameter([0; 10], "B6 Probe").is_none());
}

#[test]
fn localized_document_source_kind_matches_the_document_flag() {
    let parameter = parse_design_parameter_record(&discriminated(
        None,
        "Parâmetro do usuário",
        &[0, 0, 0, 0, 0, 0, 0, 0, 1],
    ))
    .expect("Portuguese document parameter");
    assert_eq!(parameter.kind(), DesignParameterKind::User);
    assert_eq!(parameter.source_kind(), "Parâmetro do usuário");
}

#[test]
fn document_flag_selects_a_document_parameter_whatever_its_source_kind() {
    for trailer in [
        &[0, 0, 0, 0, 0, 0, 0, 0, 1][..],
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1][..],
    ] {
        let parameter =
            parse_design_parameter_record(&discriminated(None, "Benutzerparameter", trailer))
                .unwrap_or_else(|| panic!("German document parameter, {trailer:?}"));
        assert_eq!(parameter.kind(), DesignParameterKind::User);
        assert_eq!(parameter.source_kind(), "Benutzerparameter");
        assert_eq!(parameter.owner_record_index(), None);
        assert_eq!(parameter.name(), "d4");

        // Without the document flag, a document source kind names an owned
        // parameter.
        let mut unflagged = trailer.to_vec();
        *unflagged.last_mut().unwrap() = 0;
        let owned =
            parse_design_parameter_record(&discriminated(Some(0x31), "User Parameter", &unflagged))
                .unwrap_or_else(|| panic!("owned parameter, {unflagged:?}"));
        assert_ne!(owned.kind(), DesignParameterKind::User);
        assert_eq!(owned.owner_record_index(), Some(0x31));

        // An owner with the document flag matches no grammar.
        assert!(parse_design_parameter_record(&discriminated(
            Some(0x31),
            "Benutzerparameter",
            trailer
        ))
        .is_none());
    }
}

/// Each trailer form that has the fourth flag byte, with that byte set.
fn fourth_flag_frames(owner: Option<u32>, kind: &str) -> Vec<Vec<u8>> {
    let mut wide = parameter_record(owner, "1", kind, None, "d4", 1.0);
    widen_discriminator(&mut wide, 6);
    let expression_end = if owner.is_some() { 50 } else { 40 } + 4 + 2;
    wide.splice(
        expression_end..expression_end + 9,
        [0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0],
    );
    let mut frames = vec![
        discriminated(owner, kind, &[0, 0, 0, 0, 0, 0, 0, 1, 0]),
        discriminated(owner, kind, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0]),
        wide,
    ];
    if let Some(owner) = owner {
        let mut compact = compact_owned_parameter_record(owner, 3, "1", kind, None, "d4", 1.0);
        compact[41 + 4 + 2 + 3] = 1;
        frames.push(compact);
    }
    frames
}

/// The fourth flag states that no record holds the parameter. It has that
/// meaning only where the owner is null or the type table has no such record.
#[test]
fn the_fourth_flag_states_a_parameter_that_no_record_holds() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let kind = "Angular Dimension-2";
    // The type table registers record 19 only.
    for (owner, detached) in [(None, true), (Some(0x5d), true), (Some(19), false)] {
        for bulk in fourth_flag_frames(owner, kind) {
            let archive = design_stream_archive(stream, &bulk, &parameter_type_metadata());
            let decoded = with_scan(&archive, decode_parameters).unwrap();
            let [parameter] = decoded.parameters.as_slice() else {
                panic!(
                    "one parameter of owner {owner:?}: {:?}",
                    decoded.unparsed.len()
                );
            };
            assert_eq!(parameter.owner_record_index(), owner);
            assert_eq!(parameter.flags().detached, detached, "{owner:?}");
            assert_eq!(decoded.trailer_flags.is_empty(), detached, "{owner:?}");
            assert!(decoded.null_owners.is_empty(), "{owner:?}");
        }
    }
    let document = discriminated(None, "User Parameter", &[0, 0, 0, 0, 0, 0, 0, 0, 1, 1]);
    let archive = design_stream_archive(stream, &document, &parameter_type_metadata());
    let decoded = with_scan(&archive, decode_parameters).unwrap();
    assert!(!decoded.parameters[0].flags().detached);
    assert_eq!(decoded.trailer_flags.len(), 1);
}
