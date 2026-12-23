// SPDX-License-Identifier: Apache-2.0

fn b2_frame(class: u8, token: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![
        0xb2,
        0x03,
        class,
        u8::try_from(payload.len()).unwrap(),
        token,
    ];
    out.extend_from_slice(payload);
    out
}

fn a5_frame(class: u8, token: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0xa5, 0x03, class];
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    out.push(token);
    out.extend_from_slice(payload);
    out
}

fn u32_bilinear_patch() -> Vec<u8> {
    let mut payload = Vec::new();
    for _ in 0..2 {
        payload.extend_from_slice(&1_u32.to_le_bytes());
        payload.extend_from_slice(&2_u32.to_le_bytes());
        payload.push(0x04);
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        payload.extend_from_slice(&1.0_f64.to_le_bytes());
        payload.push(0x01);
    }
    payload.extend_from_slice(&0_u16.to_le_bytes());
    for point in [
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
    ] {
        for value in point {
            payload.extend_from_slice(&f64::to_le_bytes(value));
        }
    }
    let mut tail = vec![0_u8; 152];
    tail[0..2].copy_from_slice(&1_u16.to_le_bytes());
    tail[2..4].copy_from_slice(&1_u16.to_le_bytes());
    tail[4..6].copy_from_slice(&1_u16.to_le_bytes());
    tail[6..8].copy_from_slice(&1_u16.to_le_bytes());
    for (index, value) in [0.0_f64, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0]
        .into_iter()
        .enumerate()
    {
        tail[8 + index * 8..16 + index * 8].copy_from_slice(&value.to_le_bytes());
    }
    tail[148..152].copy_from_slice(&[0xfe, 0xff, 0xfe, 0xff]);
    payload.extend_from_slice(&tail);
    payload
}

fn uv_line_payload(support_ref: u8) -> Vec<u8> {
    let mut out = vec![support_ref, 0x00, 0x00];
    for v in [0.0_f64, 0.0, 1.0, 0.0, 0.0, 1.0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn compact_ref(distance: u32) -> u8 {
    u8::try_from(distance * 4 + 1).expect("compact backward distance")
}

fn u32_rolling_ball_jet(explicit_multiplicities: bool) -> Vec<u8> {
    let count = 2_u32;
    let mut payload = Vec::new();
    payload.extend_from_slice(&count.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&count.to_le_bytes());
    payload.push(0x04);
    for knot in [0.0_f64, 1.0] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    if explicit_multiplicities {
        payload.push(0x00);
        payload.extend_from_slice(&6_u32.to_le_bytes());
        payload.extend_from_slice(&6_u32.to_le_bytes());
    } else {
        payload.push(0x01);
    }
    let site = [
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
    ];
    for block in 0..3 {
        for _ in 0..count {
            let values = if block == 0 { site } else { [0.0; 10] };
            for value in values {
                payload.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
    // The U and V limits, and the V at the second rail.
    for value in [0.0_f64, 1.0, 0.0, 2.0, 2.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload
}

mod journal_bind;
mod surface_decode;
