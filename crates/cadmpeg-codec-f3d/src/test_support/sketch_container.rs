// SPDX-License-Identifier: Apache-2.0
//! Records of a sketch container.

use super::{indexed_header, lp_ascii, lp_utf16, push_reference_u64};

/// A turn of 180 degrees about the x axis and a shift, row-major.
pub(crate) const HALF_TURN: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 5.0],
    [0.0, -1.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 2.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// The type version of a sketch container.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ContainerVersion {
    V15,
    V16,
    V18,
}

/// The primary record of the sketch container `index` and the header of its
/// Geometry member. `component` is the component placement, `None` for the
/// identity.
pub(crate) fn sketch_container(
    version: ContainerVersion,
    index: u32,
    component: Option<[[f64; 4]; 4]>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", index);
    if version == ContainerVersion::V18 {
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        lp_ascii(&mut bytes, "EntityGenesis");
        lp_ascii(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&2u64.to_le_bytes());
        lp_utf16(&mut bytes, &format!("0_{index}"));
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    bytes.extend_from_slice(&7u64.to_le_bytes());
    let markers = match version {
        ContainerVersion::V15 => [false, false],
        ContainerVersion::V16 => [true, false],
        ContainerVersion::V18 => [true, true],
    };
    for (marked, members) in markers.into_iter().zip([&[61, 62][..], &[63]]) {
        if marked {
            bytes.push(1);
        }
        reference_run(&mut bytes, members);
    }
    bytes.push(0);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&6u32.to_le_bytes());
    bytes.push(0);
    bytes.push(u8::from(component.is_none()));
    for value in component.iter().flatten().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    reference_run(&mut bytes, &[64]);
    bytes.push(0);
    bytes.push(1);
    push_reference_u64(&mut bytes, 65);
    bytes.push(0);
    if version != ContainerVersion::V18 {
        lp_utf16(&mut bytes, "11111111-2222-3333-4444-555555555555");
    }
    bytes.extend_from_slice(&[0, 1, 1]);
    indexed_header(&mut bytes, *b"301", index);
    bytes
}

fn reference_run(bytes: &mut Vec<u8>, members: &[u64]) {
    let count = u32::try_from(members.len()).expect("a short run");
    bytes.extend_from_slice(&count.to_le_bytes());
    for member in members {
        push_reference_u64(bytes, *member);
    }
}
