// SPDX-License-Identifier: Apache-2.0
//! Synthetic scene trees of `MainDataStream`.

/// A `BagRep` header that lists `child_count` children.
pub(crate) fn build_bagrep_header(ident: u32, flag: u8, vis_byte: u8, child_count: u32) -> Vec<u8> {
    let mut out = vec![0x00, flag, 0x04, 0x04, 0xfd, 0xff];
    out.extend(1_u32.to_be_bytes());
    out.extend([0_u8; 21]);
    out.extend(ident.to_le_bytes());
    out.extend([0xff, 0x03]);
    out.extend([vis_byte, 0x00, 0x00, 0xff]);
    out.extend(child_count.to_le_bytes());
    out
}

/// A representation span with `fbb_count` face rows.
pub(crate) fn build_rep95_leaf(cgm_slot: u32, fbb_count: usize) -> Vec<u8> {
    let mut inner = vec![0x00, 0x30, 0x04, 0x04, 0xfd, 0xff];
    inner.extend(1_u32.to_be_bytes());
    inner.extend([0_u8; 21]);
    inner.extend(cgm_slot.to_le_bytes());
    inner.extend([0xff, 0xff, 0x02, 0x00]);
    for _ in 0..fbb_count {
        inner.extend([0x30, 0x04, 0x04, 0xff, 0xff, 0x80, 0x80, 0x80]);
    }
    inner.push(0x00);
    let rlen = u32::try_from(4 + inner.len()).expect("u32");
    let mut out = vec![0x00, 0x95, 0xff];
    out.extend(rlen.to_le_bytes());
    out.extend(inner);
    out
}

/// A `MainDataStream` that opens with `body`.
pub(crate) fn mds_from_body(body: Vec<u8>) -> Vec<u8> {
    let mut mds = vec![0xa3, 0xff];
    let total = u32::try_from(4 + body.len()).expect("u32");
    mds.extend(total.to_le_bytes());
    mds.extend(body);
    mds
}

/// A node of `entity` with its children, and the bytes that end the tree after
/// a root node.
pub(crate) fn scene_node(entity: u32, shown: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let count = u32::try_from(children.len()).expect("bounded child count");
    let mut node = build_bagrep_header(entity, 0x30, u8::from(shown), count);
    for child in children {
        if child.get(1) != Some(&0x95) {
            node.extend([0x00, 0x62]);
        }
        node.extend(child);
    }
    node
}

/// The offset of the first face row of each representation span.
pub(crate) fn face_starts(mds: &[u8]) -> Vec<usize> {
    let row = [0x30, 0x04, 0x04, 0xff, 0xff, 0x80, 0x80, 0x80];
    let rows = (0..mds.len())
        .filter(|at| mds[*at..].starts_with(&row))
        .collect::<Vec<_>>();
    rows.iter()
        .copied()
        .filter(|at| !rows.contains(&at.wrapping_sub(row.len())))
        .collect()
}
