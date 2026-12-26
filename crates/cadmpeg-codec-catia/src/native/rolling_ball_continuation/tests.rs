use super::{derive, CatiaRollingBallContinuation};
use crate::test_support::test_rolling_ball_continuation::{fixture, TailForm};
use cadmpeg_core::serde_erase::json;

fn decode(bytes: &[u8]) -> Vec<CatiaRollingBallContinuation> {
    let records = crate::wire::records::consolidated_records(bytes);
    crate::test_support::with_service_context(|ctx| derive(ctx, bytes, &records))
        .expect("continuation admission")
}

fn set_word(bytes: &mut [u8], offset: usize, value: f64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn continuation_rejects_nonfinite_disordered_and_inconsistent_limits() {
    let (base, tail) = fixture(2, false, TailForm::Absent87);
    for (offset, value) in [
        (12, f64::NAN),
        (20, 0.0),
        (28, f64::INFINITY),
        (tail, 0.75),
        (tail + 8, 2.0),
        (tail + 16, 2.0),
        (tail + 32, 3.0),
        (tail + 41, 0.5),
        (tail + 49, 1.5),
        (tail + 63, -1.0),
        (tail + 71, 2.0),
        (tail + 79, 3.0),
    ] {
        let mut bytes = base.clone();
        set_word(&mut bytes, offset, value);
        assert!(decode(&bytes).is_empty(), "invalid word at {offset}");
    }
    let mut bytes = base;
    bytes[tail + crate::layout::rolling_ball_tail_prefix::CONTROL] = 1;
    assert!(decode(&bytes).is_empty());
}

#[test]
fn continuation_wire_authenticates_every_redundant_word_and_offset() {
    let (bytes, _) = fixture(2, false, TailForm::Explicit);
    let row = decode(&bytes).remove(0);
    let wire = json::to_value(&row).expect("wire");
    assert_eq!(
        json::from_value::<CatiaRollingBallContinuation>(wire.clone()).expect("checked wire"),
        row
    );
    for field in [
        "site_count",
        "tail_offset",
        "reference_scalar_bits",
        "reference_scalar_repeat_bits",
        "raw_control",
    ] {
        let mut invalid = wire.clone();
        invalid[field] = cadmpeg_core::json!(0);
        assert!(
            json::from_value::<CatiaRollingBallContinuation>(invalid).is_err(),
            "{field}"
        );
    }
    for field in [
        "current_u_bits",
        "current_v_bits",
        "maximal_u_bits",
        "maximal_v_bits",
    ] {
        for slot in 0..2 {
            let mut invalid = wire.clone();
            let actual = invalid[field][slot].as_u64().expect("word");
            invalid[field][slot] = cadmpeg_core::json!(actual ^ 1);
            assert!(json::from_value::<CatiaRollingBallContinuation>(invalid).is_err());
        }
    }
    for field in [
        "values_bits",
        "first_derivative_bits",
        "second_derivative_bits",
    ] {
        let mut invalid = wire.clone();
        invalid["scalar_jet"][field][0] = cadmpeg_core::json!(0);
        assert!(json::from_value::<CatiaRollingBallContinuation>(invalid).is_err());
    }
    for field in ["terminal", "kind", "header_token", "payload"] {
        let mut invalid = wire.clone();
        match field {
            "terminal" => invalid["scalar_jet"][field] = cadmpeg_core::json!(0),
            "kind" => invalid["scalar_jet"] = cadmpeg_core::json!({"kind":"absent"}),
            "header_token" => invalid["frame"][field] = cadmpeg_core::json!(256),
            "payload" => invalid["frame"][field] = cadmpeg_core::json!(""),
            _ => panic!("unexpected branch"),
        }
        assert!(json::from_value::<CatiaRollingBallContinuation>(invalid).is_err());
    }
}

#[test]
fn continuation_source_indices_keep_logical_and_physical_frame_identity() {
    let (frame, _) = fixture(2, false, TailForm::Absent79);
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
    crate::native::test_only::test_load::validate_rolling_ball_continuations(&rows)
        .expect("strict source order");
}

#[test]
fn continuation_spanning_frame_stays_source_only() {
    let (frame, _) = fixture(2, false, TailForm::Absent79);
    let mut bytes = vec![0xa5, 3, 0x24, 0, 0, 0, 0, 5];
    bytes.extend_from_slice(&frame);
    let split = 20;
    let records = crate::wire::records::consolidated_records_in_range_sources(
        &bytes,
        [vec![0..split, split..bytes.len()]],
    );
    assert!(records
        .iter()
        .any(|r| r.class() == 0x32 && r.range().is_none()));
    let rows = crate::test_support::with_service_context(|ctx| derive(ctx, &bytes, &records))
        .expect("bounded admission");
    assert!(rows.is_empty());
}
