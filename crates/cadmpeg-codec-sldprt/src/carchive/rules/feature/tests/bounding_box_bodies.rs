use super::*;
use crate::carchive::rules::feature::bbox;
use crate::test_support::carchive::declaration;

fn bytes(count: u16) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    for value in [0.0_f64, 0.0, 0.0, 0.01] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 14]);
    bytes.extend(9_u16.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    for _ in 0..count {
        bytes.extend(declaration("moCompSolidBody_c"));
        bytes.extend(declaration("moUnitComponent_c"));
        bytes.extend([2, 0, 0, 0]);
        bytes.extend([0; 39]);
        bytes.extend([0xff; 16]);
        bytes.extend([0; 20]);
        bytes.extend([0; 2]);
    }
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(103_u32.to_le_bytes());
    for value in [27_u32, 109, 53, 1] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes
}

#[test]
fn bounding_box_body_lists_end_before_the_mark_and_keep_native_values() {
    for count in [1, 2] {
        let bytes = bytes(count);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(16000));
        let value = bbox(&mut reader).expect("box and body list");
        assert_eq!(value.get("id"), &V::Int(9));
        assert_eq!(value.get("more"), &V::Bool(false));
        assert_eq!(reader.p, bytes.len() - 2);
        let native = &reader.native_body_lists[0];
        assert_eq!(native.get("ids"), &V::List(vec![V::Int(103)]));
        assert_eq!(
            native.get("words"),
            &V::List(vec![V::Int(27), V::Int(109), V::Int(53), V::Int(1)])
        );
        let V::List(bodies) = native.get("bodies") else {
            panic!("bodies")
        };
        assert_eq!(bodies.len(), usize::from(count));
        assert_eq!(
            native.get("selectors"),
            &V::List(vec![V::None; usize::from(count)])
        );
        let snapshot = reader.snapshot();
        reader.native_body_lists.clear();
        reader.restore(snapshot);
        assert_eq!(reader.native_body_lists.len(), 1);
    }
}

#[test]
fn bounding_box_body_list_rejects_short_bodies_and_large_identifier_counts() {
    let mut bytes = bytes(1);
    let ids_at = bytes.len() - 26;
    bytes[ids_at..ids_at + 4].copy_from_slice(&4097_u32.to_le_bytes());
    for bytes in [&bytes[..], &bytes[..bytes.len() - 35]] {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 2, Some(16000));
        assert!(bbox(&mut reader).is_err());
        assert!(reader.native_body_lists.is_empty());
    }
}

#[test]
fn a_second_box_form_holds_four_f64_a_flag_and_zero_bytes() {
    use crate::carchive::rules::feature::bbox2;
    for flag in [0_u32, 1] {
        let mut bytes = 3_u32.to_le_bytes().to_vec();
        for value in [0.2_f64, 0.0, 0.21, 0.02] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 4]);
        bytes.extend(flag.to_le_bytes());
        bytes.extend([0; 6]);
        let end = bytes.len();
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(16000));
        assert!(bbox2(&mut reader).is_ok(), "{flag}");
        assert_eq!(reader.p, end);
    }
    let mut wrong = 1_u32.to_le_bytes().to_vec();
    wrong.extend([0; 46]);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&wrong, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &wrong, 0, HashMap::new(), 2, Some(16000));
    assert!(bbox2(&mut reader).is_err());
}

/// A body selector of `ids`, a u32 word and eight zero bytes, then `next`.
fn selector_then(ids: &[u32], next: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(ids.len()).unwrap().to_le_bytes().to_vec();
    for id in ids {
        bytes.extend(id.to_le_bytes());
    }
    bytes.extend(0x3a_u32.to_le_bytes());
    bytes.extend([0; 8]);
    bytes.extend(next);
    bytes
}

fn selector_len(bytes: &[u8], last: bool) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 2, Some(16000));
    crate::carchive::rules::feature::bounding_box::body_selector_len(&reader, last)
}

#[test]
fn a_body_of_a_box_list_can_be_followed_by_its_selector() {
    let body = declaration("moCompSolidBody_c");
    assert_eq!(
        selector_len(&selector_then(&[0x67], &body), false),
        Some(20)
    );
    assert_eq!(
        selector_len(&selector_then(&[0x67, 0x68], &body), false),
        Some(24)
    );
    let list = |words: [u32; 4]| {
        let mut bytes = Vec::new();
        for word in [1_u32, 0x0075_8236].into_iter().chain(words) {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(declaration("moNodeName_c"));
        bytes
    };
    let ids = list([27, 109, 53, 1]);
    assert_eq!(selector_len(&selector_then(&[0x67], &ids), true), Some(20));
    assert_eq!(selector_len(&selector_then(&[0x67], &ids), false), None);
    // The list's identifiers without a selector, whose words could read as a selector's.
    assert_eq!(selector_len(&list([27, 0, 0, 1]), true), None);
    let short = [&1_u32.to_le_bytes()[..], &0x0075_8236_u32.to_le_bytes()].concat();
    assert_eq!(selector_len(&selector_then(&[0x67], &short), true), None);
    // Before the next body, the selector's last two words can hold any value; before the list's
    // identifiers they are zero.
    let mut bytes = selector_then(&[0x67], &body);
    bytes[12] = 1;
    assert_eq!(selector_len(&bytes, false), Some(20));
    let mut bytes = selector_then(&[0x67], &ids);
    bytes[12] = 1;
    assert_eq!(selector_len(&bytes, true), None);
}

#[test]
fn a_box_body_selector_keeps_its_identifiers_and_word() {
    let bytes = selector_then(&[0x67, 0x68], &declaration("moCompSolidBody_c"));
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(16000));
    let selector = crate::carchive::rules::feature::bounding_box::body_selector(&mut reader)
        .expect("selector");
    assert_eq!(
        selector.get("ids"),
        &V::List(vec![V::Int(0x67), V::Int(0x68)])
    );
    assert_eq!(selector.get("word"), &V::Int(0x3a));
    assert_eq!(reader.p, 24);
}

/// A `moBBoxCenterData_c` body in its short form: u32 `1`, four f64, eight zero bytes, u16 `0` and
/// u32 `1`, `reference`, u16 `0`, two u16 `1` and the next chooser.
fn box_with_reference(reference: &[u8]) -> Vec<u8> {
    let mut bytes = 1_u32.to_le_bytes().to_vec();
    for value in [0.0_f64, 0.01, 0.001, 0.02] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0; 8]);
    bytes.extend([0, 0, 1, 0, 0, 0]);
    bytes.extend(reference);
    bytes.extend([0, 0, 1, 0, 1, 0]);
    bytes.extend(declaration("moPerBodyChooserData_c"));
    bytes
}

#[test]
fn a_short_box_can_hold_a_reference_before_the_next_chooser() {
    for (reference, index) in [
        (&[0x41, 0x18][..], 0x1841),
        (&[0xff, 0x7f, 0x41, 0x88, 1, 0][..], 0x0001_8841),
    ] {
        let bytes = box_with_reference(reference);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop())
            .expect("context");
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 2, Some(13000));
        let value = bbox(&mut reader).expect("the box reads");
        assert_eq!(value.get("id"), &V::Int(index));
        assert_eq!(
            reader.p,
            bytes.len() - declaration("moPerBodyChooserData_c").len()
        );
    }
}
