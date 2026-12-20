//! Byte-level tests of a direction specification's face plane.

use super::face_plane_end;
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::{declaration, put_f64s, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// The face plane with frame flag `flag` and scale `scale`, then values and a named feature;
/// returns the bytes and the offset of the named feature.
fn face_plane(flag: u8, scale: f64) -> (Vec<u8>, usize) {
    let mut bytes = vec![0, 0];
    for word in [1_u32, 0, 0xa8] {
        put_u32(&mut bytes, word);
    }
    bytes.extend([0; 12]);
    bytes.extend(M12345);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, 18000);
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    put_f64s(&mut bytes, &[-1.0, 1.0, 1.0, -1.0]);
    put_f64s(&mut bytes, &[-0.02, 0.0, 0.05, 0.39, -0.0, -0.92]);
    bytes.push(flag);
    let count = if flag == 1 { 12 } else { 3 };
    put_f64s(&mut bytes, &vec![0.0; count]);
    put_f64s(&mut bytes, &[scale]);
    bytes.extend([0; 30]);
    put_u32(&mut bytes, 3);
    bytes.extend([0; 4]);
    let at = bytes.len();
    bytes.extend(declaration("moMoveFace_c"));
    bytes.extend(declaration("moNodeName_c"));
    (bytes, at)
}

fn end_of(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    face_plane_end(&reader_over(&ctx, bytes)).expect("search")
}

#[test]
fn a_direction_reference_can_write_its_face_plane_before_the_next_named_feature() {
    for flag in [0, 1] {
        let (bytes, at) = face_plane(flag, 1.0);
        assert_eq!(end_of(&bytes), Some(at), "{flag}");
    }
    assert_eq!(end_of(&face_plane(0, 2.0).0), None);
    assert_eq!(end_of(&face_plane(2, 1.0).0), None);
    let (mut bytes, _) = face_plane(0, 1.0);
    bytes[2] = 0;
    assert_eq!(end_of(&bytes), None);
}
