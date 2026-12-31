// SPDX-License-Identifier: Apache-2.0
//! Control and owner-chart invariants for parameter-space records.

use crate::families::b2::records::b2_owner_charts_from_records;
use crate::families::b2::records::b2_parameter_points;
use crate::test_support::test_b2::{b2_compact_parameter_operand_stream, b2_owner_chart_stream};

#[test]
fn parameter_points_abstain_on_truncation_extra_words_and_centered_empty_domain() {
    let valid = b2_compact_parameter_operand_stream();
    let first_end = b2_parameter_points(&valid)[0].end;
    let first = &valid[..first_end];
    for length in 0..first.len() {
        assert!(b2_parameter_points(&first[..length]).is_empty());
    }
    let mut extra = first.to_vec();
    extra[3] += 8;
    extra.extend_from_slice(&0.0f64.to_le_bytes());
    assert!(b2_parameter_points(&extra).is_empty());
    for control in [0x08, 0x48, 0x88] {
        for t0 in [0.0f64, 1.0] {
            let count = if control == 0x08 { 5 } else { 3 };
            let mut bytes = vec![0xb2, 0x03, 0x18, 2 + 8 * count, 5, 5, control];
            for value in [t0, 2.0, 3.0, 1.0, 0.0]
                .into_iter()
                .take(usize::from(count))
            {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            assert!(b2_parameter_points(&bytes).is_empty());
        }
    }
}

#[test]
fn owner_chart_compares_operand_values_independently_of_compact_width() {
    let original = b2_owner_chart_stream(0x28);
    let records = crate::wire::records::consolidated_records(&original);
    let mut bytes = Vec::new();
    for record in records {
        let frame = &original[record.range().unwrap()];
        if record.class() != 0x18 {
            bytes.extend_from_slice(frame);
            continue;
        }
        bytes.extend_from_slice(&frame[..3]);
        bytes.extend_from_slice(&[frame[3] + 1, frame[4], 0x04, frame[5] / 4]);
        bytes.extend_from_slice(&frame[6..]);
    }
    let records = crate::wire::records::consolidated_records(&bytes);
    assert_eq!(b2_owner_charts_from_records(&bytes, &records).len(), 1);
}

#[test]
fn parameter_points_read_four_and_six_scalar_sheet_lines() {
    let build = |control: u8, scalars: &[f64]| {
        let mut bytes = vec![
            0xb2,
            0x03,
            0x18,
            2 + u8::try_from(8 * scalars.len()).unwrap(),
            5,
            5,
            control,
        ];
        for value in scalars {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    let six = build(0x00, &[0.0, 2.0, 1.0, 3.0, 1.0, 0.0]);
    let four_v = build(0x40, &[0.0, 2.0, 1.0, 3.0]);
    let four_u = build(0x80, &[0.0, 2.0, 1.0, 3.0]);
    assert_eq!(
        b2_parameter_points(&six).len(),
        1,
        "control 00 with six scalars"
    );
    assert_eq!(
        b2_parameter_points(&four_v).len(),
        1,
        "control 40 with four scalars"
    );
    assert_eq!(
        b2_parameter_points(&four_u).len(),
        1,
        "control 80 with four scalars"
    );
    let mut with_class25 = four_u.clone();
    with_class25.extend_from_slice(&[0xb2, 0x03, 0x25, 1, 5, 0]);
    let records = crate::wire::records::consolidated_records(&with_class25);
    let mut refusal = crate::nurbs::LaneRefusals::new();
    assert!(
        crate::families::b2::records::b2_parameter_points_with_refusals(
            &with_class25,
            &records,
            &mut refusal
        )
        .is_empty(),
        "control 80 before class 25 (SN-05) must be skipped"
    );
    assert!(
        refusal
            .take_notes()
            .iter()
            .any(|note| note.message.contains("SN-05")),
        "skipped SN-05 descriptor must report a loss note"
    );
}
