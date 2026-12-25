use super::{derive, CatiaConsolidatedFourReferenceEdge};
use cadmpeg_core::serde_erase::json;

fn framed(width: u8, flag: u8, header: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![
        0xb1 + width,
        flag,
        0x5e,
        u8::try_from(payload.len()).expect("payload"),
    ];
    bytes.extend_from_slice(&header.to_le_bytes()[..usize::from(width)]);
    bytes.extend_from_slice(payload);
    bytes
}

fn decode(bytes: &[u8]) -> Vec<CatiaConsolidatedFourReferenceEdge> {
    let records = crate::wire::records::consolidated_records(bytes);
    crate::test_support::with_service_context(|ctx| derive(ctx, bytes, &records))
        .expect("four-reference admission")
}

#[test]
fn wire_self_consistency_checks_all_derived_fields() {
    let row = decode(&framed(1, 131, 5, &[9, 15, 7, 11, 0x21])).remove(0);
    let wire = json::to_value(&row).expect("wire");
    assert_eq!(
        json::from_value::<CatiaConsolidatedFourReferenceEdge>(wire.clone()).expect("checked wire"),
        row
    );
    for slot in 0..4 {
        for field in ["value", "encoding"] {
            let mut invalid = wire.clone();
            invalid["operands"][slot][field] = if field == "value" {
                cadmpeg_core::json!(63)
            } else {
                cadmpeg_core::json!("selector2")
            };
            assert!(json::from_value::<CatiaConsolidatedFourReferenceEdge>(invalid).is_err());
        }
    }
    for field in [
        "terminal",
        "terminal_value",
        "terminal_encoding",
        "payload",
        "header_token",
    ] {
        let mut invalid = wire.clone();
        match field {
            "terminal" => invalid[field] = cadmpeg_core::json!(0x22),
            "terminal_value" => invalid[field] = cadmpeg_core::json!(0),
            "terminal_encoding" => invalid[field] = cadmpeg_core::json!("selector2"),
            "payload" => invalid["frame"][field] = cadmpeg_core::json!("090f070b26"),
            "header_token" => invalid["frame"][field] = cadmpeg_core::json!(256),
            _ => panic!("unexpected branch"),
        }
        assert!(json::from_value::<CatiaConsolidatedFourReferenceEdge>(invalid).is_err());
    }
}

#[test]
fn bounded_sources_keep_logical_offsets_and_physical_frame_identity() {
    let frame = framed(1, 3, 5, &[9, 15, 7, 11, 0x21]);
    let (bytes, second, records) = crate::test_support::two_bounded_frame_sources(&frame);
    let rows = crate::test_support::with_service_context(|ctx| derive(ctx, &bytes, &records))
        .expect("source admission");
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[0].source_index,
            rows[0].source_offset,
            rows[0].frame.pos
        ),
        (0, 0, 3)
    );
    assert_eq!(
        (
            rows[1].source_index,
            rows[1].source_offset,
            rows[1].frame.pos
        ),
        (1, 0, u64::try_from(second).expect("offset"))
    );
    crate::native::test_only::test_load::validate_four_reference_edges(&rows)
        .expect("source identity order");
}

#[test]
fn spanning_frame_preserves_ordinal_accounting_without_typed_admission() {
    let mut bytes = vec![0xb2, 3, 0x24, 0, 5];
    bytes.extend_from_slice(&framed(1, 3, 5, &[9, 15, 7, 11, 0x21]));
    let split = 9;
    let records = crate::wire::records::consolidated_records_in_range_sources(
        &bytes,
        [vec![0..split, split..bytes.len()]],
    );
    assert!(records
        .iter()
        .any(|r| r.class() == 0x5e && r.range().is_none()));
    let rows = crate::test_support::with_service_context(|ctx| derive(ctx, &bytes, &records))
        .expect("bounded admission");
    assert!(rows.is_empty());
}
