// SPDX-License-Identifier: Apache-2.0
//! The records of a stored state, patched from those of the state that the
//! walk decoded before it.
//!
//! Consecutive states of a walk share most of the rows of their graphs.
//! [`Patch`] keeps the units of the last decoded record table, which give
//! the rows of the next graph and the row of the last graph that each row
//! is ([`StreamUnits`]). It keeps the retention graph that the rows of the
//! last graph span, and the native-record charges of its kept rows. A row
//! of the next graph that is a row of the last graph keeps that row's edges
//! of the retention graph and its charges. Only the other rows are linked
//! into the retention graph and serialized. Where the caller gives back the
//! records of the last graph, the records of the next graph take the
//! records of the rows they share from them ([`live`]).

use std::rc::Rc;

use cadmpeg_asm::brep::units::{Origins, StreamUnits, NEW};
use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_core::decode::{id_from_index, index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::ids::{BodyId, CurveId, SurfaceId};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::unknown::UnknownRecord;

use crate::brep::Brep;
use crate::geometry_admission::{self, Note};

use super::StateRecords;

mod live;

type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

/// No row, position or node.
const NONE: usize = usize::MAX;

/// The guards under which [`Brep::qualify_ids`] rewrites a row of an
/// [`AsmBrep`] arena.
const ASM_ROW: [&str; 3] = [
    "rewrite F3D BREP typed fields",
    "rewrite ASM graph fields",
    "identity rewrite sequence",
];

/// The guards under which [`Brep::qualify_ids`] rewrites a field of an
/// [`AsmBrep`].
const ASM_FIELD: [&str; 2] = ["rewrite F3D BREP typed fields", "rewrite ASM graph fields"];

/// The guards under which [`Brep::qualify_ids`] rewrites a link row of a
/// [`Brep`].
const LINK_ROW: [&str; 2] = ["rewrite F3D BREP typed fields", "identity rewrite sequence"];

/// Runs `work` under the depth guards `operations`, outermost first.
fn within<R>(
    ctx: &DecodeContext<'_>,
    operations: &[&'static str],
    work: impl FnOnce() -> Result<R, CodecError>,
) -> Result<R, CodecError> {
    const INNER_HEADROOM: u64 = 32;
    if ctx.nesting_headroom()
        >= cadmpeg_core::decode::u64_from_index(operations.len()) + INNER_HEADROOM
    {
        return work();
    }
    enter_within(ctx, operations, work)
}

fn enter_within<R>(
    ctx: &DecodeContext<'_>,
    operations: &[&'static str],
    work: impl FnOnce() -> Result<R, CodecError>,
) -> Result<R, CodecError> {
    match operations {
        [] => work(),
        [a] => {
            let _a = ctx.enter_nested(a)?;
            work()
        }
        [a, b] => {
            let _a = ctx.enter_nested(a)?;
            let _b = ctx.enter_nested(b)?;
            work()
        }
        [a, b, c] => {
            let _a = ctx.enter_nested(a)?;
            let _b = ctx.enter_nested(b)?;
            let _c = ctx.enter_nested(c)?;
            work()
        }
        [a, rest @ ..] => {
            let _a = ctx.enter_nested(a)?;
            enter_within(ctx, rest, work)
        }
    }
}

/// An edge of the retention graph: from a node to a node it depends on.
type Link = (u32, u32);

/// The edge from `source` to `target`, nodes of a [`Graph`].
fn edge(source: usize, target: usize) -> Result<Link, CodecError> {
    id_from_index(source)
        .zip(id_from_index(target))
        .ok_or_else(|| CodecError::malformed("an F3D retention graph holds too many ids"))
}

/// The ids of the graphs of a walk, and, of the last decoded graph, the ids
/// each one depends on, as [`Brep::retain_bodies`] links them.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Graph {
    nodes: FastMap<Box<str>, u32>,
    /// The nodes each node depends on, once for each row that links them.
    out: Vec<Vec<u32>>,
}

impl Graph {
    fn node(&mut self, id: &str) -> Result<usize, CodecError> {
        if let Some(&node) = self.nodes.get(id) {
            return Ok(index_from_u32(node));
        }
        let node = self.out.len();
        let at = id_from_index(node)
            .ok_or_else(|| CodecError::malformed("an F3D retention graph holds too many ids"))?;
        self.nodes.insert(id.into(), at);
        self.out.push(Vec::new());
        Ok(node)
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.nodes.get(id).copied().map(index_from_u32)
    }

    fn link(&mut self, edges: &[Link]) {
        for &(source, target) in edges {
            self.out[index_from_u32(source)].push(target);
        }
    }

    fn unlink(&mut self, edges: &[Link]) {
        for &(source, target) in edges {
            let out = &mut self.out[index_from_u32(source)];
            if let Some(at) = out.iter().position(|node| *node == target) {
                out.swap_remove(at);
            }
        }
    }

    /// Whether each node is one of `seeds` or one they reach.
    fn reach(&self, seeds: &[usize]) -> Vec<bool> {
        let mut visited = vec![false; self.out.len()];
        let mut pending = Vec::new();
        for &seed in seeds {
            if !visited[seed] {
                visited[seed] = true;
                pending.push(seed);
            }
        }
        while let Some(node) = pending.pop() {
            for adjacent in self.out[node].iter().copied().map(index_from_u32) {
                if !visited[adjacent] {
                    visited[adjacent] = true;
                    pending.push(adjacent);
                }
            }
        }
        visited
    }
}

/// Adds to `edges` an edge from `source` to each id that `row` refers to
/// other than `owner`, as [`Brep::retain_bodies`] does.
fn depends(
    ctx: &DecodeContext<'_>,
    graph: &mut Graph,
    source: usize,
    owner: &str,
    row: &impl RewriteIdentities,
    edges: &mut Vec<Link>,
) -> Result<(), CodecError> {
    row.visit_identity_references(ctx, &mut |target| {
        if owner != target {
            edges.push(edge(source, graph.node(target)?)?);
        }
        Ok(())
    })
}

/// A row of a graph arena.
trait Row: Clone + RewriteIdentities {
    /// The id whose retention keeps the row. A row with none is kept.
    fn key(&self) -> Option<&str>;

    /// Whether the row is a subset curve, which changes the parameters of
    /// the records on it.
    fn subset(&self) -> bool {
        false
    }

    /// Adds to `edges` the edges of the retention graph that the row adds,
    /// where `key` is the node of its key.
    fn edges(
        &self,
        _ctx: &DecodeContext<'_>,
        _graph: &mut Graph,
        _key: usize,
        _edges: &mut Vec<Link>,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

macro_rules! entity_rows {
    ($($type:ty $(=> $parent:ident)?;)*) => {$(
        impl Row for $type {
            fn key(&self) -> Option<&str> {
                Some(self.id.as_str())
            }

            fn edges(
                &self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                key: usize,
                edges: &mut Vec<Link>,
            ) -> Result<(), CodecError> {
                depends(ctx, graph, key, self.id.as_str(), self, edges)?;
                $(edges.push(edge(graph.node(self.$parent.as_str())?, key)?);)?
                Ok(())
            }
        }
    )*};
}
entity_rows!(
    Body; Region => body; Shell => region; Face => shell; Loop; Coedge; Edge; Vertex; Point;
    Surface; Curve; Pcurve;
);

macro_rules! native_rows {
    ($($type:ident => $owner:ident;)*) => {$(
        impl Row for cadmpeg_asm::brep::records::$type {
            fn key(&self) -> Option<&str> {
                Some(self.$owner.as_str())
            }

            fn edges(
                &self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                key: usize,
                edges: &mut Vec<Link>,
            ) -> Result<(), CodecError> {
                depends(ctx, graph, key, self.$owner.as_str(), self, edges)
            }
        }
    )*};
}
native_rows!(
    EdgeContinuity => edge; EdgeOwnership => edge; VertexOwnership => vertex;
    FaceSidedness => face; FaceNativeKey => face; TolerantCoedgeParameters => coedge;
    TolerantEdgeTail => edge; TolerantVertexTail => vertex; MeshSurfaceSentinel => surface;
    TransformHints => body; BodyNativeKey => body; WireTopology => shell;
);

macro_rules! procedural_rows {
    ($($owner:ty, $procedural:ty $(, $subset:expr)?;)*) => {$(
        impl Row for ($owner, $procedural) {
            fn key(&self) -> Option<&str> {
                Some(self.0.as_str())
            }

            $(fn subset(&self) -> bool {
                ($subset)(&self.1)
            })?

            fn edges(
                &self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                key: usize,
                edges: &mut Vec<Link>,
            ) -> Result<(), CodecError> {
                depends(ctx, graph, key, self.0.as_str(), &self.1, edges)
            }
        }
    )*};
}
procedural_rows!(
    SurfaceId, ProceduralSurface;
    CurveId, ProceduralCurve, |curve: &ProceduralCurve| matches!(
        curve.definition(),
        ProceduralCurveDefinition::Subset(_)
    );
);

impl Row for UnknownRecord {
    fn key(&self) -> Option<&str> {
        Some(self.id().as_str())
    }

    fn edges(
        &self,
        ctx: &DecodeContext<'_>,
        graph: &mut Graph,
        key: usize,
        edges: &mut Vec<Link>,
    ) -> Result<(), CodecError> {
        depends(ctx, graph, key, self.id().as_str(), self, edges)
    }
}

impl Row for SourceAttribute {
    fn key(&self) -> Option<&str> {
        target_id(&self.target.entity)
    }
}

/// The id of `target`, or none for the document.
fn target_id(target: &AttributeTarget) -> Option<&str> {
    Some(match target {
        AttributeTarget::Document => return None,
        AttributeTarget::Body(id) => id.as_str(),
        AttributeTarget::Face(id) => id.as_str(),
        AttributeTarget::Shell(id) => id.as_str(),
        AttributeTarget::Loop(id) => id.as_str(),
        AttributeTarget::Coedge(id) => id.as_str(),
        AttributeTarget::Edge(id) => id.as_str(),
        AttributeTarget::Vertex(id) => id.as_str(),
        AttributeTarget::Region(id) => id.as_str(),
        AttributeTarget::Surface(id) => id.as_str(),
        AttributeTarget::Curve(id) => id.as_str(),
        AttributeTarget::Point(id) => id.as_str(),
        AttributeTarget::Feature(id) => id.as_str(),
        AttributeTarget::Sketch(id) => id.as_str(),
        AttributeTarget::Parameter(id) => id.as_str(),
        AttributeTarget::ProductDefinition(id) => id.as_str(),
        AttributeTarget::Occurrence(id) => id.as_str(),
        AttributeTarget::Tessellation(id) => id.as_str(),
        AttributeTarget::Record { id, .. } => id.as_str(),
        AttributeTarget::Pmi(id) => id.as_str(),
        AttributeTarget::Drawing(id) => id.as_str(),
        AttributeTarget::Configuration(id) => id.as_str(),
    })
}

/// One arena of the last decoded graph.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Arena {
    /// The node of the key of each row; [`NONE`] where the row has no key.
    keys: Vec<usize>,
    /// The edges of the retention graph that the rows add, row by row.
    edges: Vec<Link>,
    /// The end in `edges` of the edges of each row.
    ends: Vec<u32>,
    /// The position of each row among the kept rows; [`NONE`] for a row
    /// that retention drops.
    kept: Vec<usize>,
    /// Whether each row is a subset curve.
    subsets: Vec<bool>,
}

/// How the rows of an arena of a graph match those of the last graph.
struct Matches {
    keys: Vec<usize>,
    edges: Vec<Link>,
    ends: Vec<u32>,
    /// The row of the last graph that each row is; [`NONE`] where none is.
    equal: Vec<usize>,
    subsets: Vec<bool>,
}

/// The rows of an arena of a graph that retention keeps.
struct Kept {
    /// The position of each row among the kept rows, or [`NONE`].
    at: Vec<usize>,
    /// The row of each kept row.
    rows: Vec<usize>,
    /// The kept position in the last graph of the row that each kept row
    /// is, where the last graph kept that row; [`NONE`] elsewhere.
    reused: Vec<usize>,
}

impl Arena {
    /// The edges that the row `row` adds.
    fn edges(&self, row: usize) -> &[Link] {
        let start = row
            .checked_sub(1)
            .map_or(0, |before| index_from_u32(self.ends[before]));
        &self.edges[start..index_from_u32(self.ends[row])]
    }

    /// Matches `rows` to the rows of the last graph that `origins` names.
    /// Links the edges of each other row into `graph`, and unlinks those of
    /// each row of the last graph that no row is.
    fn matches<T: Row>(
        &mut self,
        ctx: &DecodeContext<'_>,
        graph: &mut Graph,
        rows: &[T],
        origins: Option<&[u32]>,
        added: &mut Vec<Link>,
    ) -> Result<Matches, CodecError> {
        let mismatch = || CodecError::malformed("an F3D state row names no row of the last state");
        if origins.is_some_and(|origins| origins.len() != rows.len()) {
            return Err(mismatch());
        }
        if let Some(origins) = origins {
            if origins.len() == self.keys.len()
                && origins
                    .iter()
                    .enumerate()
                    .all(|(at, &origin)| usize::try_from(origin).ok() == Some(at))
            {
                return Ok(Matches {
                    keys: self.keys.clone(),
                    edges: self.edges.clone(),
                    ends: self.ends.clone(),
                    equal: (0..rows.len()).collect(),
                    subsets: self.subsets.clone(),
                });
            }
        }
        let too_many = || CodecError::malformed("an F3D retention graph holds too many edges");
        let mut keys = Vec::with_capacity(rows.len());
        let mut edges = Vec::with_capacity(self.edges.len());
        let mut ends = Vec::with_capacity(rows.len());
        let mut equal = Vec::with_capacity(rows.len());
        let mut subsets = Vec::with_capacity(rows.len());
        if origins.is_none() {
            for row in rows {
                let key = match row.key() {
                    Some(id) => graph.node(id)?,
                    None => NONE,
                };
                added.clear();
                row.edges(ctx, graph, key, added)?;
                graph.link(added);
                keys.push(key);
                edges.extend_from_slice(added);
                subsets.push(row.subset());
                ends.push(id_from_index(edges.len()).ok_or_else(too_many)?);
                equal.push(NONE);
            }
            for before in 0..self.keys.len() {
                graph.unlink(self.edges(before));
            }
        } else {
            let mut reused = vec![false; self.keys.len()];
            for (at, row) in rows.iter().enumerate() {
                let origin = match origins.map(|origins| origins[at]) {
                    None | Some(NEW) => NONE,
                    Some(origin) => usize::try_from(origin).map_err(|_| mismatch())?,
                };
                if origin == NONE {
                    let key = match row.key() {
                        Some(id) => graph.node(id)?,
                        None => NONE,
                    };
                    added.clear();
                    row.edges(ctx, graph, key, added)?;
                    graph.link(added);
                    keys.push(key);
                    edges.extend_from_slice(added);
                    subsets.push(row.subset());
                } else {
                    if reused.get(origin).is_none_or(|reused| *reused) {
                        return Err(mismatch());
                    }
                    reused[origin] = true;
                    keys.push(self.keys[origin]);
                    edges.extend_from_slice(self.edges(origin));
                    subsets.push(self.subsets[origin]);
                }
                ends.push(id_from_index(edges.len()).ok_or_else(too_many)?);
                equal.push(origin);
            }
            for (before, reused) in reused.into_iter().enumerate() {
                if !reused {
                    graph.unlink(self.edges(before));
                }
            }
        }
        Ok(Matches {
            keys,
            edges,
            ends,
            equal,
            subsets,
        })
    }

    /// The rows that `visited` keeps.
    fn kept(&self, matches: &Matches, visited: &[bool]) -> Kept {
        let mut at = vec![NONE; matches.keys.len()];
        let mut rows = Vec::new();
        let mut reused = Vec::new();
        for (row, &key) in matches.keys.iter().enumerate() {
            if key != NONE && !visited[key] {
                continue;
            }
            at[row] = rows.len();
            rows.push(row);
            reused.push(match matches.equal[row] {
                NONE => NONE,
                before => self.kept[before],
            });
        }
        Kept { at, rows, reused }
    }

    /// Takes the matched rows as the rows of the last graph.
    fn commit(&mut self, matches: Matches, kept: Kept) {
        *self = Self {
            keys: matches.keys,
            edges: matches.edges,
            ends: matches.ends,
            kept: kept.at,
            subsets: matches.subsets,
        };
    }
}

/// Whether no two of `keys` are one node of the `nodes` nodes, where
/// `seen` holds no node and is left so.
fn unique(keys: &[usize], seen: &mut [bool]) -> bool {
    let mut unique = true;
    for &key in keys.iter().filter(|key| **key != NONE) {
        unique &= !std::mem::replace(&mut seen[key], true);
    }
    for &key in keys.iter().filter(|key| **key != NONE) {
        seen[key] = false;
    }
    unique
}

/// The rows whose qualification the records of a graph depend on: the
/// rows of the kept rows that equal no kept row of the last graph, as
/// [`Brep::qualify_ids`] qualifies them.
struct Qualify<'q> {
    map: Option<IdentityMap<'q>>,
    /// Whether a source id lacks the format prefix of the qualifier.
    foreign: Rc<std::cell::Cell<bool>>,
}

impl<'q> Qualify<'q> {
    fn new(namespace: Option<&'q str>) -> Result<Self, ()> {
        let foreign = Rc::new(std::cell::Cell::new(false));
        let Some(namespace) = namespace else {
            return Ok(Self { map: None, foreign });
        };
        let qualifier = crate::brep::graph_ops::Qualifier::new(crate::ids::ID_FORMAT, namespace);
        if BodyId::mint(qualifier.id("f3d:brep:body#0")).is_err() {
            return Err(());
        }
        let prefix = format!("{}:", crate::ids::ID_FORMAT);
        let flag = Rc::clone(&foreign);
        let map = IdentityMap::new(move |source: &str| {
            if !source.starts_with(&prefix) {
                flag.set(true);
            }
            Ok(qualifier.id(source))
        });
        Ok(Self {
            map: Some(map),
            foreign,
        })
    }

    /// `row` qualified.
    fn row<T: RewriteIdentities>(
        &mut self,
        ctx: &DecodeContext<'_>,
        row: T,
    ) -> Result<T, CodecError> {
        match &mut self.map {
            None => Ok(row),
            Some(map) => row.rewrite_identities(ctx, map),
        }
    }

    /// Qualifies the ids of `row` and drops them.
    fn check<T: RewriteIdentities>(
        &mut self,
        ctx: &DecodeContext<'_>,
        row: &T,
    ) -> Result<(), CodecError> {
        match &mut self.map {
            None => Ok(()),
            Some(map) => row.visit_identity_references(ctx, &mut |id| map.identity(id).map(drop)),
        }
    }

    /// Fails where a qualification failed or met an id that the qualifier
    /// would give the id of another.
    fn finish(&self) -> Result<(), CodecError> {
        if let Some(map) = &self.map {
            map.finish()?;
        }
        if self.foreign.get() {
            return Err(CodecError::malformed(
                "an F3D stored-state id lacks the format prefix",
            ));
        }
        Ok(())
    }
}

/// Of each arena of a [`Topology`], the positions of the records of a
/// state and of the records of the state decoded before it that may differ:
/// each other record of either state has an equal record with its id in the
/// other state.
#[derive(Default, Debug)]
pub(crate) struct Dirty {
    /// The sequence number of the state decoded before.
    pub(crate) prior: u64,
    pub(crate) arenas: DirtyArenas,
}

/// The positions in one arena of the records of a state, `here`, and of the
/// state decoded before it, `there`, that may differ, in order.
#[derive(Default, Debug)]
pub(crate) struct Candidates {
    pub(crate) here: Vec<usize>,
    pub(crate) there: Vec<usize>,
}

macro_rules! dirty_arenas {
    ($($field:ident),*) => {
        /// The candidates of each arena of a [`Topology`].
        #[derive(Default, Debug)]
        pub(crate) struct DirtyArenas {
            $(pub(crate) $field: Candidates,)*
        }
    };
}
dirty_arenas!(
    bodies,
    regions,
    shells,
    faces,
    loops,
    coedges,
    edges,
    vertices,
    points,
    surfaces,
    curves,
    subds,
    pcurves,
    procedural_surfaces,
    procedural_curves
);

/// The candidates of one entity arena, from the kept rows of a graph and
/// those of `arena`, the last graph: a kept row is one where it reuses no
/// kept row or where `forced` names it; a kept row of the last graph is one
/// where no other kept row reuses it.
fn candidates(arena: &Arena, matches: &Matches, kept: &Kept, forced: &[bool]) -> Candidates {
    if kept.rows.is_empty() && arena.kept.iter().all(|&at| at == NONE) {
        return Candidates::default();
    }
    let mut matched = vec![false; arena.kept.len()];
    let mut here = Vec::new();
    for (at, (&row, &reused)) in kept.rows.iter().zip(&kept.reused).enumerate() {
        if reused == NONE || forced.get(at).copied().unwrap_or(false) {
            here.push(at);
        } else {
            matched[matches.equal[row]] = true;
        }
    }
    let there = arena
        .kept
        .iter()
        .zip(matched)
        .filter(|(at, matched)| **at != NONE && !matched)
        .map(|(at, _)| *at)
        .collect();
    Candidates { here, there }
}

/// Every position of an arena of `here` records and of `there`.
fn all(here: usize, there: usize) -> Candidates {
    Candidates {
        here: (0..here).collect(),
        there: (0..there).collect(),
    }
}

macro_rules! patch {
    (
        entities { $($entity:ident,)* }
        procedurals { $($procedural:ident,)* }
        natives { $($native:ident,)* }
    ) => {
        /// What each arena of the last decoded graph leaves for the next.
        #[derive(Default)]
        #[cfg_attr(test, derive(Clone))]
        struct Arenas {
            $($entity: Arena,)*
            $($procedural: Arena,)*
            $($native: Arena,)*
            unknowns: Arena,
            attributes: Arena,
        }

        /// The matches of each arena of a graph.
        struct AllMatches {
            $($entity: Matches,)*
            $($procedural: Matches,)*
            $($native: Matches,)*
            unknowns: Matches,
            attributes: Matches,
        }

        /// The kept rows of each arena of a graph.
        struct AllKept {
            $($entity: Kept,)*
            $($procedural: Kept,)*
            $($native: Kept,)*
            unknowns: Kept,
            attributes: Kept,
        }

        impl Arenas {
            fn matches(
                &mut self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                asm: &AsmBrep,
                origins: Option<&Origins>,
                added: &mut Vec<Link>,
            ) -> Result<AllMatches, CodecError> {
                Ok(AllMatches {
                    $($entity: self.$entity.matches(ctx, graph, &asm.$entity, origins.map(|origins| origins.$entity.as_slice()), added)?,)*
                    $($procedural: self.$procedural.matches(ctx, graph, &asm.$procedural, origins.map(|origins| origins.$procedural.as_slice()), added)?,)*
                    $($native: self.$native.matches(ctx, graph, &asm.$native, origins.map(|origins| origins.$native.as_slice()), added)?,)*
                    unknowns: self.unknowns.matches(ctx, graph, &asm.unknowns, origins.map(|origins| origins.unknowns.as_slice()), added)?,
                    attributes: self.attributes.matches(ctx, graph, &asm.attributes, origins.map(|origins| origins.attributes.as_slice()), added)?,
                })
            }

            fn kept(&self, matches: &AllMatches, visited: &[bool]) -> AllKept {
                AllKept {
                    $($entity: self.$entity.kept(&matches.$entity, visited),)*
                    $($procedural: self.$procedural.kept(&matches.$procedural, visited),)*
                    $($native: self.$native.kept(&matches.$native, visited),)*
                    unknowns: self.unknowns.kept(&matches.unknowns, visited),
                    attributes: self.attributes.kept(&matches.attributes, visited),
                }
            }

            /// Whether no entity arena of the graph holds two rows with one
            /// key, a node of `graph`.
            fn unique(matches: &AllMatches, graph: &Graph) -> bool {
                let mut seen = vec![false; graph.out.len()];
                true $(&& unique(&matches.$entity.keys, &mut seen))*
            }

            fn commit(&mut self, matches: AllMatches, kept: AllKept) {
                $(self.$entity.commit(matches.$entity, kept.$entity);)*
                $(self.$procedural.commit(matches.$procedural, kept.$procedural);)*
                $(self.$native.commit(matches.$native, kept.$native);)*
                self.unknowns.commit(matches.unknowns, kept.unknowns);
                self.attributes.commit(matches.attributes, kept.attributes);
            }
        }

        impl AllKept {
            fn check_native(
                &self,
                ctx: &DecodeContext<'_>,
                qualify: &mut Qualify<'_>,
                asm: &AsmBrep,
            ) -> Result<(), CodecError> {
                within(ctx, &ASM_ROW, || {
                    // A reused row already qualified in this namespace.
                    $(for (&row, &prior) in self.$native.rows.iter().zip(&self.$native.reused) {
                        if prior == NONE {
                            qualify.check(ctx, &asm.$native[row])?;
                        }
                    })*
                    Ok(())
                })
            }

            /// The kept rows of the entity, procedural and unknown arenas of
            /// `asm`, qualified.
            fn qualified(
                &self,
                ctx: &DecodeContext<'_>,
                qualify: &mut Qualify<'_>,
                asm: &AsmBrep,
            ) -> Result<AsmBrep, CodecError> {
                within(ctx, &ASM_ROW, || {
                    Ok(AsmBrep {
                        $($entity: self.$entity.rows.iter()
                            .map(|&row| qualify.row(ctx, asm.$entity[row].clone()))
                            .collect::<Result<_, _>>()?,)*
                        $($procedural: self.$procedural.rows.iter()
                            .map(|&row| qualify.row(ctx, asm.$procedural[row].clone()))
                            .collect::<Result<_, _>>()?,)*
                        unknowns: self.unknowns.rows.iter()
                            .map(|&row| qualify.row(ctx, asm.unknowns[row].clone()))
                            .collect::<Result<_, _>>()?,
                        ..AsmBrep::default()
                    })
                })
            }
        }
    };
}
patch!(
    entities {
        bodies, regions, shells, faces, loops, coedges, edges, vertices, points, surfaces,
        curves, pcurves,
    }
    procedurals {
        procedural_surfaces, procedural_curves,
    }
    natives {
        edge_continuities, edge_ownerships, vertex_ownerships, face_sidedness, face_native_keys,
        tolerant_vertex_tails, tolerant_edge_tails, tolerant_coedge_parameters,
        mesh_surface_sentinels, wire_topologies, transform_hints, body_native_keys,
    }
);

/// What the records of the last decoded graph of a walk leave for the next.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Patch {
    /// The units of the last decoded record table, and its graph.
    pub(super) units: StreamUnits,
    graph: Graph,
    arenas: Arenas,
    /// What the admission of the records of the last decoded graph gave.
    admitted: live::Admitted,
    lookup: live::Lookup,
    /// The sequence number of the last decoded graph; none before the
    /// first.
    sequence: Option<u64>,
    /// The number of procedural surface and curve records of its records.
    procedurals: (usize, usize),
    /// Whether no entity arena of it holds two rows with one key.
    unique: bool,
    /// Reused link buffer across arena matches.
    scratch_added: Vec<Link>,
}

/// The records of a graph that a patch gives, and what the patch keeps of
/// the graph once the caller takes them.
pub(super) struct Patched {
    pub(super) records: StateRecords,
    matches: AllMatches,
    kept: AllKept,
    admitted: live::Admitted,
    procedurals: (usize, usize),
    unique: bool,
    /// What restores the records of the last state, where the records are
    /// built from them.
    undo: Option<live::Undo>,
}

impl Patched {
    /// The records of the last state that the records were built from.
    pub(super) fn restore(self) -> Option<StateRecords> {
        let undo = self.undo?;
        undo.restore(&self.kept, self.records.records, self.records.unknowns)
    }
}

/// The records of a graph decoded from all its kept rows.
struct Full {
    records: Topology,
    unknowns: Vec<UnknownRecord>,
    notes: Vec<Note>,
    projected_ends: usize,
    admitted: live::Admitted,
}

impl Patch {
    /// The records of `asm` that the bodies `selected` reach, as
    /// [`super::StateDecoder::fresh`] of `decoder` gives them, numbered
    /// `sequence`. `origins` names the row of the last graph that each row
    /// of `asm` is; with none, no row is one. Where the sink gave back the
    /// records of the last decoded graph to `decoder`, the records may take
    /// them; the records that they do not take are those of the records'
    /// `prior`. An error leaves the records given back as they are. The
    /// patch is left for [`Patch::commit`] or to be dropped.
    pub(super) fn records(
        &mut self,
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        asm: &AsmBrep,
        origins: Option<&Origins>,
        selected: &[BodyId],
        sequence: u64,
    ) -> Result<Patched, CodecError> {
        let mut qualify = Qualify::new(decoder.blob.namespace)
            .map_err(|()| CodecError::malformed("an F3D blob namespace does not qualify ids"))?;
        let matches =
            self.arenas
                .matches(ctx, &mut self.graph, asm, origins, &mut self.scratch_added)?;
        let native = asm
            .body_native_keys
            .iter()
            .map(|native| native.body.as_str())
            .collect::<std::collections::HashSet<_>>();
        let mut seeds = Vec::new();
        for body in selected.iter().map(BodyId::as_str).chain(
            asm.bodies
                .iter()
                .map(|body| body.id.as_str())
                .filter(|body| !native.contains(body)),
        ) {
            seeds.push(self.graph.node(body)?);
        }
        let visited = self.graph.reach(&seeds);
        let keeps = |id: &str| {
            self.graph
                .find(id)
                .is_some_and(|node| visited.get(node).copied().unwrap_or(false))
        };
        let kept = self.arenas.kept(&matches, &visited);

        kept.check_native(ctx, &mut qualify, asm)?;
        let attributes = kept.attributes.rows.len();
        Self::check_links(ctx, &mut qualify, asm, &kept)?;
        within(ctx, &ASM_ROW, || {
            for record in &asm.annotation_records {
                if keeps(record.id.as_str()) {
                    qualify.check(ctx, record)?;
                }
            }
            for face in &asm.unbounded_faces {
                if keeps(face.face.as_str()) {
                    qualify.check(ctx, face)?;
                }
            }
            for edge in &asm.undecoded_procedural_curve_edges {
                if keeps(edge.edge.as_str()) {
                    qualify.check(ctx, edge)?;
                }
            }
            for edge in &asm.approximated_procedural_curve_edges {
                if keeps(edge.edge.as_str()) {
                    qualify.check(ctx, edge)?;
                }
            }
            Ok(())
        })?;
        within(ctx, &ASM_FIELD, || {
            qualify.check(ctx, &asm.stats)?;
            qualify.check(ctx, &asm.withheld)
        })?;

        let unique = Arenas::unique(&matches, &self.graph);
        let mut dirty = match self.sequence {
            Some(prior) if unique && self.unique => Some(Dirty {
                prior,
                arenas: self.dirty(asm, &matches, &kept),
            }),
            _ => None,
        };
        let mut prior = decoder.prior.borrow_mut();
        let follows = prior
            .as_ref()
            .is_some_and(|prior| Some(prior.sequence) == self.sequence);
        let built = match &mut dirty {
            Some(dirty) if follows => {
                #[cfg(test)]
                let expected = {
                    let arena = cadmpeg_core::decode::DecodeArena::new();
                    let local = ctx.checkpoint().resume(&arena);
                    Qualify::new(decoder.blob.namespace)
                        .ok()
                        .and_then(|mut qualify| {
                            Self::full(&local, decoder, &mut qualify, asm, &kept, attributes).ok()
                        })
                };
                let built = live::build(
                    live::Inputs {
                        ctx,
                        qualify: &mut qualify,
                        prefix: decoder.prefix,
                        tolerances: decoder.tolerances,
                        graph: &self.graph,
                        lookup: &mut self.lookup,
                        asm,
                        matches: &matches,
                        kept: &kept,
                        dirty: &mut dirty.arenas,
                        attributes,
                    },
                    &mut prior,
                    &self.admitted,
                )?;
                #[cfg(test)]
                if let (Some(built), Some(expected)) = (&built, &expected) {
                    assert_eq!(
                        (
                            &built.records,
                            &built.unknowns,
                            &built.notes,
                            built.projected_ends,
                            &built.admitted,
                        ),
                        (
                            &expected.records,
                            &expected.unknowns,
                            &expected.notes,
                            expected.projected_ends,
                            &expected.admitted,
                        ),
                        "the records built from the last state differ from those of all kept rows"
                    );
                }
                built
            }
            _ => None,
        };
        let (full, undo) = match built {
            Some(built) => {
                if let Err(error) = qualify.finish() {
                    *prior = built.undo.restore(&kept, built.records, built.unknowns);
                    return Err(error);
                }
                let full = Full {
                    records: built.records,
                    unknowns: built.unknowns,
                    notes: built.notes,
                    projected_ends: built.projected_ends,
                    admitted: built.admitted,
                };
                (full, Some(built.undo))
            }
            None => (
                Self::full(ctx, decoder, &mut qualify, asm, &kept, attributes)?,
                None,
            ),
        };
        let procedurals = (
            full.records.procedural_surfaces.len(),
            full.records.procedural_curves.len(),
        );
        Ok(Patched {
            records: StateRecords {
                projected_ends: full.projected_ends,
                records: full.records,
                unknowns: full.unknowns,
                notes: full.notes,
                helix_axes_assumed: asm.stats.helix_axes_assumed,
                sequence,
                dirty,
                prior: None,
            },
            matches,
            kept,
            admitted: full.admitted,
            procedurals,
            unique,
            undo,
        })
    }

    /// The records of the kept rows of `asm`, each qualified, transferred,
    /// admitted and given the identity prefix of `decoder`, as
    /// [`super::StateDecoder::fresh`] gives them.
    fn full(
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        qualify: &mut Qualify<'_>,
        asm: &AsmBrep,
        kept: &AllKept,
        attributes: usize,
    ) -> Result<Full, CodecError> {
        let mut graph = kept.qualified(ctx, qualify, asm)?;
        qualify.finish()?;
        let mut scratch = CadIr::empty();
        scratch.tolerances = *decoder.tolerances;
        cadmpeg_asm::brep::transfer::transfer_state_geometry(
            ctx,
            &mut scratch.geometry,
            &mut graph,
            attributes,
        )?;
        let admission = geometry_admission::admit_parts(ctx, &mut scratch)?;
        let mut admitted = live::Admitted {
            edges: admission.edges,
            supports: admission.supports,
        };
        let mut unknowns = std::mem::take(&mut graph.unknowns);
        let mut notes = Vec::new();
        notes.extend(admission.replaced.into_iter().map(|slot| {
            Note::SpringPcurve {
                curve: scratch.geometry.procedural_curves[slot]
                    .id
                    .as_str()
                    .to_owned(),
            }
        }));
        let mut records = scratch.geometry;
        super::prefix_records(ctx, decoder.prefix, &mut records, &mut unknowns, &mut notes)?;
        for note in admitted
            .edges
            .iter_mut()
            .flat_map(|projection| &mut projection.notes)
            .chain(admitted.supports.iter_mut().flatten())
        {
            super::prefix_note(decoder.prefix, note);
        }
        let mut projected_ends = 0;
        let mut all = Vec::new();
        for projection in &admitted.edges {
            projected_ends += projection.projected;
            all.extend(projection.notes.iter().cloned());
        }
        all.extend(admitted.supports.iter().flatten().cloned());
        all.append(&mut notes);
        Ok(Full {
            records,
            unknowns,
            notes: all,
            projected_ends,
            admitted,
        })
    }

    /// Keeps the rows of `asm` and what `patched` made of them for the
    /// next graph.
    pub(super) fn commit(&mut self, asm: AsmBrep, patched: Patched) -> StateRecords {
        self.arenas.commit(patched.matches, patched.kept);
        self.units.keep(asm);
        self.admitted = patched.admitted;
        self.sequence = Some(patched.records.sequence);
        self.procedurals = patched.procedurals;
        self.unique = patched.unique;
        let mut records = patched.records;
        records.prior = patched.undo.map(|undo| undo.removed.records);
        records
    }

    /// Qualifies each kept attribute that reuses no kept attribute of the
    /// last graph, and the links of the graph that it derives.
    fn check_links(
        ctx: &DecodeContext<'_>,
        qualify: &mut Qualify<'_>,
        asm: &AsmBrep,
        kept: &AllKept,
    ) -> Result<(), CodecError> {
        let attributes = kept
            .attributes
            .rows
            .iter()
            .zip(&kept.attributes.reused)
            .filter(|(_, reused)| **reused == NONE)
            .map(|(row, _)| asm.attributes[*row].clone())
            .collect::<Vec<_>>();
        if attributes.is_empty() {
            return Ok(());
        }
        within(ctx, &ASM_ROW, || {
            for attribute in &attributes {
                qualify.check(ctx, attribute)?;
            }
            Ok(())
        })?;
        let links = Brep::from_asm(AsmBrep {
            attributes,
            ..AsmBrep::default()
        })?;
        within(ctx, &LINK_ROW, || {
            for link in &links.sketch_curve_links {
                qualify.check(ctx, link)?;
            }
            for link in &links.persistent_design_links {
                qualify.check(ctx, link)?;
            }
            for tag in &links.persistent_subentity_tags {
                qualify.check(ctx, tag)?;
            }
            for timestamp in &links.creation_timestamps {
                qualify.check(ctx, timestamp)?;
            }
            Ok(())
        })
    }

    /// The candidates of the records of a graph against those of the last
    /// graph.
    fn dirty(&self, asm: &AsmBrep, matches: &AllMatches, kept: &AllKept) -> DirtyArenas {
        // A procedural surface or curve changes the record of its owner.
        let surfaces = changed(
            &self.arenas.procedural_surfaces,
            &matches.procedural_surfaces,
            &kept.procedural_surfaces,
        );
        let curves = changed(
            &self.arenas.procedural_curves,
            &matches.procedural_curves,
            &kept.procedural_curves,
        );
        let owners_0 = if surfaces.is_empty() {
            Vec::new()
        } else {
            owned(
                &surfaces.iter().map(|(key, _, _)| *key).collect(),
                &matches.surfaces,
                &kept.surfaces,
            )
        };
        let owners_1 = if curves.is_empty() {
            Vec::new()
        } else {
            owned(
                &curves.iter().map(|(key, _, _)| *key).collect(),
                &matches.curves,
                &kept.curves,
            )
        };
        let owners = (owners_0, owners_1);
        // A subset curve changes the parameters of the records on it.
        let mut subsets = std::collections::HashSet::<usize>::new();
        for (key, row, here) in curves {
            let subset = if here {
                matches.procedural_curves.subsets[row]
            } else {
                self.arenas.procedural_curves.subsets[row]
            };
            if subset {
                subsets.insert(key);
            }
        }
        let mut on_subsets = (
            vec![false; kept.edges.rows.len()],
            vec![false; kept.coedges.rows.len()],
        );
        if !subsets.is_empty() {
            let on = |curve: Option<&CurveId>| {
                curve
                    .and_then(|curve| self.graph.find(curve.as_str()))
                    .is_some_and(|node| subsets.contains(&node))
            };
            for (at, &row) in kept.edges.rows.iter().enumerate() {
                on_subsets.0[at] = on(asm.edges[row].curve());
            }
            for (at, &row) in kept.coedges.rows.iter().enumerate() {
                on_subsets.1[at] = on(asm.coedges[row]
                    .use_curve
                    .as_ref()
                    .map(|use_curve| &use_curve.curve));
            }
        }
        let curves = candidates(
            &self.arenas.curves,
            &matches.curves,
            &kept.curves,
            &owners.1,
        );
        let vertices = candidates(
            &self.arenas.vertices,
            &matches.vertices,
            &kept.vertices,
            &[],
        );
        let points = candidates(&self.arenas.points, &matches.points, &kept.points, &[]);
        // An edge projection reads its curve, its vertices and their points.
        let mut edges = projects(
            &self.graph,
            matches,
            kept,
            [&curves.here, &vertices.here, &points.here],
        );
        for (edge, on_subset) in edges.iter_mut().zip(on_subsets.0) {
            *edge |= on_subset;
        }
        DirtyArenas {
            bodies: candidates(&self.arenas.bodies, &matches.bodies, &kept.bodies, &[]),
            regions: candidates(&self.arenas.regions, &matches.regions, &kept.regions, &[]),
            shells: candidates(&self.arenas.shells, &matches.shells, &kept.shells, &[]),
            faces: candidates(&self.arenas.faces, &matches.faces, &kept.faces, &[]),
            loops: candidates(&self.arenas.loops, &matches.loops, &kept.loops, &[]),
            coedges: candidates(
                &self.arenas.coedges,
                &matches.coedges,
                &kept.coedges,
                &on_subsets.1,
            ),
            edges: candidates(&self.arenas.edges, &matches.edges, &kept.edges, &edges),
            vertices,
            points,
            surfaces: candidates(
                &self.arenas.surfaces,
                &matches.surfaces,
                &kept.surfaces,
                &owners.0,
            ),
            curves,
            subds: Candidates::default(),
            pcurves: candidates(&self.arenas.pcurves, &matches.pcurves, &kept.pcurves, &[]),
            procedural_surfaces: all(kept.procedural_surfaces.rows.len(), self.procedurals.0),
            procedural_curves: all(kept.procedural_curves.rows.len(), self.procedurals.1),
        }
    }
}

/// The key, row and graph of each kept row of an arena of a graph that
/// reuses no kept row of the last graph, `true` for the graph, and of each
/// kept row of the last graph that no kept row reuses, `false`.
fn changed(arena: &Arena, matches: &Matches, kept: &Kept) -> Vec<(usize, usize, bool)> {
    let mut keys = Vec::new();
    let mut reused = vec![false; arena.kept.len()];
    for (&row, &at) in kept.rows.iter().zip(&kept.reused) {
        if at == NONE {
            keys.push((matches.keys[row], row, true));
        } else {
            reused[matches.equal[row]] = true;
        }
    }
    for (before, &at) in arena.kept.iter().enumerate() {
        if at != NONE && !reused[before] {
            keys.push((arena.keys[before], before, false));
        }
    }
    keys
}

/// Of each kept edge, whether its projection reads one of the kept curves
/// `curves`, vertices `vertices` or points `points`: the edge refers to it,
/// or to a vertex that refers to it.
fn projects(
    graph: &Graph,
    matches: &AllMatches,
    kept: &AllKept,
    [curves, vertices, points]: [&[usize]; 3],
) -> Vec<bool> {
    const DECODED: u8 = 1;
    const VERTEX: u8 = 2;
    if curves.is_empty() && vertices.is_empty() && points.is_empty() {
        return vec![false; kept.edges.rows.len()];
    }
    let mut nodes = vec![0_u8; graph.out.len()];
    let mut mark =
        |matches: &Matches, kept: &Kept, positions: &mut dyn Iterator<Item = usize>, flag: u8| {
            for position in positions {
                let node = kept
                    .rows
                    .get(position)
                    .and_then(|&row| matches.keys.get(row))
                    .and_then(|&key| nodes.get_mut(key));
                if let Some(node) = node {
                    *node |= flag;
                }
            }
        };
    mark(
        &matches.vertices,
        &kept.vertices,
        &mut (0..kept.vertices.rows.len()),
        VERTEX,
    );
    mark(
        &matches.curves,
        &kept.curves,
        &mut curves.iter().copied(),
        DECODED,
    );
    mark(
        &matches.vertices,
        &kept.vertices,
        &mut vertices.iter().copied(),
        DECODED,
    );
    mark(
        &matches.points,
        &kept.points,
        &mut points.iter().copied(),
        DECODED,
    );
    let flags = |node: u32| nodes.get(index_from_u32(node)).copied().unwrap_or(0);
    kept.edges
        .rows
        .iter()
        .map(|&row| {
            let Some(out) = matches
                .edges
                .keys
                .get(row)
                .and_then(|&key| graph.out.get(key))
            else {
                return false;
            };
            out.iter().any(|&node| {
                flags(node) & DECODED != 0
                    || flags(node) & VERTEX != 0
                        && graph.out[index_from_u32(node)]
                            .iter()
                            .any(|&point| flags(point) & DECODED != 0)
            })
        })
        .collect()
}

/// Of each kept row, whether its key is one of `keys`.
fn owned(keys: &std::collections::HashSet<usize>, matches: &Matches, kept: &Kept) -> Vec<bool> {
    let mut forced = vec![false; kept.rows.len()];
    if !keys.is_empty() {
        for (at, &row) in kept.rows.iter().enumerate() {
            forced[at] = keys.contains(&matches.keys[row]);
        }
    }
    forced
}

/// Asserts that `dirty` names each record of `after` and of `before`, the
/// records decoded before it, that may differ: the other records of each
/// arena of the two are equal by id, and no candidate takes the id of such a
/// record of the other state.
#[cfg(test)]
pub(super) fn verify(
    dirty: &Dirty,
    before: &cadmpeg_ir::document::Topology,
    after: &cadmpeg_ir::document::Topology,
) {
    use cadmpeg_ir::schema::ArenaRecord;
    use std::collections::{HashMap, HashSet};

    fn split<'r, R: ArenaRecord>(
        rows: &'r [R],
        candidates: &[usize],
    ) -> (HashMap<&'r str, &'r R>, HashSet<&'r str>) {
        let mut candidate = vec![false; rows.len()];
        for &at in candidates {
            candidate[at] = true;
        }
        let mut others = HashMap::new();
        let mut ids = HashSet::new();
        for (row, candidate) in rows.iter().zip(candidate) {
            if candidate {
                ids.insert(row.record_identity());
            } else {
                assert!(
                    others.insert(row.record_identity(), row).is_none(),
                    "a record id repeats"
                );
            }
        }
        (others, ids)
    }

    fn arena<R: ArenaRecord + PartialEq + std::fmt::Debug>(
        name: &str,
        before: &[R],
        after: &[R],
        candidates: &Candidates,
    ) {
        let (here, here_ids) = split(after, &candidates.here);
        let (there, there_ids) = split(before, &candidates.there);
        assert_eq!(here, there, "the records of {name} named clean differ");
        assert!(
            here_ids.iter().all(|id| !there.contains_key(id))
                && there_ids.iter().all(|id| !here.contains_key(id)),
            "a candidate of {name} takes the id of a clean record"
        );
    }

    macro_rules! arenas {
        ($($field:ident),*) => {$(
            arena(stringify!($field), &before.$field, &after.$field, &dirty.arenas.$field);
        )*};
    }
    arenas!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
}
