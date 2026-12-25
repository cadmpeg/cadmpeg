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
