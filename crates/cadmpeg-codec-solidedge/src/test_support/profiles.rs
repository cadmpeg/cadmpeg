// SPDX-License-Identifier: Apache-2.0

use super::part_body;

/// The frame of a synthetic profile: origin, normal `A` and x axis `B`.
pub(crate) struct ProfileFrame {
    pub(crate) origin: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) x_axis: [f64; 3],
}

pub(super) fn put_reals(body: &mut [u8], at: usize, values: &[f64]) {
    // `at` is an object offset and `body` starts after the 8-byte frame.
    for (index, value) in values.iter().enumerate() {
        let start = at - 8 + index * 8;
        body[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
}

pub(super) fn put_words(body: &mut [u8], at: usize, values: &[u32]) {
    for (index, value) in values.iter().enumerate() {
        let start = at - 8 + index * 4;
        body[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
}

/// The body bytes of a `CLSID_JProfileSet` object (§5.1) listing `first` and
/// `second`, with an optional `u32 0` before the trailing list marker.
pub(crate) fn profile_set_body(first: &[u32], second: &[u32], with_zero: bool) -> Vec<u8> {
    const TRAILER: [u8; 20] = [
        0x01, 0x00, 0x00, 0x00, 0x40, 0x11, 0x7d, 0xba, 0x44, 0x76, 0x1b, 0x10, 0xac, 0x07, 0x08,
        0x00, 0x36, 0x01, 0xb1, 0x4e,
    ];
    let mut body = Vec::new();
    body.push(crate::layout::profile_set::MARKER_VALUE);
    body.extend_from_slice(&crate::layout::profile_set::CLASS_VALUE);
    body.extend_from_slice(&u32::try_from(first.len()).unwrap().to_le_bytes());
    for id in first {
        body.extend_from_slice(&id.to_le_bytes());
    }
    body.extend_from_slice(&u32::try_from(second.len()).unwrap().to_le_bytes());
    for id in second {
        body.extend_from_slice(&id.to_le_bytes());
    }
    if with_zero {
        body.extend_from_slice(&0_u32.to_le_bytes());
    }
    body.extend_from_slice(&TRAILER);
    body
}

/// The bytes after the frame of a `CLSID_JProfile` object.
pub(crate) fn profile_body(frame: &ProfileFrame, members: u32, plane: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 304 - 8];
    put_reals(&mut body, 26, &frame.origin);
    put_reals(&mut body, 50, &frame.normal);
    put_reals(&mut body, 74, &frame.x_axis);
    put_words(&mut body, 127, &[members]);
    put_words(&mut body, 292, &[0x10, 0x8000_0000, plane]);
    body
}

/// The bytes after the frame of a `CLSID_JProfile2d` object.
pub(crate) fn profile_2d_body(members: &[u32]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for id in members {
        body.extend_from_slice(&id.to_le_bytes());
    }
    body
}

/// The second member table of a profile-2d object (§5.1), which follows the
/// first one. The table reads with the marker 1.
pub(crate) fn second_member_table(ids: &[u32], marker: u8) -> Vec<u8> {
    let mut table = vec![marker];
    // {44F66D50-4DD1-11CE-BF4E-08003601C72A}
    table.extend_from_slice(b"\x50\x6d\xf6\x44\xd1\x4d\xce\x11\xbf\x4e\x08\x00\x36\x01\xc7\x2a");
    table.extend(profile_2d_body(ids));
    table
}

/// The bytes after the frame of a `CLSID_JMPart` object whose function block
/// stores `profile` at the offset after the function name that `after` gives.
pub(crate) fn part_body_with_profile(function: &str, after: usize, profile: u32) -> Vec<u8> {
    let mut body = part_body(function);
    // The stored profile identifier is `after` bytes past the name's end.
    body.resize(body.len() + after, 0);
    body.extend_from_slice(&profile.to_le_bytes());
    body
}
