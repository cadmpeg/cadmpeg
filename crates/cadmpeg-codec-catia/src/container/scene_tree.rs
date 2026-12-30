// SPDX-License-Identifier: Apache-2.0
//! The scene tree at the start of `MainDataStream` (`catia.md` §3.6).
//!
//! A `BagRep` node names the `CATPrtCont` entity that it displays. A
//! representation span holds the display data of the node that lists it.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::ops::Range;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;

use crate::layout::{
    mds_bagrep_header as bagrep_hdr, mds_line_symbol as line_symbol,
    mds_plane_symbol as plane_symbol, mds_point_symbol as point_symbol,
    mds_rep_allocation_header as rep_alloc_hdr,
};

// resource-cap: MAX_BAGREP_DEPTH = 2
const MAX_BAGREP_DEPTH: usize = 64;

// resource-cap: MAX_BAGREP_CHILDREN = 2
const MAX_BAGREP_CHILDREN: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SceneNode {
    parent: Option<usize>,
    pub(crate) entity_id: u32,
    pub(crate) shown: bool,
}

#[derive(Debug, Clone)]
struct Representation {
    span: Range<usize>,
    node: usize,
    auxiliary: bool,
    allocation_end: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Symbol {
    Point(Vector3),
    Plane {
        center: Vector3,
        normal: UnitVector3,
        x_axis: UnitVector3,
    },
    Segment {
        start: Vector3,
        end: Vector3,
    },
}

#[derive(Debug, Default)]
pub(crate) struct SceneTree {
    nodes: Vec<SceneNode>,
    representations: Vec<Representation>,
    pub(crate) truncated: bool,
}

impl SceneTree {
    pub(crate) fn read(mds: &[u8]) -> Option<Self> {
        if mds.len() < 20 || mds.get(0..2) != Some(&[0xa3, 0xff]) {
            return None;
        }
        let mut tree = Self::default();
        if tree.node(mds, 6, 0, None).is_none() {
            if tree.nodes.is_empty() {
                return None;
            }
            tree.truncated = true;
        }
        Some(tree)
    }

    pub(crate) fn chains(&self) -> impl Iterator<Item = Vec<SceneNode>> + '_ {
        self.representations
            .iter()
            .map(|representation| self.chain(representation.node))
    }

    pub(crate) fn chain_at(&self, offset: usize) -> Option<Vec<SceneNode>> {
        let index = self
            .representations
            .partition_point(|representation| representation.span.end <= offset);
        let representation = self.representations.get(index)?;
        representation
            .span
            .contains(&offset)
            .then(|| self.chain(representation.node))
    }

    /// The ancestor chain of the unique non-auxiliary representation whose
    /// `cgm_allocation_end` equals `allocation_end`.
    pub(crate) fn chain_for_allocation_end(&self, allocation_end: u32) -> Option<Vec<SceneNode>> {
        let mut matches = self
            .representations
            .iter()
            .filter(|rep| !rep.auxiliary && rep.allocation_end == Some(allocation_end));
        let only = matches.next()?;
        matches.next().is_none().then(|| self.chain(only.node))
    }

    pub(crate) fn symbols(&self, mds: &[u8]) -> BTreeMap<u32, Symbol> {
        let symbols = cadmpeg_core::decode::unique_index(
            self.representations
                .iter()
                .filter(|rep| rep.auxiliary)
                .filter_map(|representation| {
                    let node = self.nodes.get(representation.node)?;
                    let symbol = mds.get(representation.span.clone()).and_then(symbol);
                    Some((node.entity_id, symbol))
                }),
        );
        symbols
            .into_iter()
            .filter_map(|(entity_id, symbol)| Some((entity_id, symbol??)))
            .collect()
    }

    fn chain(&self, leaf: usize) -> Vec<SceneNode> {
        let mut chain = Vec::new();
        let mut next = Some(leaf);
        while let Some(node) = next.and_then(|index| self.nodes.get(index)) {
            chain.push(*node);
            next = node.parent;
        }
        chain.reverse();
        chain
    }

