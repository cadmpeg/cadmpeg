// SPDX-License-Identifier: Apache-2.0
use super::{derive, CatiaE5NurbsLimitRecord};
use crate::test_support::test_e5::append_nurbs_axis;
use crate::test_support::{test_e5::append_e5_record, with_entity_limit, with_service_context};
use cadmpeg_core::serde_erase::json;

fn curve() -> Vec<u8> {
    let mut payload = vec![0x81, 0x87, 0, 0];
    append_nurbs_axis(&mut payload, 1);
    for coordinate in [0.0_f64, 0.0, 1.0, 1.0] {
        payload.extend_from_slice(&coordinate.to_le_bytes());
    }
    for arc in [1_u16, 1] {
        payload.extend_from_slice(&arc.to_le_bytes());
    }
    for bits in [
        (-0.0_f64).to_bits(),
        1.0_f64.to_bits(),
        0x7ff8_0000_0000_002a,
        f64::INFINITY.to_bits(),
    ] {
        payload.extend_from_slice(&bits.to_le_bytes());
    }
    payload.push(7);
    payload
}

fn surface(mode: u16) -> Vec<u8> {
    let mut payload = vec![0x80];
    append_nurbs_axis(&mut payload, 1);
    append_nurbs_axis(&mut payload, 1);
    payload.extend_from_slice(&mode.to_le_bytes());
    for coordinate in [
        0.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0,
    ] {
        payload.extend_from_slice(&coordinate.to_le_bytes());
    }
    if mode == 1 {
        for weight in [1.0_f64, 2.0, -1.0, 4.0] {
            payload.extend_from_slice(&weight.to_le_bytes());
        }
    }
    for patch in [1_u16, 2, 3, 4] {
        payload.extend_from_slice(&patch.to_le_bytes());
    }
    for bits in 1_u64..=8 {
        payload.extend_from_slice(&bits.to_le_bytes());
    }
    for flag in [5_u16, 6, 7] {
        payload.extend_from_slice(&flag.to_le_bytes());
    }
    for bits in 9_u64..=16 {
        payload.extend_from_slice(&bits.to_le_bytes());
    }
    payload.extend_from_slice(&[8, 9, 10, 11, 12, 13]);
    payload
}

fn frame(class: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    append_e5_record(&mut bytes, class, id, payload);
    bytes
}

#[test]
fn physical_record_ids_do_not_merge_repeated_persistent_ids() {
    let first = frame(0xaa, 7, &curve());
    let mut bytes = first.clone();
    bytes.extend_from_slice(&first);
    let values = with_service_context(|ctx| derive(ctx, &bytes)).unwrap();
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].record_id, 7);
    assert_eq!(values[1].record_id, 7);
    assert_eq!(values[0].id, "catia:e5:nurbs-limits#0");
    assert_eq!(values[1].id, "catia:e5:nurbs-limits#130");
    assert_eq!(values[1].byte_offset, 130);
    assert_eq!(values[0].program, values[1].program);
}

#[test]
fn native_limit_records_charge_entities_before_allocation() {
    let bytes = frame(0xaa, 1, &curve());
    assert!(with_entity_limit(0, |ctx| derive(ctx, &bytes)).is_err());
    assert_eq!(
        with_entity_limit(1, |ctx| derive(ctx, &bytes))
            .unwrap()
            .len(),
        1
    );
    let mut two = bytes.clone();
    two.extend_from_slice(&bytes);
    assert!(with_entity_limit(1, |ctx| derive(ctx, &two)).is_err());
    assert_eq!(
        with_entity_limit(2, |ctx| derive(ctx, &two)).unwrap().len(),
        2
    );
    assert!(with_entity_limit(0, |ctx| derive(ctx, &[]))
        .unwrap()
        .is_empty());
}

#[test]
fn stored_limit_programs_round_trip_exact_raw_bits() {
    let mut bytes = frame(0xaa, 7, &curve());
    bytes.extend(frame(0xe7, 7, &surface(1)));
    let expected = with_service_context(|ctx| derive(ctx, &bytes)).unwrap();
    let wire = json::to_vec(&expected).unwrap();
    let loaded: Vec<CatiaE5NurbsLimitRecord> = json::from_slice(&wire).unwrap();
    assert_eq!(loaded, expected);
    assert_eq!(json::to_vec(&loaded).unwrap(), wire);
    let mut value = json::to_value(&expected[0]).unwrap();
    value["unexpected"] = true.into();
    assert!(json::from_value::<CatiaE5NurbsLimitRecord>(value).is_err());
}

#[test]
fn a_chart_curve_with_a_negative_weight_has_no_limit_entry() {
    let mut payload = curve();
    payload[2] = 1;
    let weights: Vec<u8> = [-1.0_f64, 1.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect();
    let limits_at = payload.len() - 37;
    payload.splice(limits_at..limits_at, weights);
    let bytes = frame(0xaa, 1, &payload);
    assert!(with_service_context(|ctx| derive(ctx, &bytes))
        .unwrap()
        .is_empty());
}
