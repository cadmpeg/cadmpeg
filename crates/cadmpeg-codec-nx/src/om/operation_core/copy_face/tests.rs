// SPDX-License-Identifier: Apache-2.0
use super::read;
use crate::om::operation_core::OperationCore;
use crate::test_support::test_bytes::with_byte;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::native::bytes::NativeBytes;

fn core() -> Vec<u8> {
    let mut b=b"\x01\0\0\x01\0\x11\x01\x02\x02\x01\x02\x02\x12\xff\xff\x03\xf0\x13\0\xf0\x14\x04\x01\x01\x06\xff\xf0\x15\xff\0\0\x05".to_vec();
    b.extend(b"\x2f\x70\x62\x4d\xd2\xf1\xa9\xfc\x03\x50\x44\0\0\x81\x01\x46\x8b\xba\x01\xa3\xae\x30\x01\x01\x02\x04\x02\x01\x02\x01\0\0\0\0\x01\0");
    b.extend(b"\xf0\x16\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff\xff\0\0\0\0\x01\x02\x0b\x17\x97\x75\x01\x02\x07\x18\xff\x06\0");
    b.extend(b"\xb0\x10\0\0\0\0\0\0\0\x01\x02\x19\0\0\x0b\0\xf0\x01\x02\x01\x1a\x01\0\0\0\0\0\0\x0d\x01\x02\x01\0\0\0\x1b\x01\x01\x01\x01\x02\x03\x04\x05\x03\x04\x05\x01\0\0\xff\0\xff\x06\xc0\x1f\xff\xff\x01\x02\x01\x1c\x1d\x01\x03\x02\x01\x02\x03\x04\x05\x06\x07\x08\x09\x1e\x1e\x1f\0");
    b
}
fn wire(bytes: Vec<u8>) -> serde_json::Value {
    cadmpeg_core::json!({"kind":"copy_face","bytes":NativeBytes::from(bytes)})
}
#[test]
fn face_copy_admits_signed_recipe_and_complete_wire() {
    let bytes = core();
    assert_eq!(read(&bytes), Some([1, 2, 3, 4, 5, 6, 7]));
    let value = wire(bytes.clone());
    let decoded: OperationCore = json::from_value(value.clone()).unwrap();
    assert_eq!(decoded.as_bytes(), bytes);
    assert_eq!(json::to_value(&decoded).unwrap(), value);
    for end in 0..bytes.len() {
        assert!(read(&bytes[..end]).is_none(), "prefix {end}");
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(json::from_value::<OperationCore>(wire(trailing)).is_err());
    for offset in [0, 7, 8, bytes.len() - 3] {
        assert!(
            json::from_value::<OperationCore>(wire(with_byte(&bytes, offset, 0))).is_err(),
            "offset {offset}"
        );
    }
    let mut alt = Vec::with_capacity(bytes.len());
    let tol = bytes
        .windows(8)
        .position(|w| w == b"\x2f\x70\x62\x4d\xd2\xf1\xa9\xfc")
        .unwrap();
    alt.extend_from_slice(&bytes[..tol]);
    alt.push(0); // zero tolerance instead of 0.004
    alt.extend_from_slice(&bytes[tol + 8..tol + 13]);
    alt.push(0x01); // 1-byte compact token instead of 0x81 0x01
    alt.extend_from_slice(&[0x46, 0x85, 0x1a, 0x01, 0x8f, 0xff, 0x01, 0x01, 0x01]);
    alt.extend_from_slice(&bytes[tol + 25..]);
    assert_eq!(read(&alt), Some([1, 2, 3, 4, 5, 6, 7]));
}