    fn node(
        &mut self,
        mds: &[u8],
        at: usize,
        depth: usize,
        parent: Option<usize>,
    ) -> Option<usize> {
        if depth >= MAX_BAGREP_DEPTH {
            return None;
        }
        let search_end = at.checked_add(8)?.min(mds.len());
        let window = mds.get(at..search_end)?;
        let rel = bagrep_marker(window)?;
        let marker_pos = at.checked_add(rel)?;
        if marker_pos < 2 || marker_pos.checked_add(bagrep_hdr::LEN)? > mds.len() {
            return None;
        }
        View::u32_be_at(mds, marker_pos.checked_add(bagrep_hdr::HAS_SPHERE)?)?;
        let ident = View::u32_le_at(mds, marker_pos.checked_add(bagrep_hdr::ENTITY_ID)?)?;
        let kind_start = marker_pos.checked_add(bagrep_hdr::KIND)?;
        let kind_end = kind_start.checked_add(2)?;
        let kind = mds.get(kind_start..kind_end)?;
        if !matches!(kind, [0xff, 0x03 | 0xff] | [0x09, 0x00]) {
            return None;
        }
        let vis_byte = *mds.get(marker_pos.checked_add(bagrep_hdr::VIS_BYTE)?)?;
        let reserved_b0 = *mds.get(marker_pos.checked_add(BAGREP_RESERVED_B)?)?;
        let (child_count, mut cur) = if reserved_b0 == 0x01 {
            let from = marker_pos.checked_add(bagrep_hdr::CHILD_COUNT)?;
            extended_bagrep_children(mds, bagrep_terminators(mds, from))?
        } else {
            let child_count = index_from_u32(View::u32_le_at(
                mds,
                marker_pos.checked_add(bagrep_hdr::CHILD_COUNT)?,
            )?);
            if child_count > MAX_BAGREP_CHILDREN {
                return None;
            }
            (child_count, marker_pos.checked_add(bagrep_hdr::LEN)?)
        };
        let node = self.nodes.len();
        self.nodes.push(SceneNode {
            parent,
            entity_id: ident,
            shown: vis_byte != 0,
        });
        for _ in 0..child_count {
            let (child_at, op) = bagrep_child_opcode(mds, cur)?;
            cur = child_at;
            match op {
                0x62 => {
                    cur = self.node(mds, cur.checked_add(2)?, depth.checked_add(1)?, Some(node))?;
                }
                0x73 | 0x95 => {
                    let (rstart, rend) = parse_rep95_span(mds, cur)?;
                    self.representations.push(Representation {
                        span: rstart..rend,
                        node,
                        auxiliary: false,
                        allocation_end: rep_allocation_end(mds, rstart, rend),
                    });
                    cur = rend;
                }
                0x64 | 0x78 => {
                    if mds.get(cur.checked_add(2)?) != Some(&0xff) {
                        return None;
                    }
                    let raw_len = View::u32_le_at(mds, cur.checked_add(3)?)?;
                    let abs_u32 = if raw_len >= 0x8000_0000 {
                        u32::try_from(0x1_0000_0000_u64.checked_sub(u64::from(raw_len))?).ok()?
                    } else {
                        raw_len
                    };
                    let abs_len = index_from_u32(abs_u32);
                    let rstart = cur.checked_add(7)?;
                    let rend = cur.checked_add(1)?.checked_add(abs_len)?;
                    if rend > mds.len() || rend < rstart {
                        return None;
                    }
                    if rep_allocation_end(mds, rstart, rend).is_some() {
                        self.representations.push(Representation {
                            span: rstart..rend,
                            node,
                            auxiliary: true,
                            allocation_end: None,
                        });
                    }
                    cur = rend;
                }
                _ => return None,
            }
        }
        Some(cur)
    }
}

/// Alternate `BagRep` marker. The 42-byte field layout is the same as `04 FD FF`.
const BAGREP_MARKER_ALT: [u8; 3] = [0x04, 0xff, 0xff];
const BAGREP_RESERVED_B: usize = bagrep_hdr::VIS_BYTE + 1;

fn bagrep_marker(window: &[u8]) -> Option<usize> {
    let primary = find_from(window, &bagrep_hdr::MARKER_VALUE, 0);
    let alternate = find_from(window, &BAGREP_MARKER_ALT, 0);
    primary.into_iter().chain(alternate).min()
}

fn bagrep_child_opcode(mds: &[u8], at: usize) -> Option<(usize, u8)> {
    let mut cur = at;
    if mds.get(cur) == Some(&0x01)
        && mds
            .get(cur.checked_add(1)?)
            .is_some_and(|lead| matches!(lead, 0x00 | 0x01 | 0x02 | 0x03 | 0x04 | 0x07))
        && mds
            .get(cur.checked_add(2)?)
            .is_some_and(|op| matches!(op, 0x62 | 0x73 | 0x95 | 0x64 | 0x78))
    {
        cur = cur.checked_add(1)?;
    }
    let lead = *mds.get(cur)?;
    if !matches!(lead, 0x00 | 0x01 | 0x02 | 0x03 | 0x04 | 0x07) {
        return None;
    }
    let op = *mds.get(cur.checked_add(1)?)?;
    matches!(op, 0x62 | 0x73 | 0x95 | 0x64 | 0x78).then_some((cur, op))
}

