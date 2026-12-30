// SPDX-License-Identifier: Apache-2.0
//! The sketch-region bodies of a row graph, kept as its rows change.
//!
//! A body is a sketch-region body when it holds at least one region and every
//! one of its regions passes: no shell of the region holds a wire edge, no
//! face of those shells is the target of an attribute, every edge that the
//! loops of those faces reach through their coedges is the target of a stored
//! sketch-curve link, and the region reaches at least one such edge
//! ([`crate::brep::graph_ops::sketch_region_bodies`]). The joins are by id, so
//! every row with a given id takes part in every join on that id, and a row
//! whose parent id no row holds contributes nothing until one does.
//!
//! [`SketchRegionState`] keeps, for each id, the tally of the join paths below
//! it and the multiset of parent ids its rows name. A changed row moves its
//! tally up the parents of its id only, so a change costs the joins it touches
//! and never a scan of the graph.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;

use cadmpeg_asm::brep::incremental::{
    ArenaDirtyKeys, ArenaKind, AsmStepOutput, OrderKey, PagedArena,
};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, LoopId, RegionId, ShellId};
use cadmpeg_ir::topology::{Coedge, Face, Loop, Region, Shell};

#[cfg(test)]
mod tests;

/// Whether a row joins the graph or leaves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Add,
    Remove,
}

impl Change {
    const fn reversed(self) -> Self {
        match self {
            Self::Add => Self::Remove,
            Self::Remove => Self::Add,
        }
    }
}

fn out_of_range() -> CodecError {
    CodecError::malformed("an F3D sketch-region tally leaves its range")
}

fn step(value: u64, change: Change, by: u64) -> Result<u64, CodecError> {
    match change {
        Change::Add => value.checked_add(by),
        Change::Remove => value.checked_sub(by),
    }
    .ok_or_else(out_of_range)
}

/// The join paths below one id, by what each says of a region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    /// Shells holding a wire edge.
    wire_edges: u64,
    /// Faces that some attribute targets.
    attributed_faces: u64,
    /// Coedges, reached through loops, whose edge no sketch-curve link targets.
    unlinked_loop_edges: u64,
    /// Coedges reached through loops.
    loop_edges: u64,
}

/// Whether a region passes as a sketch region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Passes,
    Fails,
}

impl Tally {
    const ZERO: Self = Self {
        wire_edges: 0,
        attributed_faces: 0,
        unlinked_loop_edges: 0,
        loop_edges: 0,
    };

    fn is_zero(self) -> bool {
        self == Self::ZERO
    }

    fn changed(self, change: Change, delta: Self) -> Result<Self, CodecError> {
        Ok(Self {
            wire_edges: step(self.wire_edges, change, delta.wire_edges)?,
            attributed_faces: step(self.attributed_faces, change, delta.attributed_faces)?,
            unlinked_loop_edges: step(self.unlinked_loop_edges, change, delta.unlinked_loop_edges)?,
            loop_edges: step(self.loop_edges, change, delta.loop_edges)?,
        })
    }

    fn scaled(self, by: u64) -> Result<Self, CodecError> {
        let scale = |value: u64| value.checked_mul(by).ok_or_else(out_of_range);
        Ok(Self {
            wire_edges: scale(self.wire_edges)?,
            attributed_faces: scale(self.attributed_faces)?,
            unlinked_loop_edges: scale(self.unlinked_loop_edges)?,
            loop_edges: scale(self.loop_edges)?,
        })
    }

    fn verdict(self) -> Verdict {
        if self.wire_edges == 0
            && self.attributed_faces == 0
            && self.unlinked_loop_edges == 0
            && self.loop_edges != 0
        {
            Verdict::Passes
        } else {
            Verdict::Fails
        }
    }
}

const ATTRIBUTED_FACE: Tally = Tally {
    attributed_faces: 1,
    ..Tally::ZERO
};

/// Ids with the number of rows that name each.
#[derive(Clone)]
struct Multiset<T>(FastMap<T, u64>);

