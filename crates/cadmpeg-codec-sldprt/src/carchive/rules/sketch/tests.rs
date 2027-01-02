//! Byte-level tests of the sketch rules.

mod groups;
mod long_tags;
mod record_ends;
mod region_tail;
mod zero_runs;

/// A u16 `0` can stand between two faces of a list that is kept. It is no member. Before the
/// first face, and in the list of another feature, it is a null member.
#[test]
fn a_kept_list_reads_a_face_after_a_face_and_two_zero_bytes() {
    let face = crate::test_support::carchive::inline_declaration("moCompFace_c");
    // The two members of the list: whether the read of the second one is that of the face, which
    // this stream does not hold whole, and how many members were kept.
    let read = |owner: &str, members: [&[u8]; 2]| {
        let bytes = [&2_u16.to_le_bytes()[..], members[0], members[1], &face].concat();
        crate::test_support::carchive::read_with(&bytes, None, |reader| {
            reader.objs.insert(5, "moCompFace_c".into());
            reader.open.push((owner.into(), 0));
            reader.open.push(("suObList".into(), 0));
            let failed = super::oblist(reader).is_err();
            let kept = reader.fillet_lists.iter().map(|list| list.members.len());
            (failed, kept.sum::<usize>())
        })
    };
    let (earlier, zeros) = (&[5, 0][..], &[0, 0][..]);
    assert_eq!(read("moShell_c", [earlier, zeros]), (true, 1));
    assert_eq!(read("Fillet_c", [earlier, zeros]), (true, 1));
    assert_eq!(read("moShell_c", [zeros, &[]]), (true, 1));
    assert_eq!(read("moChamfer_c", [earlier, zeros]), (false, 0));
}

fn axis_bytes(prefix_zeros: usize, values: [f64; 7], suffix: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; prefix_zeros];
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(suffix);
    bytes
}

#[test]
fn axis_tail_follows_rejects_non_positive_and_negative_zero_length() {
    use std::collections::HashMap;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let valid = axis_bytes(8, [0.25, 1.0, 2.0, 3.0, 0.6, 0.0, -0.8], &[0]);
    let reader = super::Reader::new(&ctx, &valid, 0, HashMap::new(), 0, Some(15_000));
    assert!(super::axis_tail_follows(&reader));

    for length in [0.0, -0.0, -0.5, f64::NAN] {
        let bytes = axis_bytes(8, [length, 1.0, 2.0, 3.0, 0.6, 0.0, -0.8], &[0]);
        let reader = super::Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, Some(15_000));
        assert!(!super::axis_tail_follows(&reader), "length {length:?}");
    }
}

#[test]
fn temp_axis_values_at_uses_one_billionth_unit_direction_tolerance() {
    use std::collections::HashMap;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut suffix = vec![0; super::TEMP_AXIS_NAME_ZEROS_BEFORE_15000];
    suffix.extend_from_slice(&super::STRING_MARKER);
    let valid = axis_bytes(0, [-0.5, 1.0, 2.0, 3.0, 0.6, 0.0, -0.8], &suffix);
    let reader = super::Reader::new(&ctx, &valid, 0, HashMap::new(), 0, Some(8_000));
    assert!(super::temp_axis_values_at(&reader, 0));

    let loose_x = (1.0_f64 + 5.0e-7).sqrt();
    let loose = axis_bytes(0, [-0.5, 1.0, 2.0, 3.0, loose_x, 0.0, 0.0], &suffix);
    let reader = super::Reader::new(&ctx, &loose, 0, HashMap::new(), 0, Some(8_000));
    assert!(!super::temp_axis_values_at(&reader, 0));
}

/// `docs/formats/sldprt.md` §2.3: the five f64 behind the box of a loft's guide. The words that end
/// the loft can stand there, and the next feature behind them.
#[test]
fn small_words_behind_the_box_of_a_loft_guide_are_no_values() {
    use cadmpeg_test_support::bytes::push_fields;
    let lead = |fields: &str| {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, fields);
        crate::test_support::carchive::read_with(&bytes, None, |reader| {
            super::loft_values_lead(reader, 0)
        })
    };
    let values = "00*56 f64:0.5 f64:-0.25 f64:3 f64:-7e-18 f64:0.125 00*16";
    assert_eq!(lead(values), Some(56));
    let words = "00*56 u32:1 u32:1 u32:1 u32:1 u32:2 01 01 01 01 01";
    let feature = "05 80 04 80 ff fe ff 03 41 00 42 00 43 00 00*64";
    assert_eq!(lead(&format!("{words} {feature}")), None);
}
