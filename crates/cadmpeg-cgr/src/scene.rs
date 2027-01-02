// SPDX-License-Identifier: Apache-2.0
//! The containers that hold scene trees, and every tessellated span in them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{index_from_u32, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;

use crate::directory::{
    parse_cfv3_directory, parse_directory, reconstruct_stream, unique_largest_descriptor,
    StreamDirectory,
};
use crate::mesh::{self, Mesh, Packed, UnreadReason};
use crate::tree::{self, MESH_SPAN};

/// The magic of the container with a `CATIA_V5 CB0001` directory.
pub const CFV2_MAGIC: &[u8] = b"V5_CFV2\0";
/// The magic of the container that stores packed-index representations.
pub const CFV3_MAGIC: &[u8] = b"V5_CFV3\0";
/// The primary scene-tree stream inside a `V5_CFV3` directory.
const SKELETON_STREAM: &str = "Skeleton";
/// Streams that can start a scene tree or a nested store.
const TREE_STREAMS: [&str; 2] = ["SceneGraph", "MainDataStream"];
/// The stream of exact surfaces.
const EXACT_STREAM: &str = "SurfacicReps";
/// Maximum nesting of stores.
// resource-cap: MAX_STORE_DEPTH = 2
const MAX_STORE_DEPTH: usize = 4;

/// One mesh with the scene-tree state of the node that holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneMesh {
    /// Whether the scene tree shows the node.
    pub visible: bool,
    /// The node's entity identifier.
    pub entity_id: u32,
    /// The span's content.
    pub mesh: Mesh,
}

/// Structures of one sort that were counted but not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    /// Number of structures.
    pub count: usize,
    /// Their bytes.
    pub bytes: usize,
}

impl Tally {
    fn add(&mut self, bytes: usize) {
        add_to(&mut self.count, 1);
        add_to(&mut self.bytes, bytes);
    }

    fn merge(&mut self, other: Self) {
        add_to(&mut self.count, other.count);
        add_to(&mut self.bytes, other.bytes);
    }
}

pub(crate) fn add_to(counter: &mut usize, amount: usize) {
    if let Some(next) = counter.checked_add(amount) {
        *counter = next;
    }
}

/// Every representation of one container.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    /// Decoded spans in stream order.
    pub meshes: Vec<SceneMesh>,
    /// What the container holds and what was not read.
    pub summary: Summary,
}

/// The counts of one container, or of several added together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Scene trees found.
    pub trees: usize,
    /// Tree nodes read.
    pub nodes: usize,
    /// Nodes that their own visibility byte hides.
    pub hidden_nodes: usize,
    /// Tessellation spans that yield no mesh, by reason.
    pub unread: BTreeMap<UnreadReason, Tally>,
    /// Representation spans of other opcodes, by opcode.
    pub other_spans: BTreeMap<u8, Tally>,
    /// Exact surface data, which this reader does not decode.
    pub exact: Tally,
    /// Places where a tree walk or a directory could not continue.
    pub stopped: usize,
    /// Whether a walk reached its depth, child or work bound.
    pub capped: bool,
    /// Meshes whose face colours were not read.
    pub colors_unread: usize,
    /// Meshes whose stored normals were not read.
    pub normals_unread: usize,
    /// Meshes whose edges were not read.
    pub edges_unread: usize,
    /// Meshes that store per-point values with no established meaning.
    pub point_values: usize,
}

impl Summary {
    /// Adds the counts of `other`.
    pub fn add(&mut self, other: &Self) {
        let add = add_to;
        add(&mut self.trees, other.trees);
        add(&mut self.nodes, other.nodes);
        add(&mut self.hidden_nodes, other.hidden_nodes);
        add(&mut self.stopped, other.stopped);
        add(&mut self.colors_unread, other.colors_unread);
        add(&mut self.normals_unread, other.normals_unread);
        add(&mut self.edges_unread, other.edges_unread);
        add(&mut self.point_values, other.point_values);
        self.capped |= other.capped;
        self.exact.merge(other.exact);
        for (reason, tally) in &other.unread {
            self.unread.entry(*reason).or_default().merge(*tally);
        }
        for (opcode, tally) in &other.other_spans {
            self.other_spans.entry(*opcode).or_default().merge(*tally);
        }
    }
}

/// Reads every scene tree of the container `data`. Data that is not one of
/// the two containers yields an empty scene.
pub fn read(ctx: &DecodeContext<'_>, data: &[u8], work: &WorkBudget) -> Result<Scene, CodecError> {
    let mut scene = Scene::default();
    if data.starts_with(CFV2_MAGIC) {
        store(ctx, data, 0, work, &mut scene)?;
    } else if data.starts_with(CFV3_MAGIC) {
        packed(ctx, data, work, &mut scene)?;
    }
    Ok(scene)
}

/// Reads every scene tree of a `V5_CFV2` container whose outer directory has
/// already been parsed.
pub fn read_in_directory(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    directory: &StreamDirectory,
    work: &WorkBudget,
) -> Result<Scene, CodecError> {
    let mut scene = Scene::default();
    walk_directory(ctx, data, directory, 0, work, &mut scene)?;
    Ok(scene)
}

fn store(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    depth: usize,
    work: &WorkBudget,
    scene: &mut Scene,
) -> Result<(), CodecError> {
    let Some(directory) = parse_directory(data, 0, work, &mut Vec::new()) else {
        add_to(&mut scene.summary.stopped, 1);
        return Ok(());
    };
    walk_directory(ctx, data, &directory, depth, work, scene)
}

fn walk_directory(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    directory: &StreamDirectory,
    depth: usize,
    work: &WorkBudget,
    scene: &mut Scene,
) -> Result<(), CodecError> {
    scene.summary.capped |= directory.capped;
    if let Some(exact) = unique_largest_descriptor(directory, EXACT_STREAM) {
        if exact.logical_len > 0 {
            scene.summary.exact.add(index_from_u32(exact.logical_len));
        }
    }
    for name in TREE_STREAMS {
        let Some(descriptor) = unique_largest_descriptor(directory, name) else {
            continue;
        };
        let stream = reconstruct_stream(ctx, data, descriptor, directory.base)?;
        if stream.starts_with(CFV2_MAGIC) {
            match depth
                .checked_add(1)
                .filter(|depth| *depth < MAX_STORE_DEPTH)
            {
                Some(depth) => store(ctx, &stream, depth, work, scene)?,
                None => scene.summary.capped = true,
            }
        } else if let Some(root) = tree::root_offset(&stream) {
            append_tree(ctx, &stream, root, None, work, scene)?;
        }
    }
    Ok(())
}

