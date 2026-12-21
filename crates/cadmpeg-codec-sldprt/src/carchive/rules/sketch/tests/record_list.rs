use super::super::{okat, rhead, sketch};
use super::*;

fn probe<T>(
    bytes: &[u8],
    read: impl FnOnce(&mut Reader<'_>) -> Result<T, Stop>,
) -> (Result<T, Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(11000));
    let result = read(&mut reader);
    (result, reader.p)
}

/// Asserts that `result` is the refusal `message`, which a rule may follow
/// with the stream position where it refused.
#[track_caller]
fn assert_refused<T: std::fmt::Debug>(result: &Result<T, Stop>, message: &str) {
    let Err(Stop::Bad(refusal)) = result else {
        panic!("{result:?} is not the refusal {message:?}");
    };
    let position = refusal
        .strip_prefix(message)
        .map(|rest| rest.strip_prefix(" at +").unwrap_or(rest));
    assert!(
        position.is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_digit())),
        "{refusal:?} is not the refusal {message:?}"
    );
}

fn curve(kind: u16) -> Vec<u8> {
    let mut bytes = line_bytes(8, [2, 3]);
    bytes.truncate(bytes.len() - 12);
    bytes.extend_from_slice(&kind.to_le_bytes());
    match kind {
        1 | 0xffff => {
            bytes.extend_from_slice(&7_u32.to_le_bytes());
            for _ in 0..4 {
                bytes.extend_from_slice(&(-2_i32).to_le_bytes());
            }
        }
        3 | 4 => {
            bytes.truncate(bytes.len() - 2);
            bytes.extend_from_slice(&(if kind == 3 { 1_u16 } else { 0xffff_u16 }).to_le_bytes());
            bytes.extend_from_slice(&(if kind == 3 { 0_u16 } else { 0xffff_u16 }).to_le_bytes());
            for index in 7_u16..12 {
                bytes.extend_from_slice(&index.to_le_bytes());
            }
        }
        _ => {}
    }
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&9_u32.to_le_bytes());
    bytes
}

fn stream(records: &[u8], zeros: usize) -> Vec<u8> {
    let mut bytes = vec![0; 18];
    bytes.extend_from_slice(records);
    bytes.resize(bytes.len() + zeros, 0);
    bytes.extend_from_slice(&[1, 0, 0, 0x80]);
    bytes
}

fn reaches_dimensions(bytes: &[u8]) {
    let (result, position) = probe(bytes, sketch);
    assert_refused(&result, "dimension group: not a dimension");
    assert_eq!(position, bytes.len() - 2);
}

#[test]
fn record_list_reads_lines_arcs_and_ellipses_with_each_trailer() {
    for (kind, lengths) in [
        (0, &[36, 34, 22, 24, 18][..]),
        (1, &[22, 24, 18][..]),
        (0xffff, &[22, 24, 18][..]),
        (3, &[20, 24, 22, 18][..]),
        (4, &[20, 24, 22, 18][..]),
    ] {
        for &zeros in lengths {
            reaches_dimensions(&stream(&curve(kind), zeros));
        }
    }
    reaches_dimensions(&stream(&[], 36));
}

#[test]
fn record_list_skips_each_lead_before_the_next_curve() {
    let leads = [
        vec![0, 0],
        1_u32.to_le_bytes().to_vec(),
        0xffff_u32.to_le_bytes().to_vec(),
        vec![0; 12],
        vec![0, 0, 1, 0, 7, 0, 0, 0, 1, 0, 0, 0],
        vec![0, 0, 2, 0, 7, 0, 0, 0, 1, 0, 0, 0],
        vec![0, 0, 3, 0, 0, 0, 0, 0, 1, 0, 0, 0],
        vec![0, 0, 4, 0, 7, 0, 0, 0, 1, 0, 0, 0],
        vec![0, 0, 7, 0, 0, 0, 1, 0, 7, 0, 0, 0, 1, 0, 0, 0],
        vec![
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0,
        ],
    ];
    for lead in leads {
        let mut records = curve(1);
        records.extend(lead);
        records.extend(curve(0));
        reaches_dimensions(&stream(&records, 36));
    }
}