/// The positions from `from` that hold the terminator `01 00 ff` or `02 00 ff`
/// of an extended header, in order. Each item reads on from the item before.
fn bagrep_terminators(mds: &[u8], from: usize) -> impl Iterator<Item = usize> + '_ {
    let tails = from
        .checked_add(1)
        .and_then(|tail| mds.get(tail..))
        .unwrap_or_default();
    memchr::memmem::find_iter(tails, &[0x00, 0xff])
        .filter_map(move |at| from.checked_add(at))
        .filter(|&terminator| matches!(mds[terminator], 0x01 | 0x02))
}

fn extended_bagrep_children(
    mds: &[u8],
    terminators: impl Iterator<Item = usize>,
) -> Option<(usize, usize)> {
    for terminator in terminators {
        let child_count = index_from_u32(View::u32_le_at(mds, terminator.checked_add(3)?)?);
        let kids = terminator.checked_add(7)?;
        if child_count <= MAX_BAGREP_CHILDREN
            && (child_count == 0 || bagrep_child_opcode(mds, kids).is_some())
        {
            return Some((child_count, kids));
        }
    }
    None
}

fn parse_rep95_span(mds: &[u8], cur: usize) -> Option<(usize, usize)> {
    let size_lead = *mds.get(cur.checked_add(2)?)?;
    let (rstart, mut rend) = if size_lead == 0xff {
        let len = index_from_u32(View::u32_le_at(mds, cur.checked_add(3)?)?);
        let rstart = cur.checked_add(7)?;
        let rend = cur.checked_add(3)?.checked_add(len)?;
        (rstart, rend)
    } else {
        let len = usize::from(size_lead);
        let rstart = cur.checked_add(3)?;
        let rend = rstart.checked_add(len)?;
        (rstart, rend)
    };
    if rend > mds.len() || rend < rstart {
        return None;
    }
    if size_lead == 0xff && rend > rstart && mds.get(rend.checked_sub(1)?) == Some(&0xff) {
        rend = rend.checked_add(4)?;
        if rend > mds.len() {
            return None;
        }
    }
    Some((rstart, rend))
}

fn rep_allocation_marker(mds: &[u8], rstart: usize, rend: usize) -> Option<usize> {
    let search_end = rstart.checked_add(10)?.min(rend);
    let window = mds.get(rstart..search_end)?;
    let rel = find_from(window, &rep_alloc_hdr::MARKER_VALUE, 0)?;
    rstart.checked_add(rel)
}

fn symbol(span: &[u8]) -> Option<Symbol> {
    let symbol = span.get(rep_allocation_marker(span, 0, span.len())?..)?;
    let stores = |at: usize, value: &[u8]| {
        at.checked_add(value.len())
            .and_then(|end| symbol.get(at..end))
            == Some(value)
    };
    let vector = |at: usize| {
        let component = |index: usize| {
            let offset = index
                .checked_mul(4)
                .and_then(|delta| at.checked_add(delta))?;
            View::f32_le_at(symbol, offset).map(f64::from)
        };
        let vector = Vector3::new(component(0)?, component(1)?, component(2)?);
        vector.is_finite().then_some(vector)
    };
    if stores(point_symbol::KIND, &point_symbol::KIND_VALUE) {
        return Some(Symbol::Point(vector(point_symbol::POSITION)?));
    }
    if stores(plane_symbol::KIND, &plane_symbol::KIND_VALUE) {
        let first = vector(plane_symbol::FIRST_DIAGONAL)?;
        let second = vector(plane_symbol::SECOND_DIAGONAL)?;
        return Some(Symbol::Plane {
            center: vector(plane_symbol::CENTER)?,
            normal: UnitVector3::normalized(second.cross(first))?,
            x_axis: UnitVector3::normalized(Vector3::new(
                first.x + second.x,
                first.y + second.y,
                first.z + second.z,
            ))?,
        });
    }
    if stores(line_symbol::MARK, &line_symbol::MARK_VALUE)
        && stores(line_symbol::ENDS_MARK, &line_symbol::ENDS_MARK_VALUE)
    {
        return Some(Symbol::Segment {
            start: vector(line_symbol::START)?,
            end: vector(line_symbol::END)?,
        });
    }
    None
}

