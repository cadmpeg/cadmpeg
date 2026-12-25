// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::serde_erase::json;

/// The LP-UTF16 field of `text`.
fn text_field(text: &str) -> Vec<u8> {
    let mut field = Vec::new();
    lp_utf16(&mut field, text);
    field
}

/// An eleven-byte discriminator-6 document parameter with the given comment
/// and the ten-byte expression trailer.
fn eleven_byte_document(comment: &str) -> Vec<u8> {
    let mut frame = parameter_record(None, "37 mm", "User Parameter", Some("mm"), "w", 3.7);
    frame[22..30].copy_from_slice(&6u64.to_le_bytes());
    let expression_end = 36 + 4 + 2 * "37 mm".len();
    frame.insert(expression_end, 0);
    frame.splice(27..31, text_field(comment));
    frame
}

#[test]
fn eleven_byte_parameter_comment_moves_the_later_fields() {
    let parameter =
        parse_design_parameter_record(&eleven_byte_document("note")).expect("commented");
    assert_eq!(parameter.kind(), DesignParameterKind::User);
    assert_eq!(parameter.comment(), Some("note"));
    assert_eq!(parameter.source_ordinal, 9);
    assert_eq!(parameter.owner_record_index(), None);
    assert_eq!(parameter.expression(), "37 mm");
    assert_eq!(parameter.name(), "w");
    assert_eq!(
        parameter
            .family_discriminator()
            .map(|field| (field.value.code(), field.offset)),
        Some((6, 22))
    );
    assert_eq!(json::to_value(&parameter).unwrap()["comment_offset"], 31);
    assert_eq!(parameter.expression_offset(), 48);

    let plain = parse_design_parameter_record(&eleven_byte_document("")).expect("no comment");
    assert_eq!(plain.comment(), None);
    assert_eq!(plain.expression_offset(), 40);
}

fn comment_discriminated(owner: Option<u32>, comment: &str, trailer: [u8; 5]) -> Vec<u8> {
    let mut frame = Vec::new();
    frame.extend_from_slice(&3u32.to_le_bytes());
    frame.extend_from_slice(b"328");
    frame.extend_from_slice(&42u32.to_le_bytes());
    frame.extend_from_slice(&[0; 11]);
    frame.extend_from_slice(&6u32.to_le_bytes());
    lp_utf16(&mut frame, comment);
    frame.extend_from_slice(&3u32.to_le_bytes());
    if let Some(owner) = owner {
        frame.push(1);
        frame.extend_from_slice(&owner.to_le_bytes());
        frame.extend_from_slice(&[0; 6]);
    } else {
        frame.push(0);
    }
    lp_utf16(&mut frame, "40 mm");
    frame.extend_from_slice(&trailer);
    lp_utf16(
        &mut frame,
        if owner.is_some() {
            "Linear Dimension-2"
        } else {
            "Benutzerparameter"
        },
    );
    lp_utf16(&mut frame, "mm");
    lp_utf16(&mut frame, "d1");
    frame.extend_from_slice(&4.0f64.to_le_bytes());
    frame.extend_from_slice(&[0, 1, 19, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    frame
}

#[test]
fn comment_discriminated_document_parameter_keeps_comment_and_flag() {
    let frame = comment_discriminated(None, "note", [0, 0, 1, 0, 1]);
    let parameter = parse_design_parameter_record(&frame).expect("document parameter");
    assert_eq!(parameter.kind(), DesignParameterKind::User);
    assert_eq!(parameter.source_kind_str(), "Benutzerparameter");
    assert_eq!(parameter.owner_record_index(), None);
    assert_eq!(parameter.comment(), Some("note"));
    assert!(!parameter.flags().driven);
    assert!(parameter.flags().favorite);
    let wire = json::to_value(&parameter).unwrap();
    assert_eq!(wire["comment_offset"], 30);
    let round_trip: crate::records::parameters::DesignParameter = json::from_value(wire).unwrap();
    assert_eq!(round_trip.kind(), DesignParameterKind::User);
    assert_eq!(round_trip.comment(), Some("note"));
}

#[test]
fn comment_discriminated_document_parameter_rejects_driven_flag() {
    let frame = comment_discriminated(None, "note", [1, 0, 1, 0, 1]);
    assert!(parse_design_parameter_record(&frame).is_none());
}
