use crate::test_support::lp_utf16;
use crate::test_support::typed_local_reference;

const TYPE: &str = "11111111-2222-3333-4444-555555555555";

pub(crate) fn typed_reference(out: &mut Vec<u8>, target: u32) {
    reference_of_type(out, target, TYPE);
}

fn reference_of_type(out: &mut Vec<u8>, target: u32, type_guid: &str) {
    typed_local_reference(out, u64::from(target), type_guid);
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

/// A typed-reference Base Feature scope that lists `bodies` by entity suffix
/// and stores the result-run flag `1`.
pub(crate) fn flagged_base_feature_scope(
    class_tag: &str,
    record_index: u32,
    bodies: [u32; 2],
) -> Vec<u8> {
    use cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID;

    const METADATA: u32 = 342;

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(class_tag.as_bytes());
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes.resize(19, 0);
    bytes.push(1);
    bytes.extend_from_slice(&4u32.to_le_bytes());
    for target in bodies.into_iter().chain([301, 302]) {
        reference_of_type(&mut bytes, target, BODY_PRESENTATION_TYPE_GUID);
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes.push(1);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    reference_of_type(&mut bytes, 301, BODY_PRESENTATION_TYPE_GUID);
    reference_of_type(&mut bytes, 302, BODY_PRESENTATION_TYPE_GUID);
    bytes.push(1);
    typed_reference(&mut bytes, METADATA);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    typed_reference(&mut bytes, 501);
    typed_reference(&mut bytes, 502);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    typed_reference(&mut bytes, METADATA);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    lp_utf16(&mut bytes, "Base Feature");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 15]);
    typed_reference(&mut bytes, 341);
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(&64u32.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&64u32.to_le_bytes());
    typed_reference(&mut bytes, 340);
    bytes.extend_from_slice(&[0; 2]);
    typed_reference(&mut bytes, 339);
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"257");
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes
}