impl<T> Default for Multiset<T> {
    fn default() -> Self {
        Self(FastMap::default())
    }
}

impl<T: Eq + Hash + Clone> Multiset<T> {
    fn change(&mut self, item: &T, change: Change) -> Result<(), CodecError> {
        match change {
            Change::Add => {
                let count = self.0.entry(item.clone()).or_insert(0);
                *count = step(*count, change, 1)?;
            }
            Change::Remove => {
                let count = self.0.get_mut(item).ok_or_else(out_of_range)?;
                *count = step(*count, change, 1)?;
                if *count == 0 {
                    self.0.remove(item);
                }
            }
        }
        Ok(())
    }

    fn iter(&self) -> impl Iterator<Item = (&T, u64)> {
        self.0.iter().map(|(item, &count)| (item, count))
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Copy, Default)]
struct BodyTally {
    region_count: u64,
    failing_region_count: u64,
}

impl BodyTally {
    fn classifies(self) -> bool {
        self.region_count > 0 && self.failing_region_count == 0
    }

    fn is_vacant(self) -> bool {
        self.region_count == 0 && self.failing_region_count == 0
    }
}

/// The region rows of each body, and the bodies they classify.
#[derive(Clone, Default)]
struct Bodies {
    tallies: BTreeMap<BodyId, BodyTally>,
    classified: BTreeSet<BodyId>,
}

impl Bodies {
    fn adjust(
        &mut self,
        body: &BodyId,
        change: Change,
        regions: u64,
        failing: u64,
    ) -> Result<(), CodecError> {
        let tally = if change == Change::Add && regions > 0 {
            self.tallies.entry(body.clone()).or_default()
        } else {
            self.tallies.get_mut(body).ok_or_else(out_of_range)?
        };
        tally.region_count = step(tally.region_count, change, regions)?;
        tally.failing_region_count = step(tally.failing_region_count, change, failing)?;
        let tally = *tally;
        self.settle(body, tally);
        Ok(())
    }

    fn settle(&mut self, body: &BodyId, tally: BodyTally) {
        if tally.classifies() {
            if !self.classified.contains(body) {
                self.classified.insert(body.clone());
            }
        } else {
            self.classified.remove(body);
        }
        if tally.is_vacant() {
            self.tallies.remove(body);
        }
    }
}

fn shift_node<Id: Eq + Hash + Clone, ParentId: Eq + Hash + Clone, Node: Default>(
    nodes: &mut FastMap<Id, Node>,
    (id, change, delta): (&Id, Change, Tally),
    (tally_mut, parents, is_vacant): (
        impl FnOnce(&mut Node) -> &mut Tally,
        impl FnOnce(&Node) -> &Multiset<ParentId>,
        impl FnOnce(&Node) -> bool,
    ),
    mut propagate: impl FnMut(&ParentId, Tally) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    if delta.is_zero() {
        return Ok(());
    }
    let node = nodes.entry(id.clone()).or_default();
    let tally = tally_mut(node);
    *tally = tally.changed(change, delta)?;
    for (parent, count) in parents(node).iter() {
        propagate(parent, delta.scaled(count)?)?;
    }
    if is_vacant(node) {
        nodes.remove(id);
    }
    Ok(())
}

fn link_node<Id: Eq + Hash + Clone, ParentId: Eq + Hash + Clone, Node: Default, T>(
    nodes: &mut FastMap<Id, Node>,
    (id, parent, change): (&Id, &ParentId, Change),
    (parents_mut, contribution, is_vacant): (
        impl FnOnce(&mut Node) -> &mut Multiset<ParentId>,
        impl FnOnce(&Node) -> Result<T, CodecError>,
        impl FnOnce(&Node) -> bool,
    ),
    propagate: impl FnOnce(T) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let node = nodes.entry(id.clone()).or_default();
    parents_mut(node).change(parent, change)?;
    let delta = contribution(node)?;
    if is_vacant(node) {
        nodes.remove(id);
    }
    propagate(delta)
}

