//! Tests for the `scalars` module.

use super::super::names::object_names;
use super::super::{COMPACT_SCALAR_HEADER, NAME_MARKER, SCALAR_HEADER, VALUE_ONLY_SCALAR_HEADER};
use super::named_scalars;
use crate::records::operand_tag::NativeOperandTag;
use crate::records::FeatureInputOperandKind;

fn decoded_names(payload: &[u8]) -> Vec<crate::records::FeatureInputName> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(payload, &arena, &policy)
        .expect("test context");
    object_names(&ctx, payload, "lane").expect("compute the object names")
}

#[test]
fn named_scalar_identity_decodes_record_fields() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D1".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(SCALAR_HEADER);
    payload.extend_from_slice(&0.025f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 7, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&42u32.to_le_bytes());
    let names = decoded_names(&payload);
    assert_eq!(names.len(), 1);

    assert_eq!(
        named_scalars(&payload, "lane", &names).unwrap(),
        vec![crate::records::FeatureInputScalar {
            id: "sldprt:feature-input:scalar#lane:32".into(),
            parent: "lane".into(),
            feature_ref: None,
            ordinal: 0,
            offset: 32,
            object_id: Some(42),
            name: names[0].id.clone(),
            value: Some(cadmpeg_ir::scalar::FiniteReal::new(0.025).unwrap()),
            role: crate::records::FeatureInputScalarRole::Native,
            operands: Vec::new(),
            archive_class: None,
            archive_object_id: None,
        }]
    );
}

#[test]
fn scalar_trailer_is_relative_to_variable_length_name() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(3);
    for unit in "D10".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(SCALAR_HEADER);
    payload.extend_from_slice(&0.025f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 59, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&42u32.to_le_bytes());
    payload[trailer + 24..trailer + 29].copy_from_slice(&[0, 0, 0, 2, 0]);
    for (relative, index) in [(35usize, 7u16), (47, 9)] {
        payload[trailer + relative..trailer + relative + 2].copy_from_slice(&[0xd6, 0x80]);
        payload[trailer + relative + 2..trailer + relative + 4]
            .copy_from_slice(&index.to_le_bytes());
        payload[trailer + relative + 4..trailer + relative + 8].fill(0xff);
    }
    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(scalar.object_id, Some(42));
    assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Driving);
    assert_eq!(scalar.entity_indices(), [7, 9]);
}

#[test]
fn compact_scalar_header_ends_at_the_value() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D1".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(COMPACT_SCALAR_HEADER);
    payload.extend_from_slice(&0.0f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 51, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&115u32.to_le_bytes());
    payload[trailer + 21..trailer + 27].copy_from_slice(&[1, 0, 0, 0, 2, 0]);
    payload[trailer + 27] = 0;
    payload[trailer + 35..trailer + 37].copy_from_slice(&0x8152u16.to_le_bytes());
    payload[trailer + 37..trailer + 39].copy_from_slice(&7u16.to_le_bytes());
    payload[trailer + 39..trailer + 43].fill(0xff);
    payload[trailer + 43..trailer + 45].copy_from_slice(&0x8152u16.to_le_bytes());
    payload[trailer + 45..trailer + 47].copy_from_slice(&9u16.to_le_bytes());
    payload[trailer + 47..trailer + 51].fill(0xff);

    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(scalar.value.unwrap().get(), 0.0);
    assert_eq!(scalar.object_id, Some(115));
    assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Driving);
    assert!(scalar.entity_indices().is_empty());
    assert_eq!(
        scalar
            .operands
            .iter()
            .map(|operand| (operand.kind, operand.entity_index))
            .collect::<Vec<_>>(),
        [
            (
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                7
            ),
            (
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
                9
            ),
        ]
    );
}

#[test]
fn an_unclassified_zero_cell_is_not_assumed_to_be_an_f64() {
    // The same bytes frame either a zero f64 or a zero count after a compact
    // header. Without the parameter class neither reading is established.
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D1".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    payload.extend_from_slice(&0.0f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 24, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&132u32.to_le_bytes());

    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(scalar.value, None);
    assert_eq!(scalar.object_id, Some(132));
    assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Native);
    assert!(scalar.operands.is_empty());
}

