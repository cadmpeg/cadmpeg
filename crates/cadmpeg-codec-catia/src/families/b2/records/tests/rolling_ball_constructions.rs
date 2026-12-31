// SPDX-License-Identifier: Apache-2.0

fn append_record(bytes: &mut Vec<u8>, family: u8, class: u8, payload: &[u8]) -> usize {
    let pos = bytes.len();
    bytes.extend_from_slice(&[family, 0x03, class]);
    if family == 0xa5 {
        bytes.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    } else {
        bytes.push(u8::try_from(payload.len()).unwrap());
    }
    bytes.push(0x05);
    bytes.extend_from_slice(payload);
    pos
}

fn construction_stream() -> (Vec<u8>, [usize; 6]) {
    let mut bytes = Vec::new();
    let mut positions = [0; 6];
    positions[0] = append_record(&mut bytes, 0xa5, 0x32, &[0x05]);
    positions[1] = append_record(&mut bytes, 0xb2, 0x30, &[0x05]);
    positions[2] = append_record(&mut bytes, 0xb2, 0x30, &[0x05]);
    positions[3] = append_record(&mut bytes, 0xb2, 0x20, &[0x05]);
    positions[4] = append_record(&mut bytes, 0xb2, 0x20, &[0x05]);
    let mut payload = vec![0x85, 0x15, 0x11, 0x0d, 0x09, 0x05, 0x11, 0x05];
    payload.extend_from_slice(&1.0f64.to_le_bytes());
    payload.extend_from_slice(&[0x03, 0x05]);
    payload.extend_from_slice(&0.0f64.to_le_bytes());
    payload.extend_from_slice(&[0x01, 0x05]);
    positions[5] = append_record(&mut bytes, 0xb2, 0x37, &payload);
    (bytes, positions)
}

#[test]
fn rolling_ball_construction_refuses_wrong_target_and_source_gap() {
    let (mut bytes, positions) = construction_stream();
    bytes[positions[5] + 6] = 0x11;
    let records = crate::wire::records::consolidated_records(&bytes);
    assert!(super::super::b2_rolling_ball_constructions_from_records(&bytes, &records).is_empty());

    let (mut bytes, positions) = construction_stream();
    bytes.insert(positions[1], 0);
    let records = crate::wire::records::consolidated_records(&bytes);
    assert!(super::super::b2_rolling_ball_constructions_from_records(&bytes, &records).is_empty());
}

#[test]
fn rolling_ball_construction_references_count_allocation_addresses() {
    let (bytes, positions) = construction_stream();
    let (mut wide, bridge) = (
        bytes[..positions[5]].to_vec(),
        bytes[positions[5]..].to_vec(),
    );
    wide.extend(crate::test_support::test_b2::b2_frame_advancing(
        0x19,
        2,
        &[0x05],
    ));
    let at = wide.len();
    wide.extend(bridge);
    // The five backward distances each count the two addresses of the wider frame.
    let payload = at + 5;
    wide[payload + 1..payload + 6].copy_from_slice(&[0x1d, 0x19, 0x15, 0x11, 0x0d]);
    let records = crate::wire::records::consolidated_records(&wide);
    let found = super::super::b2_rolling_ball_constructions_from_records(&wide, &records);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].carrier_pos, positions[0]);
    assert_eq!(
        found[0].support_surface_positions,
        [positions[1], positions[2]]
    );
    assert_eq!(
        found[0].support_pcurve_positions,
        [positions[3], positions[4]]
    );
}

#[test]
fn rolling_ball_construction_accepts_terminal_control_05() {
    let (mut bytes, _) = construction_stream();
    let last = bytes.len() - 2;
    assert_eq!(bytes[last], 0x01);
    bytes[last] = 0x05;
    let records = crate::wire::records::consolidated_records(&bytes);
    let found = super::super::b2_rolling_ball_constructions_from_records(&bytes, &records);
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].terminal_control,
        super::super::CatiaOwnerChartTerminalControl::Control05
    );
}