#[derive(Clone, Default)]
struct RegionNode {
    tally: Tally,
    bodies: Multiset<BodyId>,
}

impl RegionNode {
    fn is_vacant(&self) -> bool {
        self.tally.is_zero() && self.bodies.is_empty()
    }
}

#[derive(Clone, Default)]
struct Regions {
    nodes: FastMap<RegionId, RegionNode>,
    bodies: Bodies,
}

impl Regions {
    fn shift(&mut self, region: &RegionId, change: Change, delta: Tally) -> Result<(), CodecError> {
        if delta.is_zero() {
            return Ok(());
        }
        let node = self.nodes.entry(region.clone()).or_default();
        let before = node.tally.verdict();
        node.tally = node.tally.changed(change, delta)?;
        let after = node.tally.verdict();
        if before != after {
            let failing = match after {
                Verdict::Passes => Change::Remove,
                Verdict::Fails => Change::Add,
            };
            for (body, count) in node.bodies.iter() {
                self.bodies.adjust(body, failing, 0, count)?;
            }
        }
        if node.is_vacant() {
            self.nodes.remove(region);
        }
        Ok(())
    }

    fn link(&mut self, region: &RegionId, body: &BodyId, change: Change) -> Result<(), CodecError> {
        link_node(
            &mut self.nodes,
            (region, body, change),
            (
                |node| &mut node.bodies,
                |node| Ok(node.tally.verdict()),
                RegionNode::is_vacant,
            ),
            |verdict| {
                self.bodies
                    .adjust(body, change, 1, u64::from(verdict == Verdict::Fails))
            },
        )
    }
}

#[derive(Clone, Default)]
struct ShellNode {
    tally: Tally,
    regions: Multiset<RegionId>,
}

impl ShellNode {
    fn is_vacant(&self) -> bool {
        self.tally.is_zero() && self.regions.is_empty()
    }
}

#[derive(Clone, Default)]
struct Shells {
    nodes: FastMap<ShellId, ShellNode>,
    regions: Regions,
}

impl Shells {
    fn shift(&mut self, shell: &ShellId, change: Change, delta: Tally) -> Result<(), CodecError> {
        shift_node(
            &mut self.nodes,
            (shell, change, delta),
            (
                |node| &mut node.tally,
                |node| &node.regions,
                ShellNode::is_vacant,
            ),
            |region, scaled| self.regions.shift(region, change, scaled),
        )
    }

    /// Joins or parts one shell row, whose own wire edges add to the tally
    /// of its id.
    fn link(
        &mut self,
        shell: &ShellId,
        region: &RegionId,
        own: Tally,
        change: Change,
    ) -> Result<(), CodecError> {
        link_node(
            &mut self.nodes,
            (shell, region, change),
            (
                |node| &mut node.regions,
                |node| node.tally.changed(Change::Add, own),
                ShellNode::is_vacant,
            ),
            |delta| self.regions.shift(region, change, delta),
        )
    }
}

#[derive(Clone, Default)]
struct FaceNode {
    loop_tally: Tally,
    attributes: u64,
    shells: Multiset<ShellId>,
}

impl FaceNode {
    fn tally(&self) -> Result<Tally, CodecError> {
        if self.attributes == 0 {
            Ok(self.loop_tally)
        } else {
            self.loop_tally.changed(Change::Add, ATTRIBUTED_FACE)
        }
    }

    fn is_vacant(&self) -> bool {
        self.loop_tally.is_zero() && self.attributes == 0 && self.shells.is_empty()
    }
}

#[derive(Clone, Default)]
struct Faces {
    nodes: FastMap<FaceId, FaceNode>,
    shells: Shells,
}

impl Faces {
    fn shift(&mut self, face: &FaceId, change: Change, delta: Tally) -> Result<(), CodecError> {
        shift_node(
            &mut self.nodes,
            (face, change, delta),
            (
                |node| &mut node.loop_tally,
                |node| &node.shells,
                FaceNode::is_vacant,
            ),
            |shell, scaled| self.shells.shift(shell, change, scaled),
        )
    }

