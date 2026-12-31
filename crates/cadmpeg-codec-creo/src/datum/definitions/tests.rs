// SPDX-License-Identifier: Apache-2.0
use super::{owners, rows, Cursor};
use crate::loss::CreoLossCode;
use crate::test_support::datum_steps::{named_table, plane_table, positional_table, XY};

#[test]
fn feat_defs_dtm_frame_scalars_keep_constants_full_images_and_bounded_repeats() {
    for (bytes, expected) in [
        (vec![0xeb, 0x3f, 0xf0, 0, 0], [1., 1., 1.]),
        (vec![0x05], [-f64::from_bits(0x3fef_ffff_ffff_ffff); 3]),
        (vec![0x0d], [0.25; 3]),
        (vec![0x0e], [0.5; 3]),
        (
            vec![0x00, 0x05, 0x00],
            [f64::from_bits(0xbfef_ffff_ffff_ff00); 3],
        ),
        (
            vec![0x00, 0x0d, 0x01],
            [f64::from_bits(0x3fd0_0000_0000_0001); 3],
        ),
    ] {
        let mut encoded = bytes.clone();
        encoded.push(0xe5);
        assert_eq!(Cursor::new(&encoded).scalars::<3>(), Some(expected));
        encoded.push(0xe4);
        assert_eq!(Cursor::new(&encoded).scalars::<4>(), Some([expected[0]; 4]));
        assert_eq!(
            Cursor::new(&[bytes, vec![0xe6]].concat()).scalars::<3>(),
            None
        );
    }
    for bytes in [
        vec![0xeb, 0x3f],
        vec![0xe4],
        vec![0x18, 0xe7, 0],
        vec![0xf6],
    ] {
        assert_eq!(Cursor::new(&bytes).scalars::<2>(), None);
    }
}

#[test]
fn feat_defs_dtm_a_bad_first_frame_keeps_later_records_and_charges_its_loss() {
    let mut body = plane_table(5, XY, &[(515, 0., None)]);
    let label = b"\xe0\x02local_sys\0\xf9\x04\x03";
    let first = body.windows(label.len()).position(|b| b == label).unwrap() + label.len();
    let mut losses = Vec::new();
    assert_eq!(owners(&body, &mut losses), [(1, 923), (5, 923)]);
    assert!(losses.is_empty());
    body[first] = 0xf6;
    assert_eq!(owners(&body, &mut losses), [(1, 923), (5, 923)]);
    assert_eq!(
        rows(&body).iter().map(|r| r.feature).collect::<Vec<_>>(),
        [5]
    );
    assert_eq!(
        losses.iter().map(|l| l.code.clone()).collect::<Vec<_>>(),
        [CreoLossCode::DatumRecordUnread.kind()]
    );
}

#[test]
fn feat_defs_dtm_bounds_a_bad_middle_record_before_reading_either_neighbor() {
    let mut body = plane_table(5, XY, &[(515, 0., None)]);
    let next = plane_table(3, XY, &[(515, 0., None)]);
    let marker = b"\xe3\x03\xf6\x02";
    let at = next
        .windows(marker.len())
        .position(|b| b == marker)
        .unwrap();
    body.extend_from_slice(&next[at..]);
    let count = b"\xe0\x00feat_defs_923\0\xf8".len();
    body[count] = 3;
    let marker = b"\xe3\x05\xf6\x02\xe1\xe3";
    let at = body
        .windows(marker.len())
        .position(|b| b == marker)
        .unwrap()
        + marker.len();
    body[at] = 0xf6;
    let mut losses = Vec::new();
    assert_eq!(owners(&body, &mut losses), [(1, 923), (5, 923), (3, 923)]);
    assert_eq!(
        rows(&body).iter().map(|r| r.feature).collect::<Vec<_>>(),
        [1, 3]
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, CreoLossCode::DatumRecordUnread.kind());
}

#[test]
fn feat_defs_dtm_duplicate_tables_and_truncated_records_have_explicit_losses() {
    let body = named_table(XY, 515);
    let mut losses = Vec::new();
    assert!(owners(&[body.clone(), body.clone()].concat(), &mut losses).is_empty());
    assert!(losses
        .iter()
        .all(|l| l.code == CreoLossCode::DatumRecordUnread.kind()));
    assert_eq!(losses.len(), 1);
    losses.clear();
    assert_eq!(owners(&body[..body.len() - 1], &mut losses), [(1, 923)]);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, CreoLossCode::DatumRecordUnread.kind());
    let body = positional_table(926, XY, &[(703, 0., Some(2))]);
    assert_eq!(owners(&body, &mut Vec::new()), [(1, 923), (3, 926)]);
}

#[test]
fn feat_defs_dtm_charges_only_boundaries_inferred_through_unread_pick_payloads() {
    let body = plane_table(5, XY, &[(509, 1., Some(2)), (511, 1., Some(4))]);
    for assumed in [false, true] {
        let mut body = body.clone();
        if assumed {
            let marker = b"\xf8\x00\xe3";
            let at = body
                .windows(marker.len())
                .position(|b| b == marker)
                .unwrap()
                + 2;
            body.insert(at, 0xf0);
        }
        let mut losses = Vec::new();
        assert_eq!(owners(&body, &mut losses), [(1, 923), (5, 923)]);
        assert_eq!(rows(&body).len(), 2);
        assert_eq!(
            losses.iter().any(
                |l| l.code == CreoLossCode::DatumRecordBoundaryAssumed.kind()
                    && l.is_about("creo:model:feature#5")
            ),
            assumed
        );
        assert!(!losses
            .iter()
            .any(|l| l.code == CreoLossCode::DatumRecordUnread.kind()));
    }
}

#[test]
fn feat_defs_dtm_instruction_boundaries_skip_complete_class_tokens() {
    let mut body = plane_table(5, XY, &[(509, 1., Some(2)), (511, 1., Some(4))]);
    let marker = b"\xf8\x00\xe3";
    let at = body
        .windows(marker.len())
        .position(|b| b == marker)
        .unwrap();
    let class = at.checked_add(2).unwrap();
    body.splice(class..class, [0xf7, 0x81, 0xe3]);
    let mut losses = Vec::new();
    assert_eq!(owners(&body, &mut losses), [(1, 923), (5, 923)]);
    assert!(losses.is_empty());
    let read = rows(&body);
    let row = read.iter().find(|r| r.feature == 5).unwrap();
    assert!(!row.boundary_assumed);
    assert_eq!(
        row.instructions.iter().map(|i| i.kind).collect::<Vec<_>>(),
        [509, 511]
    );
    body.truncate(class.checked_add(2).unwrap());
    losses.clear();
    assert_eq!(owners(&body, &mut losses), [(1, 923), (5, 923)]);
    assert_eq!(
        rows(&body).iter().map(|r| r.feature).collect::<Vec<_>>(),
        [1]
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::DatumRecordUnread.kind()));
}
