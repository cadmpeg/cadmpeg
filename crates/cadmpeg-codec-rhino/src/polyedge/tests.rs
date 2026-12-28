// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use super::{decode, ANONYMOUS};
use crate::chunks::ArchiveVersion;
use crate::test_support::test_archive::class_wrapper;
use crate::test_support::test_dump::crc_chunk;
use crate::test_support::test_dump::{
    object_record_with_payload, point_payload, polyedge_scan_objects, scan_with_objects,
    set_identity, POINT_CLASS, POLYEDGE_SEGMENT_TARGET,
};
use crate::test_support::{integer_option, native_feature, native_option, option_picks};
use crate::wire::Uuid;

fn polyedge_payload_with_domains(edge_domain: [f64; 2], trim_domain: [f64; 2]) -> Vec<u8> {
    let mut segment = 1_i32.to_le_bytes().to_vec();
    segment.extend(0_i32.to_le_bytes());
    segment.extend([0_u8; 15]);
    segment.push(9);
    segment.extend(2_i32.to_le_bytes());
    segment.extend(17_i32.to_le_bytes());
    for value in [
        edge_domain[0],
        edge_domain[1],
        trim_domain[0],
        trim_domain[1],
    ] {
        segment.extend(value.to_le_bytes());
    }
    segment.push(1);
    for value in [10.0_f64, 20.0, 2.0, 6.0] {
        segment.extend(value.to_le_bytes());
    }
    let segment = crc_chunk(ArchiveVersion::V5, ANONYMOUS, &segment);
    let segment_class = [
        0x87, 0x7a, 0xf4, 0x42, 0x1b, 0x5b, 0x31, 0x4e, 0xab, 0x87, 0x46, 0x39, 0xd7, 0x83, 0x25,
        0xd6,
    ];

    let mut payload = vec![0x10];
    payload.extend(1_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend([0_u8; 48]);
    payload.extend(2_i32.to_le_bytes());
    payload.extend(0.0_f64.to_le_bytes());
    payload.extend(10.0_f64.to_le_bytes());
    payload.extend(class_wrapper(segment_class, &segment));
    payload
}

pub(crate) fn polyedge_payload() -> Vec<u8> {
    polyedge_payload_with_domains([0.0, 4.0], [1.0, 3.0])
}

#[test]
fn decodes_persistent_polyedge_segment_construction() {
    let payload = polyedge_payload();
    let decoded = crate::decode::with_expand_bytes(&payload, |expand| {
        decode(
            expand,
            0..payload.len(),
            ArchiveVersion::V8,
            &mut crate::loss::Diagnostics::new(),
        )
    })
    .expect("required invariant");
    assert_eq!(
        decoded
            .parameters
            .iter()
            .map(|value| value.get())
            .collect::<Vec<_>>(),
        [0.0, 10.0]
    );
    assert_eq!(
        decoded.segments[0].reference.object_id,
        Uuid::from_wire(POLYEDGE_SEGMENT_TARGET)
    );
    assert_eq!(decoded.segments[0].reference.component, [2, 17]);
    assert_eq!(
        Some(decoded.segments[0].reference.domains.edge.get()),
        Some([0.0, 4.0])
    );
    assert_eq!(
        Some(decoded.segments[0].reference.domains.trim.get()),
        Some([1.0, 3.0])
    );
    assert!(decoded.segments[0].reversed);
    assert_eq!(decoded.segments[0].domain, [10.0, 20.0]);
    assert_eq!(decoded.segments[0].proxy_domain, [2.0, 6.0]);
}

#[test]
fn polyedge_segment_uuid_resolves_to_the_single_record_that_owns_it() {
    let mut scan = scan_with_objects(&polyedge_scan_objects());
    set_identity(&mut scan, 0, POLYEDGE_SEGMENT_TARGET, "target", None, true);
    let result = crate::decode::decode_for_test(&scan);
    let feature = native_feature(result.ir(), "polyedge_reference");
    assert_eq!(
        native_option(feature, "segment.count"),
        Some(&integer_option(1))
    );
    assert_eq!(
        option_picks(native_option(feature, "segment.0.object")),
        [crate::wire::Uuid::from_wire(POLYEDGE_SEGMENT_TARGET).to_string()]
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::RhinoLossCode::PolyedgeReferencesNotResolved.kind()
    }));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.starts_with("reference.")));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn polyedge_segment_uuid_that_names_no_record_is_charged_and_left_unbound() {
    let scan = scan_with_objects(&polyedge_scan_objects());
    let result = crate::decode::decode_for_test(&scan);
    let charged = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::RhinoLossCode::ReferenceMemberUnresolved.kind())
        .collect::<Vec<_>>();
    assert_eq!(charged.len(), 1);
    assert_eq!(
        charged[0].code,
        crate::loss::RhinoLossCode::ReferenceMemberUnresolved.kind()
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn polyedge_segment_uuid_owned_by_two_records_is_charged_as_ambiguous() {
    let mut objects = polyedge_scan_objects();
    objects.insert(
        1,
        object_record_with_payload(
            ArchiveVersion::V5,
            1,
            POINT_CLASS,
            &point_payload([4.0, 5.0, 6.0]),
        ),
    );
    let mut scan = scan_with_objects(&objects);
    set_identity(&mut scan, 0, POLYEDGE_SEGMENT_TARGET, "first", None, true);
    set_identity(&mut scan, 1, POLYEDGE_SEGMENT_TARGET, "second", None, true);
    let result = crate::decode::decode_for_test(&scan);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::RhinoLossCode::ReferenceMemberAmbiguous.kind() }));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn polyedge_mismatched_parameter_count_is_rejected() {
    let mut segment = 1_i32.to_le_bytes().to_vec();
    segment.extend(0_i32.to_le_bytes());
    segment.extend([0_u8; 15]);
    segment.push(9);
    segment.extend(2_i32.to_le_bytes());
    segment.extend(17_i32.to_le_bytes());
    for value in [0.0_f64, 4.0, 1.0, 3.0] {
        segment.extend(value.to_le_bytes());
    }
    segment.push(1);
    for value in [10.0_f64, 20.0, 2.0, 6.0] {
        segment.extend(value.to_le_bytes());
    }
    let segment = crc_chunk(ArchiveVersion::V5, ANONYMOUS, &segment);
    let segment_class = [
        0x87, 0x7a, 0xf4, 0x42, 0x1b, 0x5b, 0x31, 0x4e, 0xab, 0x87, 0x46, 0x39, 0xd7, 0x83, 0x25,
        0xd6,
    ];
    let mut payload = vec![0x10];
    payload.extend(1_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend([0_u8; 48]);
    // 1 segment requires 2 joint parameters, not 3.
    payload.extend(3_i32.to_le_bytes());
    for value in [0.0_f64, 5.0, 10.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.extend(class_wrapper(segment_class, &segment));

    let objects = vec![object_record_with_payload(
        ArchiveVersion::V5,
        4,
        super::CURVE_CLASS.to_wire(),
        &payload,
    )];
    let scan = scan_with_objects(&objects);
    let result = crate::decode::decode_for_test(&scan);
    assert!(
        !result
            .ir()
            .native
            .namespace_any("rhino")
            .and_then(|ns| ns.arenas().get("features"))
            .is_some_and(|features| !features.is_empty()),
        "polyedge with 1 segment and 3 joint parameters must not be admitted: {:?}",
        result.report().losses
    );
}

#[test]
fn polyedge_nested_segment_checksum_warning_is_reported() {
    let mut payload = polyedge_payload();
    // Flip the last byte of the nested segment class-data chunk's CRC (just before class_end).
    let class_end_len =
        crate::test_support::test_dump::short_chunk(ArchiveVersion::V8, 0x8002_7fff, 0).len();
    let target = payload.len() - class_end_len - 1;
    payload[target] ^= 0x01;
    let objects = vec![object_record_with_payload(
        ArchiveVersion::V5,
        4,
        super::CURVE_CLASS.to_wire(),
        &payload,
    )];
    let scan = scan_with_objects(&objects);
    let result = crate::decode::decode_for_test(&scan);
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::IntegrityFailure.kind()),
        "nested segment wrapper IntegrityFailure warning was discarded: {:?}",
        result.report().losses
    );
}
