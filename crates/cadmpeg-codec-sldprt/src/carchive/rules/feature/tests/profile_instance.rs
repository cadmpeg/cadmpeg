use super::{with_reader, zero_run_then_fixed_bytes_and_tail};
use crate::carchive::reader::{Ptr, V};
use crate::carchive::rules::feature::profile_instance_head_zeros;
use std::sync::Arc;

fn instance() -> Ptr {
    Ptr::Obj {
        class: Arc::from("moSketchBlockInst_c"),
        value: V::None,
    }
}

#[test]
fn a_profile_with_one_in_place_block_instance_reads_eleven_zero_bytes() {
    let bytes = zero_run_then_fixed_bytes_and_tail(11, 35);
    assert_eq!(
        with_reader(&bytes, |reader| profile_instance_head_zeros(
            reader,
            "moProfileFeature_c",
            1,
            &[instance()],
        )),
        Ok(Some(11))
    );
}

#[test]
fn the_short_prefix_requires_the_planar_profile_and_one_instance() {
    let bytes = zero_run_then_fixed_bytes_and_tail(11, 35);
    for (class, count, kids) in [
        ("mo3DProfileFeature_c", 1, vec![instance()]),
        ("moSketchBlockDef_c", 1, vec![instance()]),
        ("moProfileFeature_c", 0, vec![instance()]),
        ("moProfileFeature_c", 2, vec![instance(), instance()]),
        ("moProfileFeature_c", 1, vec![]),
        ("moProfileFeature_c", 1, vec![Ptr::Null]),
        (
            "moProfileFeature_c",
            1,
            vec![Ptr::Ref {
                index: 7,
                class: Some(Arc::from("moSketchBlockInst_c")),
            }],
        ),
    ] {
        assert_eq!(
            with_reader(&bytes, |reader| profile_instance_head_zeros(
                reader, class, count, &kids,
            )),
            Ok(None)
        );
    }
}

#[test]
fn the_short_prefix_requires_zero_bytes_and_both_tail_marks() {
    let bytes = zero_run_then_fixed_bytes_and_tail(11, 35);
    // The byte before the tail's `ff ff 00 00` can be `0` or `1`: flipping
    // bit 1 breaks it as it breaks the other marks.
    for at in [0, 10, 46, 50, 104] {
        let mut broken = bytes.clone();
        broken[at] ^= 2;
        assert_eq!(
            with_reader(&broken, |reader| profile_instance_head_zeros(
                reader,
                "moProfileFeature_c",
                1,
                &[instance()],
            )),
            Ok(None),
            "{at}"
        );
    }
}

#[test]
fn other_prefix_lengths_do_not_enter_the_instance_form() {
    for zeros in [2, 8, 10, 12, 14, 16, 20] {
        let bytes = zero_run_then_fixed_bytes_and_tail(zeros, 35);
        assert_eq!(
            with_reader(&bytes, |reader| profile_instance_head_zeros(
                reader,
                "moProfileFeature_c",
                1,
                &[instance()],
            )),
            Ok(None),
            "{zeros}"
        );
    }
}

#[test]
fn disagreeing_short_and_long_prefixes_stop() {
    let mut bytes = zero_run_then_fixed_bytes_and_tail(28, 35);
    bytes[46..50].copy_from_slice(&[0xff, 0xfe, 0xff, 0]);
    bytes[50..55].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
    bytes[104..106].copy_from_slice(&[2, 0]);
    let result = with_reader(&bytes, |reader| {
        profile_instance_head_zeros(reader, "moProfileFeature_c", 1, &[instance()])
    });
    assert!(matches!(result, Err(crate::carchive::reader::Stop::Bad(_))));
}

fn declaration(bytes: &mut Vec<u8>, class: &str) {
    bytes.extend([0xff, 0xff, 1, 0]);
    bytes.extend(
        u16::try_from(class.len())
            .expect("class length")
            .to_le_bytes(),
    );
    bytes.extend(class.as_bytes());
}

#[test]
fn the_profile_block_keeps_its_child_and_ends_before_the_following_object() {
    for version in [9000, 11000] {
        let mut bytes = vec![0; 6];
        bytes.extend(1_u16.to_le_bytes());
        declaration(&mut bytes, "moSketchBlockInst_c");
        bytes.extend(super::feature_bytes(version));
        if version >= 11000 {
            bytes.extend([0; 4]);
        }
        bytes.extend([0; 18]);
        bytes.extend([0, 0, 1, 0]);
        declaration(&mut bytes, "moAbsolutePoint_c");
        for coordinate in [0.013_f64, 0.021, 0.034] {
            bytes.extend(coordinate.to_le_bytes());
        }
        bytes.extend([0; 160]);
        bytes.extend(zero_run_then_fixed_bytes_and_tail(11, 35));
        bytes.extend(vec![0; if version >= 11000 { 12 } else { 4 }]);
        let expected_end = bytes.len();
        bytes.extend(super::next_object());
        let (result, end) = super::read_object(&bytes, Some(version), |reader| {
            crate::carchive::rules::feature::block(reader, "moProfileFeature_c", false)
        });
        let V::List(kids) = result.expect("profile block") else {
            panic!("children");
        };
        assert_eq!(kids.len(), 1);
        assert_eq!(end, expected_end, "{version}");
    }
}