/// The trees of a `V5_CFV3` container. When a `V5_CFV3` directory is present,
/// its `Skeleton` logical stream is reconstructed from its extents and walked.
/// Containers without a directory fall back to scanning `A3 FF u32le length`
/// trees and then the first `62` node.
fn packed(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    work: &WorkBudget,
    scene: &mut Scene,
) -> Result<(), CodecError> {
    let mut indices = Packed::default();
    if let Some(directory) = parse_cfv3_directory(data, work) {
        scene.summary.capped |= directory.capped;
        if let Some(exact) = unique_largest_descriptor(&directory, EXACT_STREAM) {
            if exact.logical_len > 0 {
                scene.summary.exact.add(index_from_u32(exact.logical_len));
            }
        }
        let Some(skeleton) = unique_largest_descriptor(&directory, SKELETON_STREAM) else {
            add_to(&mut scene.summary.stopped, 1);
            return Ok(());
        };
        let stream = reconstruct_stream(ctx, data, skeleton, 0)?;
        let Some(root) = tree::root_offset(&stream) else {
            add_to(&mut scene.summary.stopped, 1);
            return Ok(());
        };
        append_tree(ctx, &stream, root, Some(&mut indices), work, scene)?;
        return Ok(());
    }
    // A header that declares any directory offset or length must not fall back
    // to scanning raw bytes inside the container.
    if let (Some(dir_off), Some(dir_len)) = (View::u32_be_at(data, 8), View::u32_be_at(data, 12)) {
        if dir_off != 0 || dir_len != 0 {
            add_to(&mut scene.summary.stopped, 1);
            return Ok(());
        }
    }
    let mut from = CFV3_MAGIC.len();
    while let Some(found) = data.get(from..).and_then(|rest| find(rest, &[0xa3, 0xff])) {
        let Some(at) = from.checked_add(found) else {
            break;
        };
        let end = at
            .checked_add(2)
            .and_then(|length_at| View::u32_le_at(data, length_at))
            .and_then(|length| at.checked_add(2)?.checked_add(index_from_u32(length)));
        let stream = end
            .and_then(|end| data.get(at..end))
            .filter(|stream| tree::marker(stream, 6, 8).is_some());
        let step = match stream {
            Some(stream) => {
                append_tree(ctx, stream, 6, Some(&mut indices), work, scene)?;
                stream.len()
            }
            None => 2,
        };
        let Some(next) = at.checked_add(step) else {
            break;
        };
        from = next;
    }
    if scene.summary.trees == 0 {
        if let Some(at) = first_node(data) {
            if let Some(stream) = data.get(at..) {
                append_tree(ctx, stream, 2, Some(&mut indices), work, scene)?;
            }
        }
    }
    Ok(())
}

/// The offset of the `62 00` or `62 FF` root node that precedes the first node
/// marker in a directory-less `V5_CFV3` container.
fn first_node(data: &[u8]) -> Option<usize> {
    let body = data.get(CFV3_MAGIC.len()..)?;
    let mark = CFV3_MAGIC
        .len()
        .checked_add(tree::marker(body, 0, body.len())?)?;
    let from = mark
        .checked_sub(9)
        .unwrap_or(CFV3_MAGIC.len())
        .max(CFV3_MAGIC.len());
    let to = mark.checked_sub(1)?;
    (from..to).find(|&at| matches!(data.get(at..), Some([0x62, 0x00 | 0xff, ..])))
}