#[test]
fn a_count_framed_cell_does_not_state_an_f64() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D2".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    payload.extend_from_slice(&1_i32.to_le_bytes());
    payload.extend_from_slice(&[0, 0, 0]);
    payload.extend_from_slice(&106_u32.to_le_bytes());
    payload.resize(payload.len() + 40, 0);
    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar")
    };
    assert_eq!(scalar.value, None);
    assert_eq!(scalar.object_id, Some(106));
}

#[test]
fn a_short_header_witness_recovers_ambiguous_reals() {
    fn real(payload: &mut Vec<u8>, name: &str, token: u16, padding: usize, value: f64, id: u32) {
        payload.extend_from_slice(&token.to_le_bytes());
        payload.extend_from_slice(NAME_MARKER);
        payload.push(u8::try_from(name.encode_utf16().count()).unwrap());
        for unit in name.encode_utf16() {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
        payload.resize(payload.len() + padding, 0);
        payload.extend_from_slice(&value.to_le_bytes());
        payload.extend_from_slice(&[0, 0, 0]);
        payload.extend_from_slice(&id.to_le_bytes());
        payload.resize(payload.len() + 40, 0);
    }

    let mut payload = Vec::new();
    real(&mut payload, "D1", 0x8042, 0, 0.4, 71);
    real(&mut payload, "D2", 0x8042, 0, 0.5, 72);
    real(&mut payload, "D3", 0x8042, 0, 0.0, 73);
    real(&mut payload, "D4", 0x8043, 0, 0.5, 74);
    real(&mut payload, "Metadata", 0x8042, 0, 0.5, 75);
    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    assert_eq!(scalars.len(), 5);
    assert_eq!(
        scalars[1].value.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.5)
    );
    assert_eq!(
        scalars[2].value.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(0.0)
    );
    assert_eq!(scalars[3].value, None);
    assert_eq!(scalars[4].value, None);

    let mut conflicting = Vec::new();
    real(&mut conflicting, "D1", 0x8042, 0, 0.4, 71);
    let relation = b"sgLinearPattCntDim";
    conflicting.extend_from_slice(&[0xff, 0xff, 1, 0]);
    conflicting.extend_from_slice(&u16::try_from(relation.len()).unwrap().to_le_bytes());
    conflicting.extend_from_slice(relation);
    conflicting.extend_from_slice(&[0; 4]);
    real(&mut conflicting, "D2", 0x8042, 0, 0.5, 72);
    let names = decoded_names(&conflicting);
    let scalars = named_scalars(&conflicting, "lane", &names).unwrap();
    assert_eq!(scalars[1].value, None);

    real(&mut payload, "D5", 0x8042, 4, 0.3, 76);
    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    assert_eq!(scalars[1].value, None);
    assert_eq!(scalars[2].value, None);
}

/// A value-only scalar named `D1` whose f64 `value` follows four zero bytes
/// after its header, with the scalar trailer `object_id` after the value, and
/// the offset of that value.
fn padded_value_only_scalar(value: f64, object_id: u32) -> (Vec<u8>, usize) {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D1".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    payload.extend_from_slice(&[0; 4]);
    let value_offset = payload.len();
    payload.extend_from_slice(&value.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 24, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&object_id.to_le_bytes());
    (payload, value_offset)
}

#[test]
fn padded_value_only_scalar_value_follows_its_four_zero_bytes() {
    for value in [0.000_76, 2.0, 0.0127] {
        let (payload, value_offset) = padded_value_only_scalar(value, 0x465);
        let names = decoded_names(&payload);
        let scalars = named_scalars(&payload, "lane", &names).unwrap();
        let [scalar] = scalars.as_slice() else {
            panic!("expected one scalar");
        };
        assert_eq!(scalar.value.unwrap().get(), value);
        assert_eq!(
            scalar.offset,
            cadmpeg_core::decode::u64_from_index(value_offset)
        );
        assert_eq!(scalar.object_id, Some(0x465));
        assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Native);
        let [name] = names.as_slice() else {
            panic!("expected one name");
        };
        assert_eq!(
            super::super::parameters::value_only_scalar_offset(
                &payload,
                name,
                super::padded_header(&payload, &names)
            ),
            Some(value_offset)
        );
    }
}

