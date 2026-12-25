use super::split_face_operation;
use crate::design::decode::meta::unambiguous_design_primary_frames;
use crate::test_support::split_face::metadata;
use crate::test_support::split_face::split_face_scope;
fn method_bytes(
    family: u32,
    projection: u8,
    extension: u8,
    carrier: Option<u64>,
    property_block: bool,
) -> Vec<u8> {
    let mut bytes = vec![0; 408];
    bytes[19] = 0;
    let mut reference_at = 21;
    if property_block {
        bytes[20] = 1;
        bytes[21..25].copy_from_slice(&0_u32.to_le_bytes());
        reference_at = 25;
    }
    let method_at = match carrier {
        None => {
            bytes[reference_at] = 0;
            reference_at + 1
        }
        Some(record_index) => {
            bytes[reference_at] = 1;
            bytes[reference_at + 1..reference_at + 9].copy_from_slice(&record_index.to_le_bytes());
            bytes[reference_at + 9] = 0;
            bytes[reference_at + 10] = 0;
            reference_at + 11
        }
    };
    bytes[method_at..method_at + 4].copy_from_slice(&family.to_le_bytes());
    bytes[method_at + 4] = projection;
    bytes[method_at + 5] = extension;
    bytes
}
fn carrier_bytes(fake_header: bool) -> Vec<u8> {
    let mut bytes = method_bytes(0, 1, 0, Some(55), false);
    bytes.truncate(120);
    let mut scope_header = Vec::new();
    crate::test_support::indexed_header(&mut scope_header, *b"257", 1);
    bytes[..11].copy_from_slice(&scope_header);
    crate::test_support::indexed_header(&mut bytes, *b"256", 55);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    for value in [1.25_f64, -2.5, 3.75, 2.4, 0.0, 0.0, 0.125, -0.25] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&19u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&88u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    crate::test_support::indexed_header(&mut bytes, *b"257", 55);
    if fake_header {
        let mut fake = Vec::new();
        crate::test_support::indexed_header(&mut fake, *b"256", 55);
        bytes[145..156].copy_from_slice(&fake);
    }
    bytes
}
fn carrier_metadata(guid: &str, version: u32, secondary: &[(u64, u64)]) -> Vec<u8> {
    metadata(
        &[
            (guid, version, &[55]),
            ("00000000-0000-0000-0000-000000000002", 1, &[1]),
        ],
        &[(1, 0), (55, 120)],
        secondary,
    )
}
#[test]
fn carrier_input_budget_refusal_propagates() {
    let bytes = carrier_bytes(false);
    let metadata = carrier_metadata(
        crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID,
        1,
        &[(55, 228)],
    );
    let meta = crate::metastream::parse(&metadata, "synthetic/MetaStream.dat").unwrap();
    let frames = unambiguous_design_primary_frames(&bytes, &meta).unwrap();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let result = crate::test_support::with_decode_policy(&policy, |ctx| {
        split_face_operation(ctx, &bytes, &split_face_scope(), &frames)
    });
    assert!(matches!(
        result,
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}
#[test]
fn unreadable_temporary_input_slots_do_not_consume_retained_output_budget() {
    let mut bytes = carrier_bytes(false);
    bytes.truncate(217);
    bytes[213..217].copy_from_slice(&128_u32.to_le_bytes());
    bytes.extend_from_slice(&[255; 128]);
    crate::test_support::indexed_header(&mut bytes, *b"257", 55);
    crate::test_support::with_decode_context(|ctx| {
        let before = ctx.retained_bytes_available();
        let carrier = super::super::point_direction::point_direction_carrier_at(
            ctx,
            &bytes,
            120,
            super::super::point_direction::PointDirectionBoundary::Registered(345),
            55,
            1,
        )
        .unwrap()
        .unwrap();
        assert_eq!(carrier.input_count.unwrap().value, 128);
        assert!(carrier.inputs.is_empty());
        assert!(!carrier.inputs_complete);
        assert_eq!(ctx.retained_bytes_available(), before);
    });
}
