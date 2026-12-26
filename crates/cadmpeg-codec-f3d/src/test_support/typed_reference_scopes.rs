use crate::test_support::lp_utf16;
use crate::test_support::typed_local_reference;

const TYPE: &str = "11111111-2222-3333-4444-555555555555";

pub(crate) fn typed_reference(out: &mut Vec<u8>, target: u32) {
    typed_local_reference(out, u64::from(target), TYPE);
}

pub(crate) fn typed_scope_frame(previous_history: u32, kind: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"336");
    bytes.extend_from_slice(&226u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    typed_reference(&mut bytes, 222);
    typed_reference(&mut bytes, 234);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    typed_reference(&mut bytes, 229);
    bytes.extend_from_slice(&previous_history.to_le_bytes());
    bytes.extend_from_slice(&64u32.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&64u32.to_le_bytes());
    typed_reference(&mut bytes, 228);
    bytes.extend_from_slice(&[0; 2]);
    typed_reference(&mut bytes, 227);
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"262");
    bytes.extend_from_slice(&226u32.to_le_bytes());
    bytes
}

pub(crate) fn parse(
    bytes: &[u8],
) -> Option<cadmpeg_f3d_native::records::feature::scope::DesignParameterScope> {
    crate::design::test_support::parse_scope_record(bytes, 226, "336", 0)
}