#[test]
fn eight_byte_padded_scalar_reads_the_value_and_its_own_identifier() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D3".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    payload.extend_from_slice(&[0; 8]);
    let value_offset = payload.len();
    payload.extend_from_slice(&0.00762_f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 24, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&48_u32.to_le_bytes());
    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(scalar.value.unwrap().get(), 0.00762);
    assert_eq!(
        scalar.offset,
        cadmpeg_core::decode::u64_from_index(value_offset)
    );
    assert_eq!(scalar.object_id, Some(48));
    assert_eq!(
        super::super::parameters::value_only_scalar_offset(
            &payload,
            &names[0],
            super::padded_header(&payload, &names)
        ),
        Some(value_offset)
    );
}

/// Appends a value-only scalar named `name` whose 14-byte header is
/// followed by `padding` zero bytes, the f64 `value`, and a 48-byte trailer
/// that opens with `opening`; returns the value offset.
fn push_value_only(
    payload: &mut Vec<u8>,
    name: &str,
    padding: usize,
    value: f64,
    opening: &[u8],
) -> usize {
    payload.extend_from_slice(NAME_MARKER);
    payload.push(u8::try_from(name.encode_utf16().count()).unwrap());
    for unit in name.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    payload.resize(payload.len() + padding, 0);
    let value_offset = payload.len();
    payload.extend_from_slice(&value.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 48, 0);
    payload[trailer..trailer + opening.len()].copy_from_slice(opening);
    value_offset
}

/// The opening of a trailer of the first form: three zero bytes and the
/// object identifier `id`.
fn identified(id: u32) -> Vec<u8> {
    let mut opening = vec![0, 0, 0];
    opening.extend_from_slice(&id.to_le_bytes());
    opening
}

/// The value and offset of each scalar of the lane `payload`.
fn values(payload: &[u8]) -> Vec<(f64, u64)> {
    let names = decoded_names(payload);
    named_scalars(payload, "lane", &names)
        .unwrap()
        .iter()
        .map(|scalar| (scalar.value.unwrap().get(), scalar.offset))
        .collect()
}

#[test]
fn an_eight_byte_padded_scalar_whose_trailer_opens_with_a_class_reference_holds_its_f64() {
    // A class token (`0x8134`) or a class declaration after a zero byte.
    let token = vec![0x00, 0x34, 0x81];
    let mut declaration = vec![0x00, 0xff, 0xff, 0x01, 0x00, 0x05, 0x00];
    declaration.extend_from_slice(b"sgArc");
    for opening in [token, declaration] {
        let mut payload = Vec::new();
        let value_offset = push_value_only(&mut payload, "D3", 8, 0.00762, &opening);
        assert_eq!(
            values(&payload),
            [(0.00762, cadmpeg_core::decode::u64_from_index(value_offset))]
        );
    }
}

#[test]
fn a_padded_lane_reads_a_value_whose_low_bytes_open_a_short_count_trailer() {
    // 0.0821 stores `dc 68 00` in its low bytes: after the zero padding a
    // count trailer opens four bytes after the 14-byte header. The lane's
    // other scalar establishes the padded header.
    let mut payload = Vec::new();
    let first = push_value_only(&mut payload, "D1", 8, 0.00762, &identified(48));
    let second = push_value_only(&mut payload, "D2", 8, 0.0821, &identified(49));
    assert_eq!(
        values(&payload),
        [
            (0.00762, cadmpeg_core::decode::u64_from_index(first)),
            (0.0821, cadmpeg_core::decode::u64_from_index(second)),
        ]
    );
}

