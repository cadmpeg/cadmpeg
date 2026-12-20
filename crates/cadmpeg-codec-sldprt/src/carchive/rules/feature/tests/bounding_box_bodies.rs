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