#[test]
fn record_list_refuses_invalid_leads_and_trailers() {
    for lead in [
        vec![0, 0, 1, 0],
        vec![0, 0, 5, 0, 0, 0, 0, 0, 1, 0, 0, 0],
        vec![1, 0],
        vec![0; 3],
    ] {
        let mut records = lead.clone();
        records.extend(curve(0));
        let (result, _) = probe(&stream(&records, 36), sketch);
        assert!(
            matches!(&result, Err(Stop::Bad(m)) if m.starts_with("sketch list trailer")),
            "{lead:?}: {result:?}"
        );
    }
    for kind in [0, 1, 3] {
        for zeros in [0, 19] {
            assert_refused(
                &probe(&stream(&curve(kind), zeros), sketch).0,
                "sketch list trailer",
            );
        }
    }
}

#[test]
fn trailer_probe_requires_a_tag_or_three_zero_counts() {
    for tag in [0x8000_u16, 0xffff, 0x8001, 0x7fff] {
        let mut bytes = vec![1, 0];
        bytes.extend_from_slice(&tag.to_le_bytes());
        assert_eq!(probe(&bytes, |r| okat(r, 0)).0, Ok(true));
    }
    for bytes in [
        vec![1, 0, 0, 0],
        vec![1, 0, 0xfe, 0x7f],
        vec![0, 0, 1, 0, 0, 0],
        vec![0, 0, 0, 0, 1, 0],
        vec![0, 0],
    ] {
        assert_eq!(probe(&bytes, |r| okat(r, 0)).0, Ok(false));
    }
    assert_eq!(probe(&[0; 6], |r| okat(r, 0)).0, Ok(true));
    for bytes in [&[][..], &[1][..], &[1, 0][..], &[1, 0, 0][..]] {
        assert!(matches!(probe(bytes, |r| okat(r, 0)).0, Err(Stop::End(_))));
    }
}

#[test]
fn record_head_refuses_each_fixed_field_and_truncation() {
    let bytes = line_bytes(8, [2, 3]);
    for (offset, message) in [
        (0, "no attribute record"),
        (5, "no attribute record"),
        (13, "no attribute record"),
        (31, "record f32 -1"),
        (60, "expected 8 zero bytes record zeros 2 at +56"),
    ] {
        let mut invalid = bytes.clone();
        invalid[offset] ^= 1;
        assert_refused(&probe(&invalid, rhead).0, message);
    }
    let mut invalid = bytes.clone();
    invalid[21] = 1;
    assert!(matches!(probe(&invalid, rhead).0, Err(Stop::Bad(_))));
    for end in [17, 20, 23, 35, 37, 48, 55, 56, 57] {
        assert!(probe(&bytes[..end], rhead).0.is_err(), "{end}");
    }
    let (value, position) = probe(&bytes, rhead);
    let value = value.expect("head");
    assert_eq!(position, 64);
    assert_eq!(value.get("kind"), &V::Int(2));
    assert_eq!(value.get("sel"), &V::Int(4));
}

#[test]
fn record_list_propagates_curve_refusals() {
    for (offset, value, message) in [(72, 0, "curve f64 -1"), (80, 3, "curve type 3")] {
        let mut bytes = curve(0);
        if offset == 72 {
            bytes[72..80].fill(value);
        } else {
            bytes[offset] = value;
        }
        assert_refused(&probe(&stream(&bytes, 36), sketch).0, message);
    }
}