#[test]
fn an_eighteen_byte_scalar_whose_low_half_is_zero_is_not_padded() {
    for value in [0.5, 1.0, 2.0] {
        let mut payload = Vec::new();
        let alone = push_value_only(&mut payload, "D1", 4, value, &identified(0x48));
        assert_eq!(
            values(&payload),
            [(value, cadmpeg_core::decode::u64_from_index(alone))],
            "{value}"
        );
        // A small identifier and a nonzero u32 at trailer +7 give the bytes
        // a padded reading; the lane's other 18-byte scalar excludes it.
        let mut payload = Vec::new();
        let witness = push_value_only(&mut payload, "D1", 4, 0.0127, &identified(0x47));
        let mut opening = identified(0x48);
        opening.extend_from_slice(&5_u32.to_le_bytes());
        let shifted = push_value_only(&mut payload, "D2", 4, value, &opening);
        assert_eq!(
            values(&payload),
            [
                (0.0127, cadmpeg_core::decode::u64_from_index(witness)),
                (value, cadmpeg_core::decode::u64_from_index(shifted)),
            ],
            "{value}"
        );
    }
}

#[test]
fn a_padded_sketch_dimension_trailer_carries_two_operand_cells() {
    let mut opening = identified(0x0f);
    opening.resize(15, 0);
    opening.extend_from_slice(&[0x01, 0, 0, 0, 0x02, 0, 0x01]);
    opening.resize(29, 0);
    opening.extend_from_slice(&[0x81, 0x80, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff]);
    opening.extend_from_slice(&[0x81, 0x80, 0x02, 0x00, 0xff, 0xff, 0xff, 0xff]);
    let mut payload = Vec::new();
    let value_offset = push_value_only(&mut payload, "D1", 8, 0.0825, &opening);
    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(
        scalar.offset,
        cadmpeg_core::decode::u64_from_index(value_offset)
    );
    assert_eq!(scalar.object_id, Some(0x0f));
    assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Native);
    let trailer = value_offset + 8;
    assert_eq!(
        scalar
            .operands
            .iter()
            .map(|operand| (operand.offset, operand.entity_index))
            .collect::<Vec<_>>(),
        [
            (cadmpeg_core::decode::u64_from_index(trailer + 29), 0),
            (cadmpeg_core::decode::u64_from_index(trailer + 37), 2),
        ]
    );
}

#[test]
fn a_padded_value_only_scalar_whose_trailer_opens_with_a_class_reference_holds_its_f64() {
    // A class token (`0x8134`) or a class declaration after a zero byte.
    let token = [0x00, 0x34, 0x81];
    let mut declaration = vec![0x00, 0xff, 0xff, 0x01, 0x00, 0x05, 0x00];
    declaration.extend_from_slice(b"sgArc");
    for opening in [token.as_slice(), declaration.as_slice()] {
        let (mut payload, value_offset) = padded_value_only_scalar(0.0127, 0x465);
        payload[value_offset + 8..value_offset + 8 + opening.len()].copy_from_slice(opening);
        let names = decoded_names(&payload);
        let scalars = named_scalars(&payload, "lane", &names).unwrap();
        let [scalar] = scalars.as_slice() else {
            panic!("expected one scalar");
        };
        assert_eq!(scalar.value.unwrap().get(), 0.0127);
        assert_eq!(
            scalar.offset,
            cadmpeg_core::decode::u64_from_index(value_offset)
        );
    }
}

#[test]
fn legacy_scalar_layout_carries_shifted_role_and_operand() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D1".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(SCALAR_HEADER);
    payload.extend_from_slice(&0.004f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 48, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&28u32.to_le_bytes());
    payload[trailer + 24..trailer + 30].copy_from_slice(&[0x0f, 0, 0, 0, 2, 0]);
    payload[trailer + 30] = 0;
    payload[trailer + 36..trailer + 38].copy_from_slice(&[0xcc, 0x80]);
    payload[trailer + 38..trailer + 40].copy_from_slice(&0u16.to_le_bytes());
    payload[trailer + 40..trailer + 44].fill(0xff);

    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Driving);
    assert_eq!(scalar.operands.len(), 1);
    assert_eq!(
        scalar.operands[0].offset,
        cadmpeg_core::decode::u64_from_index(trailer + 36)
    );
    assert_eq!(
        scalar.operands[0].kind,
        crate::records::FeatureInputOperandKind::Native(NativeOperandTag::TAG_80CC)
    );
    assert_eq!(scalar.operands[0].entity_index, 0);
}

