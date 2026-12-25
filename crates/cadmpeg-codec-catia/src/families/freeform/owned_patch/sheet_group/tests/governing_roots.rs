// SPDX-License-Identifier: Apache-2.0

pub(super) fn group(reference: u8) -> Vec<u8> {
    let mut payload = vec![0x81, reference, 5, 1];
    for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
        payload.extend(value.to_le_bytes());
    }
    payload.push(3);
    let mut bytes = vec![
        0xb2,
        0x13,
        0x5b,
        u8::try_from(payload.len()).expect("short root"),
        5,
    ];
    bytes.extend(payload);
    bytes
}
