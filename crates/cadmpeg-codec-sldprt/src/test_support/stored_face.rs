// SPDX-License-Identifier: Apache-2.0
//! Synthetic copies of a face as a reference stores them.

use std::io::Write as _;

use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

use super::parasolid::{
    parasolid_with_body, triangle_sheet, Triangle, BODY_SCHEMA, PLAIN_DESCRIPTION,
};

/// A sheet with one flat face that passes through `origin`, in metres. Its
/// normal is +z.
pub(crate) fn flat_sheet(origin: [f64; 3]) -> XtNodes {
    triangle_sheet(&[Triangle::at(10, origin)])
}

/// A sheet with one face on a cylinder.
pub(crate) fn curved_sheet() -> XtNodes {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0; 3]).on_surface(200)]);
    nodes.cylinder(200, [0.0; 3], [0.0, 0.0, 1.0], 0.5, [1.0, 0.0, 0.0]);
    nodes
}

/// The compressed stream of `sheet`, from its magic.
pub(crate) fn compressed(sheet: &XtNodes) -> Vec<u8> {
    let stream = parasolid_with_body(PLAIN_DESCRIPTION, BODY_SCHEMA, &sheet.stream_body());
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&stream).expect("deflate");
    let member = encoder.finish().expect("deflate");
    let word = |length: usize| u32::try_from(length).expect("a short stream").to_le_bytes();
    [
        crate::parasolid::WRAPPED_PAYLOAD_MAGIC.as_slice(),
        &word(stream.len()),
        &word(member.len()),
        &member,
    ]
    .concat()
}

/// The stored copy that holds `stream`, with the two lengths given.
pub(crate) fn stored_with_lengths(stream: &[u8], outer: u32, inner: u32) -> Vec<u8> {
    let mut bytes = vec![0xff; 4];
    for sign in [-1.0_f64, 1.0, 1.0, -1.0] {
        bytes.extend(sign.to_le_bytes());
    }
    bytes.extend(1_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend(outer.to_le_bytes());
    bytes.push(0);
    bytes.extend(inner.to_le_bytes());
    bytes.extend(stream);
    bytes
}

/// The stored copy of the one face of `sheet`.
pub(crate) fn stored(sheet: &XtNodes) -> Vec<u8> {
    let stream = compressed(sheet);
    let inner = u32::try_from(stream.len()).expect("a short stream");
    stored_with_lengths(&stream, inner + 5, inner)
}