    /// Counts one attribute on `face`; the face is attributed while any is.
    fn attribute(&mut self, face: &FaceId, change: Change) -> Result<(), CodecError> {
        let node = self.nodes.entry(face.clone()).or_default();
        let before = node.attributes != 0;
        node.attributes = step(node.attributes, change, 1)?;
        if before != (node.attributes != 0) {
            for (shell, count) in node.shells.iter() {
                self.shells
                    .shift(shell, change, ATTRIBUTED_FACE.scaled(count)?)?;
            }
        }
        if node.is_vacant() {
            self.nodes.remove(face);
        }
        Ok(())
    }

    fn link(&mut self, face: &FaceId, shell: &ShellId, change: Change) -> Result<(), CodecError> {
        link_node(
            &mut self.nodes,
            (face, shell, change),
            (
                |node| &mut node.shells,
                FaceNode::tally,
                FaceNode::is_vacant,
            ),
            |delta| self.shells.shift(shell, change, delta),
        )
    }
}

#[derive(Clone, Default)]
struct LoopNode {
    tally: Tally,
    faces: Multiset<FaceId>,
}

impl LoopNode {
    fn is_vacant(&self) -> bool {
        self.tally.is_zero() && self.faces.is_empty()
    }
}

#[derive(Clone, Default)]
struct Loops {
    nodes: FastMap<LoopId, LoopNode>,
    faces: Faces,
}

impl Loops {
    fn shift(&mut self, ring: &LoopId, change: Change, delta: Tally) -> Result<(), CodecError> {
        shift_node(
            &mut self.nodes,
            (ring, change, delta),
            (
                |node| &mut node.tally,
                |node| &node.faces,
                LoopNode::is_vacant,
            ),
            |face, scaled| self.faces.shift(face, change, scaled),
        )
    }

    fn link(&mut self, ring: &LoopId, face: &FaceId, change: Change) -> Result<(), CodecError> {
        link_node(
            &mut self.nodes,
            (ring, face, change),
            (
                |node| &mut node.faces,
                |node| Ok(node.tally),
                LoopNode::is_vacant,
            ),
            |delta| self.faces.shift(face, change, delta),
        )
    }
}

#[derive(Clone, Default)]
struct EdgeNode {
    links: u64,
    loops: Multiset<LoopId>,
}

impl EdgeNode {
    /// What one coedge on this edge adds to its loop.
    fn coedge_tally(&self) -> Tally {
        Tally {
            loop_edges: 1,
            unlinked_loop_edges: u64::from(self.links == 0),
            ..Tally::ZERO
        }
    }

    fn is_vacant(&self) -> bool {
        self.links == 0 && self.loops.is_empty()
    }
}

#[derive(Clone, Default)]
struct Edges {
    nodes: FastMap<EdgeId, EdgeNode>,
    loops: Loops,
}

impl Edges {
    /// Counts one sketch-curve link on `edge`; the edge is linked while any is.
    fn link(&mut self, edge: &EdgeId, change: Change) -> Result<(), CodecError> {
        let node = self.nodes.entry(edge.clone()).or_default();
        let before = node.links != 0;
        node.links = step(node.links, change, 1)?;
        if before != (node.links != 0) {
            // A link that appears takes the edge's coedges off the unlinked
            // count; the last one to go puts them back.
            for (ring, count) in node.loops.iter() {
                let delta = Tally {
                    unlinked_loop_edges: count,
                    ..Tally::ZERO
                };
                self.loops.shift(ring, change.reversed(), delta)?;
            }
        }
        if node.is_vacant() {
            self.nodes.remove(edge);
        }
        Ok(())
    }

    fn coedge(&mut self, edge: &EdgeId, ring: &LoopId, change: Change) -> Result<(), CodecError> {
        link_node(
            &mut self.nodes,
            (edge, ring, change),
            (
                |node| &mut node.loops,
                |node| Ok(node.coedge_tally()),
                EdgeNode::is_vacant,
            ),
            |delta| self.loops.shift(ring, change, delta),
        )
    }
}