fn append_tree(
    ctx: &DecodeContext<'_>,
    stream: &[u8],
    root: usize,
    mut packed: Option<&mut Packed>,
    work: &WorkBudget,
    scene: &mut Scene,
) -> Result<(), CodecError> {
    let walked = tree::walk(stream, root, work);
    add_to(&mut scene.summary.trees, 1);
    add_to(&mut scene.summary.nodes, walked.nodes);
    add_to(&mut scene.summary.hidden_nodes, walked.hidden_nodes);
    add_to(
        &mut scene.summary.stopped,
        usize::from(walked.stopped.is_some()),
    );
    scene.summary.capped |= walked.capped;
    for span in walked.spans {
        if span.opcode != MESH_SPAN {
            scene
                .summary
                .other_spans
                .entry(span.opcode)
                .or_default()
                .add(span.body.len());
            continue;
        }
        match mesh::decode(ctx, stream, span.body, packed.as_deref_mut(), work)? {
            Ok(mesh) => {
                let summary = &mut scene.summary;
                for (count, present) in [
                    (&mut summary.colors_unread, mesh.colors_unread),
                    (&mut summary.normals_unread, mesh.normals_unread),
                    (&mut summary.edges_unread, mesh.edges_unread > 0),
                    (&mut summary.point_values, mesh.attributes > 0),
                ] {
                    add_to(count, usize::from(present));
                }
                if mesh.exact_bytes > 0 {
                    scene.summary.exact.add(mesh.exact_bytes);
                }
                scene.meshes.push(SceneMesh {
                    visible: span.visible,
                    entity_id: span.entity_id,
                    mesh,
                });
            }
            Err(unread) => scene
                .summary
                .unread
                .entry(unread.reason)
                .or_default()
                .add(unread.bytes),
        }
    }
    // A walk that ends early may pass over spans that hold indices.
    if walked.stopped.is_some() || walked.capped {
        if let Some(packed) = packed {
            packed.lose();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::test_support::service_decode_context;
    use cadmpeg_core::decode::WorkBudget;

    use crate::directory::parse_cfv3_directory;
    use crate::mesh::{Polyline, UnreadReason};
    use crate::test_support::{packed_container, packed_span, square_span, tree, unknown_span};

    use super::{packed, Scene};

    fn read_packed(data: &[u8]) -> Scene {
        let ctx = service_decode_context();
        let mut scene = Scene::default();
        packed(&ctx, data, &WorkBudget::new(1 << 16), &mut scene).expect("read packed");
        scene
    }

    struct BitWriter {
        words: Vec<u32>,
        cur: u64,
        held: u32,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                words: Vec::new(),
                cur: 0,
                held: 0,
            }
        }

        fn push(&mut self, value: u32, width: u32) {
            self.cur |= u64::from(value) << self.held;
            self.held += width;
            while self.held >= 32 {
                self.words
                    .push(u32::try_from(self.cur & u64::from(u32::MAX)).expect("u32"));
                self.cur >>= 32;
                self.held -= 32;
            }
        }

        fn finish(mut self) -> Vec<u32> {
            if self.held > 0 {
                self.words
                    .push(u32::try_from(self.cur & u64::from(u32::MAX)).expect("u32"));
            }
            self.words
        }
    }

    fn f32s(out: &mut Vec<u8>, values: &[f32]) {
        for value in values {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }

    fn push_cfv3_entry(
        dir: &mut Vec<u8>,
        name: &str,
        stream_id: u32,
        logical_len: u32,
        extents: &[(u32, u32, u32)],
        omit_leading_header: bool,
    ) {
        if omit_leading_header {
            dir.extend_from_slice(&0_u64.to_be_bytes());
        } else {
            dir.extend_from_slice(&[0x00, 0x02, 0x00, 0x00, 0x00, 0x02]);
            dir.extend_from_slice(&logical_len.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
            dir.extend_from_slice(&0_u64.to_be_bytes());
        }
        let mut utf16 = Vec::new();
        for b in name.bytes() {
            utf16.extend_from_slice(&[0, b]);
        }
        utf16.extend_from_slice(&[0, 0]);
        dir.extend_from_slice(&u32::try_from(utf16.len()).expect("name len").to_be_bytes());
        dir.extend_from_slice(&utf16);
        let payload_len = 34_u32 + 20 * u32::try_from(extents.len()).expect("ext len");
        dir.extend_from_slice(&payload_len.to_be_bytes());
        dir.extend_from_slice(&stream_id.to_be_bytes());
        dir.extend_from_slice(&[0x00, 0x02, 0x00, 0x00, 0x00, 0x02]);
        dir.extend_from_slice(&logical_len.to_be_bytes());
        dir.extend_from_slice(&0_u32.to_be_bytes());
        dir.extend_from_slice(&0_u64.to_be_bytes());
        dir.extend_from_slice(&u32::try_from(extents.len()).expect("ext len").to_be_bytes());
        for &(phys_off, phys_len, log_off) in extents {
            dir.extend_from_slice(&phys_off.to_be_bytes());
            dir.extend_from_slice(&phys_len.to_be_bytes());
            dir.extend_from_slice(&phys_len.to_be_bytes());
            dir.extend_from_slice(&log_off.to_be_bytes());
            dir.extend_from_slice(&0_u32.to_be_bytes());
        }
        dir.extend_from_slice(&0_u32.to_be_bytes());
    }

    fn build_cfv3(
        skeleton: &[u8],
        exact: &[u8],
        split_at: Option<usize>,
        omit_first_prefix: bool,
    ) -> Vec<u8> {
        let mut out = b"V5_CFV3\0".to_vec();
        out.resize(64, 0);
        let mut skel_exts = Vec::new();
        let mut exact_exts = Vec::new();
        if let Some(split) = split_at {
            let p0 = u32::try_from(out.len()).expect("off");
            out.extend_from_slice(&skeleton[..split]);
            skel_exts.push((p0, u32::try_from(split).expect("len"), 0));
            if !exact.is_empty() {
                let pe = u32::try_from(out.len()).expect("off");
                out.extend_from_slice(exact);
                exact_exts.push((pe, u32::try_from(exact.len()).expect("len"), 0));
            }
            let p1 = u32::try_from(out.len()).expect("off");
            let rest = &skeleton[split..];
            out.extend_from_slice(rest);
            skel_exts.push((
                p1,
                u32::try_from(rest.len()).expect("len"),
                u32::try_from(split).expect("log_off"),
            ));
        } else {
            let p0 = u32::try_from(out.len()).expect("off");
            out.extend_from_slice(skeleton);
            skel_exts.push((p0, u32::try_from(skeleton.len()).expect("len"), 0));
            if !exact.is_empty() {
                let pe = u32::try_from(out.len()).expect("off");
                out.extend_from_slice(exact);
                exact_exts.push((pe, u32::try_from(exact.len()).expect("len"), 0));
            }
        }
        let dir_off = out.len();
        let mut dir = Vec::new();
        push_cfv3_entry(
            &mut dir,
            "Skeleton",
            5,
            u32::try_from(skeleton.len()).expect("len"),
            &skel_exts,
            omit_first_prefix,
        );
        if !exact_exts.is_empty() {
            push_cfv3_entry(
                &mut dir,
                "SurfacicReps",
                6,
                u32::try_from(exact.len()).expect("len"),
                &exact_exts,
                false,
            );
        }
        dir.extend_from_slice(b"CB__END\0");
        out.extend_from_slice(&dir);
        out[8..12].copy_from_slice(&u32::try_from(dir_off).expect("dir_off").to_be_bytes());
        out[12..16].copy_from_slice(&u32::try_from(dir.len()).expect("dir_len").to_be_bytes());
        out
    }

    fn packed_span_with_tail(
        word_at_mode: Option<u32>,
        word_at_handles: Option<u32>,
        blocks: &[(u8, u8)],
        sep: u8,
        end_ff: Option<u32>,
    ) -> Vec<u8> {
        let mut out = vec![0x04, 0xfd, 0xff];
        out.resize(32, 0);
        out.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
        out.extend_from_slice(&[4, 0, 0, 0, 0]);
        if let Some(word) = word_at_mode {
            out.extend_from_slice(&word.to_le_bytes());
        }
        f32s(&mut out, &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
        f32s(&mut out, &[0.0, 10.0, 0.0, 10.0, 10.0, 0.0]);
        f32s(&mut out, &[0.25]);
        out.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 1]);
        out.extend_from_slice(&[0x01, 0x42, 1, 0xff, 4, 0, 0, 0]);
        if let Some(word) = word_at_handles {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xff, 0xe1, 0xe1, 0xe1]);
        for (idx, &(sub, count)) in blocks.iter().enumerate() {
            if idx > 0 {
                out.extend_from_slice(&[0x10, sep, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
            }
            out.extend_from_slice(&[0x01, sub, count]);
            match sub {
                0x00..=0x02 => {
                    for _ in 0..count {
                        out.extend_from_slice(&[0x02, 2]);
                    }
                }
                0x06 => {
                    for _ in 0..count {
                        out.extend_from_slice(&[0x05, 0x08, 0x01]);
                        f32s(&mut out, &[0.0, 0.0, 0.0]);
                    }
                }
                _ => {}
            }
        }
        out.extend_from_slice(&[0x10, sep, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00]);
        match end_ff {
            Some(value) => {
                out.push(0xff);
                out.extend_from_slice(&value.to_le_bytes());
            }
            None => out.push(0x00),
        }
        out
    }

    fn wrap_span(opcode: u8, body: &[u8], trim_ff_tail: bool) -> Vec<u8> {
        let mut out = vec![0x00, opcode, 0xff];
        let stored_len = if trim_ff_tail {
            body.len()
        } else {
            body.len() + 4
        };
        out.extend_from_slice(&u32::try_from(stored_len).expect("len").to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn node_with_marker(marker: [u8; 3], visible: bool, children: &[Vec<u8>]) -> Vec<u8> {
        let mut root = marker.to_vec();
        root.resize(28, 0);
        root.extend_from_slice(&7_u32.to_le_bytes());
        root.extend_from_slice(&[0, 0, u8::from(visible), 0, 0, 0]);
        root.extend_from_slice(&u32::try_from(children.len()).expect("len").to_le_bytes());
        for child in children {
            root.extend_from_slice(child);
        }
        root
    }

    #[test]
    fn surface_span_keeps_geometry_colour_and_both_edge_forms() {
        let spans = [square_span([10, 20, 30, 128])];
        let scene = read_packed(&packed_container(&tree(true, &spans)));
        // The container form selects packed indices, which this table is not.
        assert_eq!(scene.meshes.len(), 0);

        let stream = tree(false, &spans);
        let ctx = service_decode_context();
        let mut scene = Scene::default();
        super::append_tree(
            &ctx,
            &stream,
            6,
            None,
            &WorkBudget::new(1 << 16),
            &mut scene,
        )
        .expect("append tree");
        let [placed] = scene.meshes.as_slice() else {
            panic!("one mesh: {:?}", scene.summary);
        };
        assert!(!placed.visible);
        assert_eq!(placed.entity_id, 7);
        let mesh = &placed.mesh;
        assert_eq!(mesh.positions.len(), 4);
        assert_eq!(mesh.normals, vec![[0.0, 0.0, 1.0]; 4]);
        assert_eq!(mesh.sag, Some(0.25));
        let [face] = mesh.faces.as_slice() else {
            panic!("one face");
        };
        assert_eq!(face.triangles, vec![[0, 1, 2], [2, 1, 3]]);
        assert_eq!(face.color, Some([10, 20, 30, 128]));
        assert_eq!(
            mesh.edges,
            vec![
                Polyline::Rows(vec![0, 1, 3]),
                Polyline::Points(vec![[0.0, 0.0, 5.0], [10.0, 0.0, 5.0]]),
            ]
        );
        assert_eq!(mesh.edges_unread, 0);
    }

    #[test]
    fn packed_indices_come_from_one_bit_stream() {
        let spans = [unknown_span(), packed_span()];
        let scene = read_packed(&packed_container(&tree(true, &spans)));
        let [placed] = scene.meshes.as_slice() else {
            panic!("one mesh: {:?}", scene.summary);
        };
        assert!(placed.visible);
        assert_eq!(placed.mesh.faces[0].triangles, vec![[0, 1, 2], [2, 1, 3]]);
        assert_eq!(placed.mesh.edges, vec![Polyline::Rows(vec![0, 1])]);
        let unread: Vec<_> = scene.summary.unread.keys().copied().collect();
        assert_eq!(
            unread,
            vec![UnreadReason::Kind([0xff, 0xff, 0x02, 0x00, 0x36])]
        );
    }

    #[test]
    fn multi_block_tail_and_end_ff_keep_bit_stream_in_sync() {
        // Span 1: mode(1) + strip(4) + handles(0,1,2,3) + sub1 edge(0,1) + sub2 edge(2,3) = 28 bits.
        // Span 2: mode(1) + strip(4) + handles(0,1,2,3) + sub0 edge(1,2) = 22 bits (spans word boundary).
        let mut bw = BitWriter::new();
        bw.push(1, 1);
        for v in [4, 0, 1, 2, 3, 0, 1, 2, 3] {
            bw.push(v, 3);
        }
        bw.push(1, 1);
        for v in [4, 0, 1, 2, 3, 1, 2] {
            bw.push(v, 3);
        }
        let words = bw.finish();
        assert_eq!(words.len(), 2);
        let span1 = packed_span_with_tail(
            Some(words[0]),
            None,
            &[(0x01, 1), (0x02, 1), (0x06, 2)],
            0x14,
            Some(0x1234),
        );
        // Span 1 leaves 4 bits (mode + strip length of span 2), so word 2 is
        // fetched right before span 2's handles.
        let span2 = packed_span_with_tail(None, Some(words[1]), &[(0x00, 1)], 0x24, None);
        let child1 = wrap_span(0x95, &span1, true);
        let child2 = wrap_span(0x95, &span2, false);
        let mut skel = vec![0xa3, 0xff];
        let root = node_with_marker([0x04, 0xfd, 0xff], true, &[child1, child2]);
        skel.extend_from_slice(&u32::try_from(root.len() + 8).expect("len").to_le_bytes());
        skel.extend_from_slice(&root);
        skel.extend_from_slice(&1.0_f32.to_le_bytes());

        // Interleave SurfacicReps right through the middle of Skeleton.
        let exact = vec![0xa5, 0xd4, 0x68, 0x53, 0xaa, 0xbb, 0xcc, 0xdd];
        let split = skel.len() / 2;
        let container = build_cfv3(&skel, &exact, Some(split), false);
        let scene = read_packed(&container);
        assert_eq!(scene.summary.stopped, 0);
        assert_eq!(scene.summary.edges_unread, 0);
        assert_eq!(scene.summary.exact.count, 1);
        assert_eq!(scene.summary.exact.bytes, exact.len());
        assert_eq!(scene.meshes.len(), 2);
        assert_eq!(
            scene.meshes[0].mesh.edges,
            vec![Polyline::Rows(vec![0, 1]), Polyline::Rows(vec![2, 3])]
        );
        assert_eq!(scene.meshes[1].mesh.edges, vec![Polyline::Rows(vec![1, 2])]);
    }

    #[test]
    fn cfv3_directory_without_first_prefix_and_62_roots_and_0c_node_and_93_span() {
        for root_flag in [0x00_u8, 0xff_u8] {
            let mut bw = BitWriter::new();
            bw.push(1, 1);
            for v in [4, 0, 1, 2, 3, 0, 1] {
                bw.push(v, 3);
            }
            let words = bw.finish();
            let mesh_body = packed_span_with_tail(Some(words[0]), None, &[(0x01, 1)], 0x14, None);
            let aux93 = vec![0x00, 0x01, 0x02, 0x03];
            let child_93 = wrap_span(0x93, &aux93, false);
            let child_95 = wrap_span(0x95, &mesh_body, false);
            let inner = node_with_marker([0x0c, 0xff, 0xff], true, &[child_93, child_95]);
            let mut skel = vec![0x62, root_flag];
            skel.extend_from_slice(&inner);
            let container = build_cfv3(&skel, &[], None, true);
            let scene = read_packed(&container);
            assert_eq!(scene.summary.stopped, 0, "root_flag={root_flag:#x}");
            assert_eq!(
                scene.summary.other_spans.get(&0x93).map(|t| t.count),
                Some(1)
            );
            assert_eq!(scene.meshes.len(), 1);
            assert_eq!(scene.meshes[0].mesh.edges, vec![Polyline::Rows(vec![0, 1])]);
        }
    }

    #[test]
    fn cfv3_directory_rejects_bad_extent_and_missing_sentinel() {
        let skel = tree(true, &[packed_span()]);
        let mut container = build_cfv3(&skel, &[], None, false);
        // Corrupt CB__END sentinel.
        let end = container.len() - 4;
        container[end] = b'X';
        assert!(parse_cfv3_directory(&container, &WorkBudget::new(1 << 16)).is_none());

        // Construct an extent whose physical end crosses into the directory.
        let mut bad = build_cfv3(&skel, &[], None, false);
        let dir_off = u32::from_be_bytes(bad[8..12].try_into().expect("off"));
        let needle = [0x00, 0x02, 0x00, 0x00, 0x00, 0x02];
        let dir = &mut bad[usize::try_from(dir_off).expect("off")..];
        let h2 = dir
            .windows(6)
            .enumerate()
            .skip(1)
            .find(|(_, w)| *w == needle)
            .expect("h2")
            .0;
        let phys_off_at = h2 + 26;
        dir[phys_off_at..phys_off_at + 4].copy_from_slice(&dir_off.to_be_bytes());
        assert!(parse_cfv3_directory(&bad, &WorkBudget::new(1 << 16)).is_none());
    }

    #[test]
    fn bad_tail_block_or_inflated_count_desynchronizes_packed_stream() {
        let mut bw = BitWriter::new();
        bw.push(1, 1);
        for v in [4, 0, 1, 2, 3, 0, 1] {
            bw.push(v, 3);
        }
        let words = bw.finish();
        let mut bad_sub = packed_span_with_tail(Some(words[0]), None, &[(0x07, 1)], 0x14, None);
        // Replace sub 0x07 payload with valid-length dummy bytes so only the sub kind fails.
        let _ = bad_sub.pop();
        let mut trailing = packed_span_with_tail(Some(words[0]), None, &[(0x01, 1)], 0x14, None);
        trailing.push(0x99);
        let bad_sep = packed_span_with_tail(Some(words[0]), None, &[(0x01, 1)], 0x34, None);
        let mut inflated_pts =
            packed_span_with_tail(Some(words[0]), None, &[(0x06, 0)], 0x14, None);
        // Replace count 0 of sub 0x06 with 0xff u32::MAX.
        let pos = inflated_pts
            .windows(3)
            .position(|w| w == [0x01, 0x06, 0x00])
            .expect("sub 6");
        inflated_pts.splice(pos + 2..pos + 3, [0xff, 0xff, 0xff, 0xff, 0xff]);
        let mut bad_edge_len =
            packed_span_with_tail(Some(words[0]), None, &[(0x01, 1)], 0x14, None);
        let epos = bad_edge_len
            .windows(2)
            .position(|w| w == [0x02, 0x02])
            .expect("edge 2");
        bad_edge_len.splice(epos + 1..epos + 2, [0xff, 0xff, 0xff, 0xff, 0xff]);

        for bad_span in [bad_sub, trailing, bad_sep, inflated_pts, bad_edge_len] {
            let follow = packed_span();
            let scene = read_packed(&packed_container(&tree(true, &[bad_span, follow])));
            assert_eq!(scene.summary.edges_unread, 1);
            assert!(scene
                .summary
                .unread
                .contains_key(&UnreadReason::Desynchronized));
        }
    }

    #[test]
    fn truncated_container_keeps_no_partial_mesh() {
        let bare = packed_container(&tree(true, &[packed_span()]));
        for length in 0..bare.len() {
            let scene = read_packed(&bare[..length]);
            assert!(scene.meshes.is_empty(), "bare prefix of {length} bytes");
        }
        let with_dir = build_cfv3(&tree(true, &[packed_span()]), &[], Some(40), false);
        for length in 0..with_dir.len() {
            let scene = read_packed(&with_dir[..length]);
            assert!(scene.meshes.is_empty(), "dir prefix of {length} bytes");
        }
    }

    #[test]
    fn corrupt_in_bounds_cfv3_directory_does_not_fall_back_to_raw_scan() {
        let mut container = build_cfv3(&tree(true, &[packed_span()]), &[], None, false);
        let end = container.len() - 4;
        container[end] = b'X';
        let scene = read_packed(&container);
        assert!(scene.meshes.is_empty());
        assert_eq!(scene.summary.stopped, 1);
    }

    #[test]
    fn two_equal_cfv3_skeletons_stop_without_reading_mesh() {
        let skel = tree(true, &[packed_span()]);
        let mut out = b"V5_CFV3\0".to_vec();
        out.resize(64, 0);
        let p0 = u32::try_from(out.len()).expect("off");
        out.extend_from_slice(&skel);
        let dir_off = out.len();
        let mut dir = Vec::new();
        for id in [1_u32, 2_u32] {
            push_cfv3_entry(
                &mut dir,
                "Skeleton",
                id,
                u32::try_from(skel.len()).expect("len"),
                &[(p0, u32::try_from(skel.len()).expect("len"), 0)],
                false,
            );
        }
        dir.extend_from_slice(b"CB__END\0");
        out.extend_from_slice(&dir);
        out[8..12].copy_from_slice(&u32::try_from(dir_off).expect("off").to_be_bytes());
        out[12..16].copy_from_slice(&u32::try_from(dir.len()).expect("len").to_be_bytes());
        let scene = read_packed(&out);
        assert!(scene.meshes.is_empty());
        assert_eq!(scene.summary.stopped, 1);
    }

    #[test]
    fn cfv2_directory_rejects_overlapping_extent_and_honors_work_budget() {
        use crate::directory::parse_directory;

        let mut data = b"V5_CFV2\0".to_vec();
        data.resize(80, 0);
        let dir_off = data.len();
        let mut dir = b"CATIA_V5 CB0001\0".to_vec();
        dir.extend_from_slice(&[0x00, 0x00]);
        dir.extend_from_slice(
            "SceneGraph"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
                .as_slice(),
        );
        dir.extend_from_slice(&[0, 0, 0]);
        let ds = dir.len();
        dir.resize(ds + 84, 0);
        dir[ds + 12..ds + 16].copy_from_slice(&16_u32.to_be_bytes());
        dir[ds + 80..ds + 84].copy_from_slice(&1_u32.to_be_bytes());
        // Overlapping directory offset.
        dir.extend_from_slice(&u32::try_from(dir_off).expect("off").to_be_bytes());
        dir.extend_from_slice(&16_u32.to_be_bytes());
        dir.extend_from_slice(&16_u32.to_be_bytes());
        dir.extend_from_slice(&0_u32.to_be_bytes());
        dir.extend_from_slice(&0_u32.to_be_bytes());
        dir.extend_from_slice(b"CB__END\0");
        data[8..12].copy_from_slice(&u32::try_from(dir_off).expect("off").to_be_bytes());
        data[12..16].copy_from_slice(&u32::try_from(dir.len()).expect("len").to_be_bytes());
        data.extend_from_slice(&dir);
        assert!(parse_directory(&data, 0, &WorkBudget::new(1 << 16), &mut Vec::new()).is_none());

        // Fix extent offset to point inside body (64..80), then verify work budget caps it.
        let ext_at = dir_off + ds + 84;
        data[ext_at..ext_at + 4].copy_from_slice(&64_u32.to_be_bytes());
        let ok = parse_directory(&data, 0, &WorkBudget::new(1 << 16), &mut Vec::new())
            .expect("valid dir");
        assert_eq!(ok.descriptors.len(), 1);
        let capped =
            parse_directory(&data, 0, &WorkBudget::new(1), &mut Vec::new()).expect("capped dir");
        assert!(capped.capped);
        assert!(capped.descriptors.is_empty());
    }

    #[test]
    fn tree_header_flag_one_charges_work_and_non_mesh_span_keeps_trailing_ff() {
        let mut stream = vec![0x62, 0x00, 0x04, 0xfd, 0xff];
        stream.resize(2 + 35, 0);
        stream[2 + 34] = 1; // visible
        stream.push(1); // header flag 1
        stream.extend_from_slice(&[0xaa; 32]);
        let capped = crate::tree::walk(&stream, 2, &WorkBudget::new(4));
        assert!(capped.capped);
        assert!(capped.stopped.is_some());

        // Non-0x95 span (`0x93`) ending in 0xff must NOT consume four extra bytes.
        let mut node = vec![0x04, 0xfd, 0xff];
        node.resize(35, 0);
        node[34] = 1;
        node.push(0);
        node.extend_from_slice(&[0, 0]);
        node.extend_from_slice(&1_u32.to_le_bytes());
        node.extend_from_slice(&[0x00, 0x93, 0xff]);
        node.extend_from_slice(&5_u32.to_le_bytes());
        node.push(0xff);
        let walked = crate::tree::walk(&node, 0, &WorkBudget::new(64));
        assert_eq!(walked.stopped, None);
        assert_eq!(walked.spans.len(), 1);
        assert_eq!(walked.spans[0].opcode, 0x93);
    }

    #[test]
    fn packed_mesh_charges_retained_bytes_and_enforces_exact_bit_width() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_core::CodecError;

        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 256;
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("ctx");

        let mut span = vec![0x04, 0xfd, 0xff];
        span.resize(32, 0);
        span.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
        span.extend_from_slice(&[4, 0, 0, 0, 0]);
        span.extend_from_slice(&1_u32.to_le_bytes()); // mode = 1
        f32s(
            &mut span,
            &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0],
        );
        span.extend_from_slice(&0.1_f32.to_le_bytes());
        span.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 1]);
        // 100 independent triangles = 300 handles (width 3 -> 900 bits).
        span.extend_from_slice(&[0x01, 0x41, 100, 0xff]);
        span.extend_from_slice(&300_u32.to_le_bytes());
        span.resize(span.len() + 120, 0);
        let err = crate::mesh::decode(
            &ctx,
            &span,
            0..span.len(),
            Some(&mut crate::mesh::Packed::default()),
            &WorkBudget::new(1 << 16),
        )
        .expect_err("retained-bytes limit must fire before allocating rows");
        assert!(matches!(err, CodecError::ResourceLimit(_)));

        // Too few bytes for width=3 handles (need 900 bits; only 64 bytes = 512 bits).
        let short_end = span.len() - 56;
        let ctx_big = service_decode_context();
        let res = crate::mesh::decode(
            &ctx_big,
            &span[..short_end],
            0..short_end,
            Some(&mut crate::mesh::Packed::default()),
            &WorkBudget::new(1 << 16),
        )
        .expect("not a resource error");
        assert!(res.is_err());
    }

    #[test]
    fn mixed_missing_vertex_normals_keep_stored_normals_via_corner_shading() {
        use cadmpeg_ir::ids::ProductDefinitionId;
        use cadmpeg_ir::tessellation::TessellationMesh;
        use cadmpeg_ir::CadIr;

        // 4 points, only 3 vertex normals (index 3 lacks a vertex normal).
        // Face 0 (curved, kind 0x41): triangle (0, 1, 2), all < 3 -> smooth +Z normals.
        // Face 1 (planar, kind 0x49): triangle (1, 3, 2) with stored face normal +X.
        let mut bw = BitWriter::new();
        bw.push(1, 1); // mode = 1
        for v in [0, 1, 2, 1, 3, 2, 0, 1] {
            bw.push(v, 3);
        }
        let words = bw.finish();
        let mut span = vec![0x04, 0xfd, 0xff];
        span.resize(32, 0);
        span.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x01]);
        span.extend_from_slice(&[4, 3, 0, 0, 0]);
        span.extend_from_slice(&words[0].to_le_bytes());
        f32s(
            &mut span,
            &[
                0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0,
            ],
        );
        // 3 vertex normals of code 10 (+Z): nibbles 0xaa, 0x0a.
        span.extend_from_slice(&[0, 0xaa, 0x0a]);
        f32s(&mut span, &[0.25]);
        span.extend_from_slice(&[0x00, 0x03, 0x02, 0x0a, 2]);
        // Face 0: kind 0x41 (1 independent tri, no face normal).
        span.extend_from_slice(&[0x01, 0x41, 1, 0xff, 3, 0, 0, 0]);
        // Face 1: kind 0x49 (1 independent tri, stored face normal +X).
        span.extend_from_slice(&[0x01, 0x49, 1, 0xff, 3, 0, 0, 0]);
        f32s(&mut span, &[1.0, 0.0, 0.0]);
        // Two 8-byte colours and minimal tail.
        span.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xff, 0xe1, 0xe1, 0xe1]);
        span.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xff, 0xe1, 0xe1, 0xe1]);
        span.extend_from_slice(&[0x01, 0x01, 1, 0x02, 2]);
        span.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
        let scene = read_packed(&packed_container(&tree(true, &[span])));
        assert_eq!(scene.meshes.len(), 1);
        let ctx = service_decode_context();
        let mut ir = CadIr::empty();
        let def = ProductDefinitionId::mint("cgr:model:definition#root").expect("def");
        let target = crate::lower::Target {
            namespace: "cgr:model",
            key: "rep",
            definition: &def,
        };
        let lowered = crate::lower::lower(&ctx, &mut ir, &scene, &target, &mut |_, _| Ok(None))
            .expect("lower");
        assert_eq!(lowered.without_normals, 0);
        let TessellationMesh::CornerShadedList { triangles, .. } = ir.model.tessellations[0].mesh()
        else {
            panic!("expected CornerShadedList");
        };
        assert_eq!(triangles.len(), 2);
        assert_eq!(
            triangles[0].normals[0].get(),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
        );
        assert_eq!(
            triangles[1].normals[0].get(),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
        );
        assert_eq!(
            triangles[1].normals[1].get(),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn root_ffff_zero_stays_visible_while_non_root_and_ff03_zero_stay_hidden() {
        let make_node = |attr: [u8; 3], children: &[Vec<u8>]| {
            let mut node = vec![0x04, 0xfd, 0xff];
            node.resize(32, 0);
            node.extend_from_slice(&attr);
            node.extend_from_slice(&[0, 0, 0]);
            node.extend_from_slice(
                &u32::try_from(children.len())
                    .expect("children")
                    .to_le_bytes(),
            );
            for child in children {
                node.extend_from_slice(child);
            }
            node
        };
        let rep = |payload: &[u8]| {
            let mut out = vec![0x00, 0x95, u8::try_from(payload.len()).expect("len")];
            out.extend_from_slice(payload);
            out
        };
        let root_ok = [0x62, 0x00]
            .into_iter()
            .chain(make_node([0xff, 0xff, 0x00], &[rep(b"abc")]))
            .collect::<Vec<_>>();
        let walked = crate::tree::walk(&root_ok, 2, &WorkBudget::new(64));
        assert_eq!(walked.stopped, None);
        assert_eq!(walked.hidden_nodes, 0);
        assert!(walked.spans[0].visible);

        let nested_hidden = make_node([0xff, 0xff, 0x00], &[rep(b"abc")]);
        let mut child = vec![0x00, 0x62];
        child.extend_from_slice(&nested_hidden);
        let root_parent = [0x62, 0x00]
            .into_iter()
            .chain(make_node([0xff, 0x03, 0x01], &[child]))
            .collect::<Vec<_>>();
        let walked = crate::tree::walk(&root_parent, 2, &WorkBudget::new(64));
        assert_eq!(walked.stopped, None);
        assert_eq!(walked.hidden_nodes, 1);
        assert!(!walked.spans[0].visible);

        let root_ff03_hidden = [0x62, 0x00]
            .into_iter()
            .chain(make_node([0xff, 0x03, 0x00], &[rep(b"abc")]))
            .collect::<Vec<_>>();
        let walked = crate::tree::walk(&root_ff03_hidden, 2, &WorkBudget::new(64));
        assert_eq!(walked.stopped, None);
        assert_eq!(walked.hidden_nodes, 1);
        assert!(!walked.spans[0].visible);
    }

    fn alt_surface_span(end_ff: Option<u32>, face_record: [u8; 8], secondary: u8) -> Vec<u8> {
        let mut out = vec![0x04, 0xfd, 0xff];
        out.resize(32, 0);
        out.extend_from_slice(&[0xff, 0xff, 0x00, 0x00, 0x01]);
        out.extend_from_slice(&[3, secondary, 0, 0, 0, 1]);
        f32s(&mut out, &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0]);
        f32s(&mut out, &[0.0]);
        out.extend_from_slice(&[0x00, 0x01, 0x02, 0x0a, 1]);
        // One independent triangle with +Z unit face normal (`0x49`).
        out.extend_from_slice(&[0x01, 0x49, 1, 0xff, 3, 0, 0, 0]);
        f32s(&mut out, &[0.0, 0.0, 1.0]);
        out.extend_from_slice(&[0, 1, 2]);
        out.extend_from_slice(&face_record);
        match end_ff {
            Some(value) => {
                out.push(0xff);
                out.extend_from_slice(&value.to_le_bytes());
            }
            None => out.push(0x00),
        }
        out
    }

    fn wire_span(three_sections: bool, edge_attr: [u8; 8], end_ff: Option<u32>) -> Vec<u8> {
        let mut out = vec![0x04, 0xfd, 0xff];
        out.resize(32, 0);
        out.extend_from_slice(&[0xff, 0xff, 0x02, 0x00, 0x00]);
        f32s(&mut out, &[0.05]);
        out.push(0x00);
        if three_sections {
            out.extend_from_slice(&[0x03, 0x01, 0x03, 1, 0x05, 0x05, 0x01]);
            f32s(&mut out, &[0.0, 0.0, 0.0]);
            out.extend_from_slice(&[0x00, 0x04, 0x04, 0xf9, 0xff, 0x00, 0x00, 0x00]);
        } else {
            out.push(0x02);
        }
        out.extend_from_slice(&[0x01, 0x04, 1, 0x05, 0x08, 0x01]);
        f32s(&mut out, &[10.0, 0.0, 0.0]);
        out.extend_from_slice(&[0x00, 0x04, 0x04, 0xf8, 0xff, 0x00, 0x00, 0x00]);
        out.extend_from_slice(&[0x02, 0x08, 1, 0x03, 2, 0x01]);
        f32s(&mut out, &[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]);
        out.extend_from_slice(&edge_attr);
        match end_ff {
            Some(value) => {
                out.push(0xff);
                out.extend_from_slice(&value.to_le_bytes());
            }
            None => out.push(0x00),
        }
        out
    }

    #[test]
    fn alt_surface_kind_decodes_default_records_and_rejects_packed_or_bad_tail() {
        let ctx = service_decode_context();
        let default_rec = [0x30, 0x04, 0x04, 0xf8, 0xff, 0x00, 0x00, 0x00];
        let color_rec = [0x30, 0x04, 0x04, 0xff, 0x80, 10, 20, 30];
        let s0 = alt_surface_span(None, default_rec, 0);
        let s1 = alt_surface_span(Some(0x1234), color_rec, 0);
        let stream = tree(true, &[s0, s1]);
        let mut scene = Scene::default();
        super::append_tree(
            &ctx,
            &stream,
            6,
            None,
            &WorkBudget::new(1 << 16),
            &mut scene,
        )
        .expect("append");
        assert_eq!(scene.summary.stopped, 0);
        assert_eq!(scene.summary.colors_unread, 0);
        assert_eq!(scene.summary.edges_unread, 0);
        assert_eq!(scene.meshes.len(), 2);
        assert_eq!(scene.meshes[0].mesh.faces[0].triangles, vec![[0, 1, 2]]);
        assert_eq!(scene.meshes[0].mesh.faces[0].color, None);
        assert_eq!(scene.meshes[0].mesh.sag, Some(0.0));
        assert_eq!(
            scene.meshes[1].mesh.faces[0].color,
            Some([10, 20, 30, 0x80])
        );

        // Non-zero secondary count is rejected cleanly.
        let bad_sec = alt_surface_span(None, default_rec, 1);
        let mut scene = Scene::default();
        super::append_tree(
            &ctx,
            &tree(true, &[bad_sec]),
            6,
            None,
            &WorkBudget::new(1 << 16),
            &mut scene,
        )
        .expect("append");
        assert!(scene.meshes.is_empty());
        assert!(scene.summary.unread.contains_key(&UnreadReason::Chain));

        // Unexpected trailing byte reports unread tail without dropping triangles.
        let mut bad_tail = alt_surface_span(None, default_rec, 0);
        bad_tail.push(0x99);
        let mut scene = Scene::default();
        super::append_tree(
            &ctx,
            &tree(true, &[bad_tail]),
            6,
            None,
            &WorkBudget::new(1 << 16),
            &mut scene,
        )
        .expect("append");
        assert_eq!(scene.meshes.len(), 1);
        assert_eq!(scene.summary.edges_unread, 1);

        // Packed containers do not guess a layout for `ff ff 00 00 01`.
        let packed = read_packed(&packed_container(&tree(
            true,
            &[alt_surface_span(None, default_rec, 0)],
        )));
        assert!(packed.meshes.is_empty());
        assert!(packed
            .summary
            .unread
            .contains_key(&UnreadReason::Kind([0xff, 0xff, 0x00, 0x00, 0x01])));
    }

    #[test]
    fn wire_kind_both_section_forms_keep_packed_bit_stream_in_sync() {
        let edge_attr = [0x00, 0x14, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00];
        let w2 = wire_span(false, edge_attr, Some(0x2222));
        let w3 = wire_span(true, [0x00, 0x34, 0x04, 0xff, 0xff, 0x00, 0xff, 0xff], None);
        let scene = read_packed(&packed_container(&tree(true, &[w2, w3, packed_span()])));
        assert_eq!(scene.summary.stopped, 0);
        assert!(scene.summary.unread.is_empty());
        assert_eq!(scene.meshes.len(), 3);
        for wire in &scene.meshes[..2] {
            assert_eq!(
                wire.mesh.edges,
                vec![Polyline::Points(vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]])]
            );
            assert_eq!(wire.mesh.sag, Some(0.05));
        }
        assert_eq!(
            scene.meshes[2].mesh.faces[0].triangles,
            vec![[0, 1, 2], [2, 1, 3]]
        );

        // Bad edge attribute record and trailing garbage are rejected.
        let bad_attr = wire_span(false, [0x01, 0x14, 0x04, 0x00, 0, 0, 0, 0], None);
        let mut bad_tail = wire_span(false, edge_attr, None);
        bad_tail.push(0x77);
        let scene = read_packed(&packed_container(&tree(true, &[bad_attr, bad_tail])));
        assert!(scene.meshes.is_empty());
        assert_eq!(
            scene
                .summary
                .unread
                .get(&UnreadReason::Wire)
                .map(|t| t.count),
            Some(2)
        );
    }
}