#[test]
fn shifted_value_only_scalar_carries_standard_operand_cells() {
    let mut payload = Vec::new();
    payload.extend_from_slice(NAME_MARKER);
    payload.push(2);
    for unit in "D1".encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(VALUE_ONLY_SCALAR_HEADER);
    payload.extend_from_slice(&[0; 4]);
    let value_offset = payload.len();
    payload.extend_from_slice(&0.045f64.to_le_bytes());
    let trailer = payload.len();
    payload.resize(trailer + 35 + 2 * 12, 0);
    payload[trailer + 3..trailer + 7].copy_from_slice(&70u32.to_le_bytes());
    payload[trailer + 21..trailer + 27].copy_from_slice(&[1, 0, 0, 0, 2, 0]);
    payload[trailer + 27] = 0;
    for (relative, index) in [(35usize, 0u16), (47, 1)] {
        payload[trailer + relative..trailer + relative + 2]
            .copy_from_slice(&0x81b2u16.to_le_bytes());
        payload[trailer + relative + 2..trailer + relative + 4]
            .copy_from_slice(&index.to_le_bytes());
        payload[trailer + relative + 4..trailer + relative + 8].fill(0xff);
    }

    let names = decoded_names(&payload);
    let scalars = named_scalars(&payload, "lane", &names).unwrap();
    let [scalar] = scalars.as_slice() else {
        panic!("expected one scalar");
    };
    assert_eq!(
        scalar.offset,
        cadmpeg_core::decode::u64_from_index(value_offset)
    );
    assert_eq!(scalar.object_id, Some(70));
    assert_eq!(scalar.role, crate::records::FeatureInputScalarRole::Driving);
    assert!(scalar.entity_indices().is_empty());
    assert_eq!(
        scalar
            .operands
            .iter()
            .map(|operand| (operand.kind, operand.entity_index))
            .collect::<Vec<_>>(),
        [
            (
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_81B2),
                0
            ),
            (
                FeatureInputOperandKind::Native(NativeOperandTag::TAG_81B2),
                1
            ),
        ]
    );
}

#[test]
fn indexed_feature_names_preserve_precedence_and_ambiguity() {
    use super::FeatureObjectNames;
    use crate::records::{FeatureInputName, ObjectId};

    let mut names = (0u32..5)
        .map(|index| FeatureInputName {
            id: format!("name#{index}"),
            parent: "lane".into(),
            ordinal: index,
            offset: u64::from(index),
            object_id: ObjectId::from_value(index + 1),
            value: format!("F{index}"),
        })
        .collect::<Vec<_>>();
    names.push(names[0].clone());
    let indexed = FeatureObjectNames::new(&names);
    assert!(indexed.get(Some(1), "F1").is_none());
    assert!(indexed.get(None, "F0").is_none());
    assert_eq!(indexed.get(Some(1001), "F1").unwrap().id, "name#1");
    for index in 1u32..5 {
        let name = indexed.get(Some(index + 1), "F0").unwrap();
        assert_eq!(name.id, format!("name#{index}"));
    }
}