#[derive(Clone, PartialEq)]
struct RegionRow {
    id: RegionId,
    body: BodyId,
}

#[derive(Clone, PartialEq)]
struct ShellRow {
    id: ShellId,
    region: RegionId,
    own: Tally,
}

#[derive(Clone, PartialEq)]
struct FaceRow {
    id: FaceId,
    shell: ShellId,
}

#[derive(Clone, PartialEq)]
struct LoopRow {
    id: LoopId,
    face: FaceId,
}

#[derive(Clone, PartialEq)]
struct CoedgeRow {
    owner_loop: LoopId,
    edge: EdgeId,
}

/// What one attribute row says of the graph.
#[derive(Clone, PartialEq)]
enum AttributeRow {
    /// A stored sketch-curve link on an edge.
    SketchEdge(EdgeId),
    /// Any attribute on a face.
    Face(FaceId),
    /// Neither.
    Inert,
}

impl AttributeRow {
    fn of(attribute: &SourceAttribute) -> Self {
        match &attribute.target.entity {
            AttributeTarget::Face(face) => Self::Face(face.clone()),
            AttributeTarget::Edge(edge) if crate::brep::stores_sketch_curve_link(attribute) => {
                Self::SketchEdge(edge.clone())
            }
            _ => Self::Inert,
        }
    }
}

/// The sketch-region bodies of a row graph whose rows are keyed by `K`,
/// kept as rows are upserted and removed.
///
/// An upsert replaces any row at its key; removing an absent key does
/// nothing. An error from a change leaves the state unspecified; drop it.
#[derive(Clone)]
pub(crate) struct SketchRegionState<K> {
    regions: BTreeMap<K, RegionRow>,
    shells: BTreeMap<K, ShellRow>,
    faces: BTreeMap<K, FaceRow>,
    loops: BTreeMap<K, LoopRow>,
    coedges: BTreeMap<K, CoedgeRow>,
    attributes: BTreeMap<K, AttributeRow>,
    graph: Edges,
}

fn remove_entry<K: Ord, R>(
    rows: &mut BTreeMap<K, R>,
    graph: &mut Edges,
    key: &K,
    apply: impl FnOnce(&mut Edges, &R, Change) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    match rows.remove(key) {
        Some(row) => apply(graph, &row, Change::Remove),
        None => Ok(()),
    }
}

fn upsert_entry<K: Ord + Copy, R: PartialEq>(
    rows: &mut BTreeMap<K, R>,
    graph: &mut Edges,
    key: K,
    next: R,
    apply: impl Fn(&mut Edges, &R, Change) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    if rows.get(&key) == Some(&next) {
        return Ok(());
    }
    remove_entry(rows, graph, &key, &apply)?;
    apply(graph, &next, Change::Add)?;
    rows.insert(key, next);
    Ok(())
}

impl<K: Ord + Copy> SketchRegionState<K> {
    pub(crate) fn new() -> Self {
        Self {
            regions: BTreeMap::new(),
            shells: BTreeMap::new(),
            faces: BTreeMap::new(),
            loops: BTreeMap::new(),
            coedges: BTreeMap::new(),
            attributes: BTreeMap::new(),
            graph: Edges::default(),
        }
    }

    fn bodies_graph(&self) -> &Bodies {
        &self.graph.loops.faces.shells.regions.bodies
    }

    fn apply_region(graph: &mut Edges, row: &RegionRow, change: Change) -> Result<(), CodecError> {
        graph
            .loops
            .faces
            .shells
            .regions
            .link(&row.id, &row.body, change)
    }

    fn apply_shell(graph: &mut Edges, row: &ShellRow, change: Change) -> Result<(), CodecError> {
        graph
            .loops
            .faces
            .shells
            .link(&row.id, &row.region, row.own, change)
    }

