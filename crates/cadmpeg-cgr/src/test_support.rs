// SPDX-License-Identifier: Apache-2.0
//! Builders of the representation structures that `docs/formats/cgr.md`
//! describes.

/// The triangle count of [`square_span`].
pub const SQUARE_TRIANGLES: usize = 2;

fn f32s(out: &mut Vec<u8>, values: &[f32]) {
    for value in values {
        out.extend_from_slice(&value.to_le_bytes());
    }
}

/// The node-marker header of a span, up to the representation kind.
fn span_header() -> Vec<u8> {
    let mut out = vec![0x04, 0xfd, 0xff];
    out.resize(32, 0);
    out
}

/// A surface span of a 10 mm square in the XY plane: one four-point strip with
/// +Z normals, one colour, one edge of table rows and one edge of own points.
pub fn square_span(rgba: [u8; 4]) -> Vec<u8> {
    let mut out = span_header();
    out.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
    // Four points, four normals, no per-point values, coordinates stored.
    out.extend_from_slice(&[4, 4, 0, 0, 0, 1]);
    f32s(&mut out, &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
    f32s(&mut out, &[0.0, 10.0, 0.0, 10.0, 10.0, 0.0]);
    // No normal words; four nibbles of code 10, the +Z axis.
    out.extend_from_slice(&[0, 0xaa, 0xaa]);
    f32s(&mut out, &[0.25]);
    out.extend_from_slice(&[0x00, 0x02, 0x02, 0x0a, 1]);
    // One strip of four handles.
    out.extend_from_slice(&[0x01, 0x42, 1, 0xff, 4, 0, 0, 0, 4, 0, 1, 2, 3]);
    let [r, g, b, a] = rgba;
    out.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, a, r, g, b]);
    out.extend_from_slice(&[0x01, 0x01, 2, 0x02, 3, 0, 1, 3, 0x03, 2, 0x01]);
    f32s(&mut out, &[0.0, 0.0, 5.0, 10.0, 0.0, 5.0]);
    out.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
    out
}

/// A surface span of the square of [`square_span`] as one strip, with one edge
/// of table rows. The mode and the indices are in the bit stream. The span
/// starts at a word boundary and uses 22 bits of one word: 1 mode bit, 3 bits
/// for the strip length, 12 bits for four handles and 6 bits for two edge rows.
pub fn packed_span() -> Vec<u8> {
    let mut out = span_header();
    out.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
    out.extend_from_slice(&[4, 0, 0, 0, 0]);
    // One mode bit, 1, then values of 3 bits: length 4, rows 0, 1, 2, 3 and
    // edge rows 0, 1.
    let values: [u32; 7] = [4, 0, 1, 2, 3, 0, 1];
    let word = values
        .iter()
        .zip((1..).step_by(3))
        .fold(1_u32, |word, (value, shift)| word | (value << shift));
    out.extend_from_slice(&word.to_le_bytes());
    f32s(&mut out, &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
    f32s(&mut out, &[0.0, 10.0, 0.0, 10.0, 10.0, 0.0]);
    f32s(&mut out, &[0.25]);
    out.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 1]);
    out.extend_from_slice(&[0x01, 0x42, 1, 0xff, 4, 0, 0, 0]);
    out.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xff, 0xe1, 0xe1, 0xe1]);
    out.extend_from_slice(&[0x01, 0x01, 1, 0x02, 2]);
    out.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
    out
}

/// A span of a representation kind that has no established layout.
pub fn unknown_span() -> Vec<u8> {
    let mut out = span_header();
    out.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x36, 0, 0, 0]);
    out
}

/// A scene tree of one root node that holds `spans` as `3DRep` children.
pub fn tree(visible: bool, spans: &[Vec<u8>]) -> Vec<u8> {
    let mut root = vec![0x04, 0xfd, 0xff];
    root.resize(28, 0);
    root.extend_from_slice(&7_u32.to_le_bytes());
    root.extend_from_slice(&[0, 0, u8::from(visible), 0, 0, 0]);
    root.extend_from_slice(&u32::try_from(spans.len()).unwrap_or(0).to_le_bytes());
    for span in spans {
        root.extend_from_slice(&[0x00, 0x95, 0xff]);
        root.extend_from_slice(&u32::try_from(span.len() + 4).unwrap_or(0).to_le_bytes());
        root.extend_from_slice(span);
    }
    let mut out = vec![0xa3, 0xff];
    out.extend_from_slice(&u32::try_from(root.len() + 4).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&root);
    out
}

/// A `V5_CFV3` container that holds `tree`.
pub fn packed_container(tree: &[u8]) -> Vec<u8> {
    let mut out = b"V5_CFV3\0".to_vec();
    out.resize(64, 0);
    out.extend_from_slice(tree);
    out
}