#[test]
fn curve_readers_preserve_indices_and_refuse_truncation() {
    for kind in [0, 1, 0xffff, 3, 4] {
        let bytes = curve(kind);
        let (result, position) = probe(&bytes, line);
        let value = result.expect("curve");
        assert_eq!(position, bytes.len());
        assert_eq!(value.get("i0"), &V::Int(2));
        assert_eq!(value.get("i1"), &V::Int(3));
        assert_eq!(value.get("id"), &V::Int(9));
        if matches!(kind, 1 | 0xffff) {
            assert_eq!(
                value.get("arc"),
                &V::List(vec![V::Int(7), V::List(vec![V::Int(4_294_967_294); 4])])
            );
        }
        if matches!(kind, 3 | 4) {
            assert_eq!(
                value.get("ell"),
                &V::List(vec![V::Int(7), V::List((8..12).map(V::Int).collect())])
            );
        }
        for end in 0..bytes.len() {
            assert!(
                probe(&bytes[..end], line).0.is_err(),
                "kind {kind}, end {end}"
            );
        }
    }
}

#[test]
fn arc_trailer_prefers_the_short_zero_run_before_long_alternatives() {
    for zeros in [34, 36] {
        let bytes = stream(&curve(1), zeros);
        let (result, position) = probe(&bytes, sketch);
        assert_eq!(
            result,
            Err(Stop::Bad(format!(
                "unknown class index 0 at {}",
                bytes.len() - 2
            )))
        );
        assert_eq!(position, bytes.len());
    }
}

#[test]
fn record_list_refuses_each_lead_guard_mismatch() {
    for (lead, fields) in [
        (vec![0, 0], vec![(0, 1)]),
        (vec![0; 4], vec![(0, 0), (2, 1)]),
        (
            vec![0, 0, 1, 0, 7, 0, 0, 0, 1, 0, 0, 0],
            vec![(0, 1), (2, 5), (3, 1)],
        ),
    ] {
        for (offset, value) in fields {
            let mut records = lead.clone();
            records[offset] = value;
            records.extend(curve(0));
            let (result, _) = probe(&stream(&records, 36), sketch);
            assert!(
                matches!(&result, Err(Stop::Bad(m)) if m.starts_with("sketch list trailer")),
                "{lead:?} {offset}: {result:?}"
            );
        }
    }
}

/// Sixteen or more bytes of u16 words below `0x8000` before the first record
/// are a lead whatever their values.
#[test]
fn record_list_skips_a_long_lead_of_small_words_before_the_first_curve() {
    for (lead, fields) in [
        (
            vec![0, 0, 7, 0, 0, 0, 1, 0, 7, 0, 0, 0, 1, 0, 0, 0],
            vec![(0, 1), (4, 1), (7, 1)],
        ),
        (
            vec![
                0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 4, 0, 0, 0, 1, 0, 0, 0,
            ],
            vec![(0, 1), (10, 2), (12, 1), (20, 2)],
        ),
    ] {
        for (offset, value) in fields {
            let mut records = lead.clone();
            records[offset] = value;
            records.extend(curve(0));
            reaches_dimensions(&stream(&records, 36));
        }
    }
}

/// Up to 46 bytes of u16 words below `0x8000` can stand before the first record.
#[test]
fn record_list_skips_a_46_byte_lead_of_small_words_before_the_first_curve() {
    let mut records = vec![0; 46];
    records[0] = 1;
    records[20] = 2;
    records[44] = 1;
    records.extend(curve(0));
    reaches_dimensions(&stream(&records, 36));
}

#[test]
fn trailer_choice_uses_the_final_curve() {
    for previous in [0, 1, 3, 4] {
        for (last, zeros) in [(0, 36), (1, 22), (3, 20), (4, 20)] {
            let mut records = curve(previous);
            records.extend(curve(last));
            reaches_dimensions(&stream(&records, zeros));
        }
    }
}

#[test]
fn ellipse_trailer_refuses_nonzero_bytes_and_invalid_group_tags() {
    let records = curve(3);
    for offset in [0, 9, 19] {
        let mut bytes = stream(&records, 20);
        bytes[18 + records.len() + offset] = 3;
        assert_refused(&probe(&bytes, sketch).0, "sketch list trailer");
    }
    let mut bytes = stream(&records, 20);
    *bytes.last_mut().expect("group tag") = 0;
    assert_refused(&probe(&bytes, sketch).0, "sketch list trailer");
}