    fn apply_face(graph: &mut Edges, row: &FaceRow, change: Change) -> Result<(), CodecError> {
        graph.loops.faces.link(&row.id, &row.shell, change)
    }

    fn apply_loop(graph: &mut Edges, row: &LoopRow, change: Change) -> Result<(), CodecError> {
        graph.loops.link(&row.id, &row.face, change)
    }

    fn apply_coedge(graph: &mut Edges, row: &CoedgeRow, change: Change) -> Result<(), CodecError> {
        graph.coedge(&row.edge, &row.owner_loop, change)
    }

    fn apply_attribute(
        graph: &mut Edges,
        row: &AttributeRow,
        change: Change,
    ) -> Result<(), CodecError> {
        match row {
            AttributeRow::SketchEdge(edge) => graph.link(edge, change),
            AttributeRow::Face(face) => graph.loops.faces.attribute(face, change),
            AttributeRow::Inert => Ok(()),
        }
    }

    pub(crate) fn upsert_region(&mut self, key: K, row: &Region) -> Result<(), CodecError> {
        let next = RegionRow {
            id: row.id.clone(),
            body: row.body.clone(),
        };
        upsert_entry(
            &mut self.regions,
            &mut self.graph,
            key,
            next,
            Self::apply_region,
        )
    }

    pub(crate) fn remove_region(&mut self, key: K) -> Result<(), CodecError> {
        remove_entry(&mut self.regions, &mut self.graph, &key, Self::apply_region)
    }

    pub(crate) fn upsert_shell(&mut self, key: K, row: &Shell) -> Result<(), CodecError> {
        let next = ShellRow {
            id: row.id.clone(),
            region: row.region.clone(),
            own: Tally {
                wire_edges: u64::from(row.wire_edges().next().is_some()),
                ..Tally::ZERO
            },
        };
        upsert_entry(
            &mut self.shells,
            &mut self.graph,
            key,
            next,
            Self::apply_shell,
        )
    }

    pub(crate) fn remove_shell(&mut self, key: K) -> Result<(), CodecError> {
        remove_entry(&mut self.shells, &mut self.graph, &key, Self::apply_shell)
    }

    pub(crate) fn upsert_face(&mut self, key: K, row: &Face) -> Result<(), CodecError> {
        let next = FaceRow {
            id: row.id.clone(),
            shell: row.shell.clone(),
        };
        upsert_entry(
            &mut self.faces,
            &mut self.graph,
            key,
            next,
            Self::apply_face,
        )
    }

    pub(crate) fn remove_face(&mut self, key: K) -> Result<(), CodecError> {
        remove_entry(&mut self.faces, &mut self.graph, &key, Self::apply_face)
    }

    pub(crate) fn upsert_loop(&mut self, key: K, row: &Loop) -> Result<(), CodecError> {
        let next = LoopRow {
            id: row.id.clone(),
            face: row.face.clone(),
        };
        upsert_entry(
            &mut self.loops,
            &mut self.graph,
            key,
            next,
            Self::apply_loop,
        )
    }

    pub(crate) fn remove_loop(&mut self, key: K) -> Result<(), CodecError> {
        remove_entry(&mut self.loops, &mut self.graph, &key, Self::apply_loop)
    }

    pub(crate) fn upsert_coedge(&mut self, key: K, row: &Coedge) -> Result<(), CodecError> {
        let next = CoedgeRow {
            owner_loop: row.owner_loop.clone(),
            edge: row.edge.clone(),
        };
        upsert_entry(
            &mut self.coedges,
            &mut self.graph,
            key,
            next,
            Self::apply_coedge,
        )
    }

    pub(crate) fn remove_coedge(&mut self, key: K) -> Result<(), CodecError> {
        remove_entry(&mut self.coedges, &mut self.graph, &key, Self::apply_coedge)
    }

    pub(crate) fn upsert_attribute(
        &mut self,
        key: K,
        row: &SourceAttribute,
    ) -> Result<(), CodecError> {
        let next = AttributeRow::of(row);
        upsert_entry(
            &mut self.attributes,
            &mut self.graph,
            key,
            next,
            Self::apply_attribute,
        )
    }