#[test]
fn indexed_feature_objects_match_the_linear_scans() {
    use super::{feature_object_name, FeatureObjectNames, FeatureObjectStarts};
    use crate::records::{
        Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
    };
    use std::collections::BTreeMap;

    const PAYLOAD_LEN: usize = 2_100;
    let mut state = 0x2545_f491_u64;
    let mut next = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((state >> 33) % bound).unwrap()
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; PAYLOAD_LEN].into(),
        classes: Vec::new(),
        names: (0u32..400)
            .map(|index| FeatureInputName {
                id: format!("name#{index}"),
                parent: "lane".into(),
                ordinal: index,
                offset: u64::from(next(2_000)),
                object_id: if next(4) == 0 {
                    None
                } else {
                    ObjectId::from_value(next(600))
                },
                value: format!("F{}", next(400)),
            })
            .collect(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let mut features = (0u32..300)
        .map(|index| Feature {
            id: format!("feature#{index}"),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: match next(4) {
                0 => None,
                1 => Some(FeatureSource::Reserved),
                _ => FeatureSource::from_value(next(800)),
            },
            ordinal: index,
            name: format!("F{}", next(500)),
            kind: "Feature".into(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        })
        .collect::<Vec<_>>();
    let history = |id: &str, features| FeatureHistory {
        id: id.into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    };
    let second = features.split_off(150);
    let histories = [history("first", features), history("second", second)];

    let names = FeatureObjectNames::new(&lane.names);
    let starts = FeatureObjectStarts::new(&histories, &names);
    let mut found = 0;
    for feature in histories.iter().flat_map(|history| &history.features) {
        let linear = feature_object_name(feature, &lane).map(|name| name.id.as_str());
        assert_eq!(names.of(feature).map(|name| name.id.as_str()), linear);
        found += usize::from(linear.is_some());
    }
    assert!(found > 0 && found < 300);
    let probes = (0..200).map(|_| u64::from(next(2_100))).collect::<Vec<_>>();
    for start in lane.names.iter().map(|name| name.offset).chain(probes) {
        let linear = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter_map(|feature| feature_object_name(feature, &lane))
            .filter(|candidate| candidate.offset > start)
            .map(|candidate| candidate.offset)
            .min()
            .and_then(|offset| usize::try_from(offset).ok())
            .unwrap_or(PAYLOAD_LEN);
        assert_eq!(starts.end(start, PAYLOAD_LEN), linear);
    }
}

#[test]
fn a_flat_sketch_repeated_with_each_state_takes_its_last_name() {
    use super::FeatureObjectNames;
    use crate::records::{Feature, FeatureInputName, FeatureSource, ObjectId};
    use std::collections::{BTreeMap, HashSet};

    let name = |index: u32, offset: u64, source: u32, value: &str| FeatureInputName {
        id: format!("name#{index}"),
        parent: "lane".into(),
        ordinal: index,
        offset,
        object_id: ObjectId::from_value(source),
        value: value.into(),
    };
    let feature = |id: &str, source: u32, value: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Sketch".into(),
        tree_parent: None,
        source_id: FeatureSource::try_from(source.to_string().as_str()).ok(),
        ordinal: 0,
        name: value.into(),
        kind: "Sketch".into(),
        input_class: Some("moProfileFeature_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let names = [
        name(0, 100, 7, "Bend-Lines2"),
        name(1, 900, 7, "Bend-Lines2"),
        name(2, 500, 7, "Bend-Lines2"),
        name(3, 200, 8, "Other"),
        name(4, 300, 8, "Renamed"),
        name(5, 400, 9, "Single"),
    ];
    let names = FeatureObjectNames::new(&names);
    let flat = HashSet::from(["flat", "split", "single"]);
    let repeated = feature("flat", 7, "Bend-Lines2");
    assert!(names.of(&repeated).is_none());
    assert_eq!(names.of_flat_sketch(&repeated, &flat).unwrap().offset, 900);
    assert!(names
        .of_flat_sketch(&feature("not-flat", 7, "Bend-Lines2"), &flat)
        .is_none());
    assert!(names
        .of_flat_sketch(&feature("flat", 7, "Another"), &flat)
        .is_none());
    assert!(names
        .of_flat_sketch(&feature("split", 8, "Other"), &flat)
        .is_none());
    let single = feature("single", 9, "Single");
    assert_eq!(names.of_flat_sketch(&single, &flat), names.of(&single));
}
