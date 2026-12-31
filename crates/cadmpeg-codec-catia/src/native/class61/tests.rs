use super::{records, CatiaConsolidatedClass61Record};
use crate::families::b2::records::singleton_face_orientation_bit;
use cadmpeg_core::serde_erase::json;

fn framed(payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![
        0xb2,
        0x03,
        0x61,
        u8::try_from(payload.len()).expect("B payload"),
        0x05,
    ];
    bytes.extend_from_slice(payload);
    bytes
}

fn decode(bytes: &[u8]) -> Vec<CatiaConsolidatedClass61Record> {
    let frames = crate::wire::records::consolidated_records(bytes);
    crate::test_support::with_service_context(|ctx| records(ctx, bytes, &frames))
        .expect("service roster admission")
}

#[test]
fn singleton_face_orientation_requires_one_member_and_control_three() {
    for (packed, expected) in [(0x03, false), (0x13, true)] {
        let bytes = framed(&[0x81, 0x03, 0x00, packed, 0x03]);
        let rows = crate::wire::records::consolidated_records(&bytes);
        assert_eq!(
            singleton_face_orientation_bit(&bytes, &rows[0]),
            Some(expected)
        );
    }
    let bytes = framed(&[0x81, 0x03, 0x00, 0x01, 0x03]);
    let rows = crate::wire::records::consolidated_records(&bytes);
    assert_eq!(singleton_face_orientation_bit(&bytes, &rows[0]), None);
}

#[test]
fn maximum_count_uses_seventeen_packed_bytes_without_integer_truncation() {
    let mut payload = vec![0xff];
    payload.extend(std::iter::repeat_n(3, 127));
    payload.extend(std::iter::repeat_n(0xff, 16));
    payload.extend_from_slice(&[7, 3]);
    let rows = decode(&framed(&payload));
    let [row] = rows.as_slice() else {
        panic!("one maximal counted roster")
    };
    assert_eq!(row.members.len(), 127);
    assert_eq!(row.roster_control, 15);
    assert!(row
        .members
        .iter()
        .all(|m| m.value == 0 && m.orientation_bit));
}

#[test]
fn wire_rejects_fields_that_disagree_with_retained_bytes() {
    let rows = decode(&framed(&[0x81, 3, 0x13, 3]));
    let wire = json::to_value(&rows[0]).expect("roster wire");
    for field in ["zero_prefix", "roster_control", "value", "orientation_bit"] {
        let mut invalid = wire.clone();
        match field {
            "zero_prefix" => invalid[field] = cadmpeg_core::json!(true),
            "roster_control" => invalid[field] = cadmpeg_core::json!(1),
            "value" => invalid["members"][0][field] = cadmpeg_core::json!(1),
            "orientation_bit" => invalid["members"][0][field] = cadmpeg_core::json!(false),
            _ => panic!("unexpected branch"),
        }
        assert!(json::from_value::<CatiaConsolidatedClass61Record>(invalid).is_err());
    }
    assert_eq!(
        json::from_value::<CatiaConsolidatedClass61Record>(wire).expect("checked roster wire"),
        rows[0]
    );
}

#[test]
fn rosters_preserve_logical_order_across_reordered_extents() {
    let first = framed(&[0x81, 3, 0x13, 3]);
    let second = framed(&[0x81, 3, 0, 0x13, 3]);
    let mut bytes = first.clone();
    bytes.extend_from_slice(&second);
    let native = crate::test_support::with_service_context(|ctx| {
        let sources = [vec![
            crate::wire::records::SourceExtent::within(&bytes, first.len(), bytes.len())
                .expect("second physical extent"),
            crate::wire::records::SourceExtent::within(&bytes, 0, first.len())
                .expect("first physical extent"),
        ]];
        crate::native::CatiaNative::decode_with_record_sources(
            ctx,
            &bytes,
            &crate::legacy_entity::restatement::DesignSource::new(ctx, &bytes, &[], None)?,
            &sources,
            &[],
            (
                &crate::families::consolidated::records::EdgeBlockCache::default(),
                None,
            ),
            &mut crate::nurbs::LaneRefusals::new(),
        )
    })
    .expect("logical source admission");
    let rows = &native.consolidated_class61_records;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].frame.pos,
        u64::try_from(first.len()).expect("offset")
    );
    assert_eq!(rows[1].frame.pos, 0);
    assert_eq!(rows[0].source_offset, 0);
    assert_eq!(
        rows[1].source_offset,
        u64::try_from(second.len()).expect("source offset")
    );
    assert!(rows[0].zero_prefix);
    assert!(!rows[1].zero_prefix);
    crate::test_support::assert_native_round_trip(&native);
}