    pub(crate) fn remove_attribute(&mut self, key: K) -> Result<(), CodecError> {
        remove_entry(
            &mut self.attributes,
            &mut self.graph,
            &key,
            Self::apply_attribute,
        )
    }

    /// Whether `body` holds at least one region and every one passes.
    pub(crate) fn is_sketch_region_body(&self, body: &BodyId) -> bool {
        self.bodies_graph().classified.contains(body)
    }

    /// The sketch-region bodies, in id order.
    #[cfg(test)]
    pub(crate) fn bodies(&self) -> impl Iterator<Item = &BodyId> {
        self.bodies_graph().classified.iter()
    }
}

#[cfg(test)]
impl SketchRegionState<usize> {
    /// The state of the rows of `asm`, keyed by row index.
    pub(crate) fn from_asm(asm: &cadmpeg_asm::brep::AsmBrep) -> Result<Self, CodecError> {
        let mut state = Self::new();
        for (key, row) in asm.attributes.iter().enumerate() {
            state.upsert_attribute(key, row)?;
        }
        for (key, row) in asm.coedges.iter().enumerate() {
            state.upsert_coedge(key, row)?;
        }
        for (key, row) in asm.loops.iter().enumerate() {
            state.upsert_loop(key, row)?;
        }
        for (key, row) in asm.faces.iter().enumerate() {
            state.upsert_face(key, row)?;
        }
        for (key, row) in asm.shells.iter().enumerate() {
            state.upsert_shell(key, row)?;
        }
        for (key, row) in asm.regions.iter().enumerate() {
            state.upsert_region(key, row)?;
        }
        Ok(state)
    }
}

type Upsert<T> = fn(&mut SketchRegionState<OrderKey>, OrderKey, &T) -> Result<(), CodecError>;
type Remove = fn(&mut SketchRegionState<OrderKey>, OrderKey) -> Result<(), CodecError>;

impl SketchRegionState<OrderKey> {
    /// Applies the rows one incremental step changed: in each arena, the
    /// removed keys, then the upserted keys as the step's arenas hold them.
    pub(crate) fn apply_step(&mut self, out: &AsmStepOutput) -> Result<(), CodecError> {
        let manifest = out.dirty_manifest();
        let arenas = out.arenas();
        self.replay(
            manifest.arena(ArenaKind::Attributes),
            arenas.attributes(),
            Self::upsert_attribute,
            Self::remove_attribute,
        )?;
        self.replay(
            manifest.arena(ArenaKind::Coedges),
            arenas.coedges(),
            Self::upsert_coedge,
            Self::remove_coedge,
        )?;
        self.replay(
            manifest.arena(ArenaKind::Loops),
            arenas.loops(),
            Self::upsert_loop,
            Self::remove_loop,
        )?;
        self.replay(
            manifest.arena(ArenaKind::Faces),
            arenas.faces(),
            Self::upsert_face,
            Self::remove_face,
        )?;
        self.replay(
            manifest.arena(ArenaKind::Shells),
            arenas.shells(),
            Self::upsert_shell,
            Self::remove_shell,
        )?;
        self.replay(
            manifest.arena(ArenaKind::Regions),
            arenas.regions(),
            Self::upsert_region,
            Self::remove_region,
        )
    }

    fn replay<T>(
        &mut self,
        dirty: Option<&ArenaDirtyKeys>,
        arena: &PagedArena<T>,
        upsert: Upsert<T>,
        remove: Remove,
    ) -> Result<(), CodecError> {
        let Some(dirty) = dirty else {
            return Ok(());
        };
        for &key in dirty.removed() {
            remove(self, key)?;
        }
        for &key in dirty.upserted() {
            match arena.get(key) {
                Some(row) => upsert(self, key, row)?,
                // A key the step's arena does not hold has no row.
                None => remove(self, key)?,
            }
        }
        Ok(())
    }
}