fn rep_allocation_end(mds: &[u8], rstart: usize, rend: usize) -> Option<u32> {
    let marker_pos = rep_allocation_marker(mds, rstart, rend)?;
    if marker_pos.checked_add(rep_alloc_hdr::LEN)? > rend {
        return None;
    }
    let has_sphere = View::u32_be_at(mds, marker_pos.checked_add(rep_alloc_hdr::HAS_SPHERE)?)?;
    if has_sphere > 1 {
        return None;
    }
    View::u32_le_at(
        mds,
        marker_pos.checked_add(rep_alloc_hdr::CGM_ALLOCATION_END)?,
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::UnitVector3;

    use super::{SceneTree, Symbol};
    use crate::test_support::test_scene_tree::{build_bagrep_header, mds_from_body};

    fn chains(mds: &[u8]) -> Vec<Vec<(u32, bool)>> {
        SceneTree::read(mds)
            .expect("the tree has a reading")
            .chains()
            .map(|chain| {
                chain
                    .iter()
                    .map(|node| (node.entity_id, node.shown))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_search_for_a_terminator_stops_at_the_first_one_with_a_child() {
        let mut mds = vec![0x02, 0x00, 0xff];
        mds.extend(u32::MAX.to_le_bytes());
        for _ in 0..1_000 {
            mds.extend([0x01, 0x00, 0xff]);
            mds.extend(1_u32.to_le_bytes());
            mds.extend([0x00, 0x62]);
        }
        let mut visited = Vec::new();
        let terminators = super::bagrep_terminators(&mds, 0).inspect(|&at| visited.push(at));
        assert_eq!(
            super::extended_bagrep_children(&mds, terminators),
            Some((1, 14))
        );
        assert_eq!(visited, [0, 7]);
    }

    #[test]
    fn bagrep_lead_one_keeps_opcode_when_span_length_matches_an_opcode() {
        let mut body = build_bagrep_header(1, 0x00, 1, 1);
        body.extend([0x01, 0x95, 0x62]);
        body.resize(body.len() + 0x62, 0);
        let mds = mds_from_body(body);
        let tree = SceneTree::read(&mds).expect("the tree has a reading");
        assert_eq!(chains(&mds), [[(1, true)]]);
        assert_eq!(tree.representations[0].span.len(), 0x62);
    }

    fn drawn(opcode: u8, rest: &[&[u8]]) -> Vec<u8> {
        let mut inner = vec![0x00, 0x30, 0x04, 0x04, 0xfd, 0xff];
        inner.extend([0; 29]);
        inner.extend(rest.concat());
        let mut span = vec![0x00, opcode, 0xff];
        let length = u32::try_from(inner.len() + 6).expect("a short span");
        span.extend(length.to_le_bytes());
        span.extend(inner);
        span
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    #[test]
    fn an_auxiliary_span_draws_a_point_a_plane_or_a_line() {
        let point = drawn(
            0x64,
            &[
                &[0xff, 0xff, 0x02, 0x00, 0x01, 0x54],
                &[0; 8],
                &floats(&[1.0, 2.0, 3.0]),
            ],
        );
        let plane = drawn(
            0x64,
            &[
                &[0xff, 0xff, 0x02, 0x00, 0x01, 0x56],
                &[0; 6],
                &floats(&[4.0, 5.0, 6.0, 1.0, 1.0, 0.0, 1.0, -1.0, 0.0, 10.0]),
            ],
        );
        let line = drawn(
            0x78,
            &[
                &[0xff, 0xff, 0x02, 0x00],
                &[0; 19],
                &[0x33, 0x36, 0x02, 0x01],
                &floats(&[0.0, 0.0, 0.0, 7.0, 0.0, 0.0]),
            ],
        );
        let mut body = build_bagrep_header(1, 0x00, 1, 4);
        for (entity_id, spans) in [
            (2, vec![point.clone()]),
            (3, vec![plane]),
            (4, vec![line]),
            (5, vec![point.clone(), point]),
        ] {
            let count = u32::try_from(spans.len()).expect("a span count");
            body.extend([0x00, 0x62]);
            body.extend(build_bagrep_header(entity_id, 0x30, 1, count));
            body.extend(spans.concat());
        }
        let mds = mds_from_body(body);
        let tree = SceneTree::read(&mds).expect("the tree has a reading");
        let symbols = tree.symbols(&mds);
        assert_eq!(symbols.len(), 3);
        assert_eq!(symbols[&2], Symbol::Point(Vector3::new(1.0, 2.0, 3.0)));
        let Symbol::Plane {
            center,
            normal,
            x_axis,
        } = symbols[&3]
        else {
            panic!("a plane");
        };
        assert_eq!(center, Vector3::new(4.0, 5.0, 6.0));
        assert_eq!(normal, UnitVector3::Z_AXIS);
        assert_eq!(x_axis, UnitVector3::X_AXIS);
        assert_eq!(
            symbols[&4],
            Symbol::Segment {
                start: Vector3::new(0.0, 0.0, 0.0),
                end: Vector3::new(7.0, 0.0, 0.0),
            }
        );
    }

    #[test]
    fn a_scene_tree_with_an_unknown_child_keeps_earlier_nodes() {
        let mut body = build_bagrep_header(1, 0x00, 1, 2);
        body.extend([0x00, 0x95, 0x04, 0, 0, 0, 0]);
        body.extend([0x00, 0x61]);
        let mds = mds_from_body(body);
        let tree = SceneTree::read(&mds).expect("earlier node stays");
        assert!(tree.truncated);
        assert_eq!(tree.nodes.len(), 1);
        assert_eq!(tree.representations.len(), 1);
    }

    #[test]
    fn a_bagrep_node_with_kind_0900_is_read() {
        let kind_at = 3 + super::bagrep_hdr::KIND;
        let mut child = build_bagrep_header(11, 0x30, 1, 1);
        child[kind_at..kind_at + 2].copy_from_slice(&[0x09, 0x00]);
        child.extend([0x00, 0x95, 0x04, 0, 0, 0, 0]);

        let mut mid = build_bagrep_header(3, 0x30, 1, 1);
        mid[kind_at..kind_at + 2].copy_from_slice(&[0x09, 0x00]);
        mid.extend([0x00, 0x62]);
        mid.extend(child);

        let mut body = build_bagrep_header(1, 0x00, 1, 1);
        body.extend([0x00, 0x62]);
        body.extend(mid);

        let mds = mds_from_body(body);
        let tree = SceneTree::read(&mds).expect("the tree has a reading");
        assert!(!tree.truncated);
        assert_eq!(chains(&mds), [[(1, true), (3, true), (11, true)]]);
    }

    #[test]
    fn a_bagrep_node_with_an_unknown_kind_truncates_the_tree() {
        let kind_at = 3 + super::bagrep_hdr::KIND;
        let mut child = build_bagrep_header(3, 0x30, 1, 0);
        child[kind_at..kind_at + 2].copy_from_slice(&[0x08, 0x00]);

        let mut body = build_bagrep_header(1, 0x00, 1, 1);
        body.extend([0x00, 0x62]);
        body.extend(child);

        let mds = mds_from_body(body);
        let tree = SceneTree::read(&mds).expect("earlier node stays");
        assert!(tree.truncated);
        assert_eq!(tree.nodes.len(), 1);
    }

    #[test]
    fn chain_for_allocation_end_requires_a_unique_non_auxiliary_span() {
        let rep = |allocation_end: u32| {
            let mut inner = vec![0x04, 0xfd, 0xff];
            inner.extend(1_u32.to_be_bytes());
            inner.extend([0; 21]);
            inner.extend(allocation_end.to_le_bytes());
            let mut span = vec![0x00, 0x95, u8::try_from(inner.len()).expect("short rep")];
            span.extend(inner);
            span
        };
        let mut child_a = build_bagrep_header(11, 0x30, 1, 1);
        child_a.extend(rep(40));
        let mut child_b = build_bagrep_header(12, 0x30, 1, 1);
        child_b.extend(rep(300));
        let mut child_c = build_bagrep_header(13, 0x30, 1, 1);
        child_c.extend(rep(300));
        let mut body = build_bagrep_header(1, 0x00, 1, 3);
        for child in [child_a, child_b, child_c] {
            body.extend([0x00, 0x62]);
            body.extend(child);
        }
        let mds = mds_from_body(body);
        let tree = SceneTree::read(&mds).expect("the tree has a reading");
        let chain = tree
            .chain_for_allocation_end(40)
            .expect("unique allocation end resolves");
        assert_eq!(
            chain.iter().map(|node| node.entity_id).collect::<Vec<_>>(),
            [1, 11]
        );
        // Ambiguous allocation end and absent allocation end return None.
        assert!(tree.chain_for_allocation_end(300).is_none());
        assert!(tree.chain_for_allocation_end(999).is_none());
    }
}
