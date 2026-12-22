// SPDX-License-Identifier: Apache-2.0
//! The graphs of the record tables of one stream, decoded by unit.
//!
//! A unit of a record table is a set of its records that references join:
//! two records are in one unit where one refers to the other. A pass of the
//! graph decode derives the rows of a record from that record and from the
//! records it reaches through references, so the rows of a unit follow from
//! the records of the unit alone. Two values of a graph span its units: the
//! counts of its [`Stats`], which sum over the units, and the ordinal of each
//! keyed body, which is the body's position among the keyed bodies.
//!
//! [`StreamUnits`] keeps, for the record tables of one stream, the units of
//! the last table it decoded, the resource operations that decoding each unit
//! made, and the rows of that table's graph with the pass and the record that
//! emitted each row. The next table decodes alone each unit whose records the
//! last table does not hold as they are. It takes the rows of every other
//! unit from the last graph and replays that unit's operations. A row of a
//! unit that decodes again is the row of the last graph that the same pass
//! emitted for the same record at the same place, where the two are equal.
//! The rows of each arena take the order that the decode of the whole table
//! gives them: the order of the passes that emit them, then of the records.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;

use super::records::BodyNativeKey;
use super::{
    asm_arenas, ApproximatedProceduralCurveEdge, AsmBrep, FastMap, FastSet, Purpose, Stats,
    UnboundedFace, UndecodedProceduralCurveEdge,
};
use crate::ids::IdFormat;
use crate::sab::{Record, Token, TokenSlice};
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::ids::BodyId;

#[cfg(test)]
mod floats;

/// The origin of a row that the last graph does not hold.
pub const NEW: u32 = u32::MAX;

/// No unit or record.
const NONE: usize = usize::MAX;

macro_rules! count {
    ($($arena:ident),*) => {
        /// The number of row arenas of an [`AsmBrep`].
        const ARENAS: usize = [$(stringify!($arena)),*].len();

        /// The number of rows of each arena of `graph`.
        fn lens(graph: &AsmBrep) -> [usize; ARENAS] {
            [$(graph.$arena.len()),*]
        }
    };
}
asm_arenas!(count);

/// Which record slots changed since the last decoded table of a stream.
#[derive(Clone, Copy, Debug)]
pub enum TableDelta<'a> {
    /// No slot delta is supplied; compare the whole table or decode fresh.
    Full,
    /// Only these sorted slot indices changed (inserted, updated, or deleted)
    /// since the last decoded table.
    Changed {
        /// Sorted changed slot indices.
        slots: &'a [i64],
    },
}

/// A pass of the graph decode that emits rows, in the order the decode runs
/// the passes.
#[derive(Clone, Copy)]
pub(crate) enum Pass {
    Faces,
    WireShells,
    Carriers,
    Pcurves,
    Points,
    Vertices,
    Edges,
    Coedges,
    Loops,
    FaceRows,
    Shells,
    Containers,
    SavedEdges,
    Attributes,
    InheritedAttributes,
    Unknowns,
    PointEdges,
    End,
}

impl Pass {
    fn ordinal(self) -> u64 {
        match self {
            Self::Faces => 1,
            Self::WireShells => 2,
            Self::Carriers => 3,
            Self::Pcurves => 4,
            Self::Points => 5,
            Self::Vertices => 6,
            Self::Edges => 7,
            Self::Coedges => 8,
            Self::Loops => 9,
            Self::FaceRows => 10,
            Self::Shells => 11,
            Self::Containers => 12,
            Self::SavedEdges => 13,
            Self::Attributes => 14,
            Self::InheritedAttributes => 15,
            Self::Unknowns => 16,
            Self::PointEdges => 17,
            Self::End => 18,
        }
    }
}

/// The order of the rows that `pass` emits for the record `index`.
fn key(pass: Pass, index: usize) -> u64 {
    (pass.ordinal() << 48) | (u64_from_index(index) & ((1 << 48) - 1))
}

/// The rows of one arena that one pass emits for one record of one unit.
#[derive(Clone, Copy, Debug)]
struct Run {
    key: u64,
    unit: u32,
    len: u32,
    start: u32,
    local_start: u32,
}

/// The pass and record that emitted each row of each arena of a graph.
#[derive(Clone)]
pub struct RowOrder {
    /// The pass of the last mark.
    pass: Pass,
    /// The order of the rows emitted since the last mark.
    key: u64,
    /// The number of rows of each arena at the last mark.
    lens: [usize; ARENAS],
    runs: [Vec<Run>; ARENAS],
    /// Whether an arena lost rows that an earlier mark counted.
    broken: bool,
    /// True when recording order for a full `HistoryUnit` batch rather than a
    /// slim `Unit` decode.
    pub(crate) full_history: bool,
}

impl RowOrder {
    /// Creates a row-order tracker for a full [`Purpose::HistoryUnit`] batch.
    pub(crate) fn for_history() -> Self {
        Self {
            full_history: true,
            ..Self::default()
        }
    }
}

impl Default for RowOrder {
    fn default() -> Self {
        Self {
            pass: Pass::End,
            key: 0,
            lens: [0; ARENAS],
            runs: std::array::from_fn(|_| Vec::new()),
            broken: false,
            full_history: false,
        }
    }
}

impl RowOrder {
    #[inline]
    fn mark_one(&mut self, arena: usize, len: usize) {
        let last = &mut self.lens[arena];
        if len == *last {
            return;
        }
        match len.checked_sub(*last) {
            Some(grown) => {
                if let (Ok(grown_u32), Ok(start_u32)) = (u32::try_from(grown), u32::try_from(*last))
                {
                    self.runs[arena].push(Run {
                        key: self.key,
                        unit: u32::MAX,
                        len: grown_u32,
                        start: start_u32,
                        local_start: start_u32,
                    });
                } else {
                    self.broken = true;
                }
            }
            None => self.broken = true,
        }
        *last = len;
    }

    fn at(&mut self, key: u64, lens: &[usize; ARENAS]) {
        for (arena, &len) in lens.iter().enumerate() {
            self.mark_one(arena, len);
        }
        self.key = key;
    }
}

macro_rules! arena_names {
    ($($arena:ident),*) => {
        const ARENA_NAMES: [&str; ARENAS] = [$(stringify!($arena)),*];
    };
}
asm_arenas!(arena_names);

const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Partitions `records` into disjoint connected-component batches packed
/// greedily into up to `workers * 2` balanced groups of indices into `records`.
pub fn partition_record_batches(
    records: &[impl AsRef<Record>],
    workers: usize,
) -> Result<Vec<Vec<usize>>, CodecError> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let slot_to_pos = PersistentSlotIndex::build(records)?;
    let mut parent: Vec<usize> = (0..records.len()).collect();
    for (pos, rec) in records.iter().enumerate() {
        for target_slot in references(rec.as_ref()) {
            if let Some(target_pos) = slot_to_pos.position(target_slot) {
                let (a, b) = (find(&mut parent, pos), find(&mut parent, target_pos));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    let mut components = FastMap::<usize, Vec<usize>>::default();
    for pos in 0..records.len() {
        components
            .entry(find(&mut parent, pos))
            .or_default()
            .push(pos);
    }
    let mut units: Vec<Vec<usize>> = components.into_values().collect();
    units.sort_by_key(|u| (std::cmp::Reverse(u.len()), u[0]));
    let batch_count = workers
        .checked_mul(2)
        .unwrap_or(units.len())
        .max(1)
        .min(units.len());
    let mut batches: Vec<(usize, Vec<usize>)> = (0..batch_count).map(|_| (0, Vec::new())).collect();
    for unit in units {
        if let Some((load, members)) = batches.iter_mut().min_by_key(|(load, _)| *load) {
            *load += unit.len();
            members.extend(unit);
        }
    }
    let mut out = Vec::with_capacity(batches.len());
    for (_, mut members) in batches {
        if !members.is_empty() {
            members.sort_unstable();
            out.push(members);
        }
    }
    Ok(out)
}

/// Decodes one connected-component batch with full `DecodePurpose::History`
/// semantics while recording row order for deterministic merging.
///
/// # Errors
///
/// Returns any error from the underlying graph decode.
pub fn decode_history_batch(
    ctx: &DecodeContext<'_>,
    records: &[&Record],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    format: IdFormat,
    subtypes: &crate::nurbs::toks::SubtypeTable,
) -> Result<AsmBrep, CodecError> {
    super::decode_graph(
        ctx,
        records,
        (header, subtypes),
        "history",
        format,
        Purpose::HistoryUnit(bytes),
        None,
    )
}

/// Merges batch graphs produced by [`decode_history_batch`] in exact
/// `Run::key` order across every arena and updates body ordinals.
///
/// # Errors
///
/// Returns an error if any batch lacks row-order metadata or emits rows
/// outside its recorded runs.
pub fn merge_history_batches(mut batches: Vec<AsmBrep>) -> Result<AsmBrep, CodecError> {
    if batches.is_empty() {
        return Ok(AsmBrep::default());
    }
    let mut orders = Vec::with_capacity(batches.len());
    for batch in &mut batches {
        let order = batch
            .order
            .take()
            .ok_or_else(|| malformed("a history batch decode records no order"))?;
        if order.broken {
            return Err(malformed("a history batch decode drops rows it emitted"));
        }
        orders.push(order);
    }
    let mut out = AsmBrep::default();
    let mut arena = 0_usize;
    macro_rules! merge_batch_arenas {
        ($($name:ident),*) => {$(
            let mut pending = Vec::new();
            let mut sources = Vec::with_capacity(batches.len());
            let mut total_rows = 0_usize;
            for (src, (batch, order)) in batches.iter_mut().zip(&mut orders).enumerate() {
                let rows = std::mem::take(&mut batch.$name);
                let runs = std::mem::take(&mut order.runs[arena]);
                if !rows.is_empty() && runs.is_empty() {
                    return Err(order_error());
                }
                let run_sum: usize = runs.iter().map(|r| index_from_u32(r.len)).sum();
                if run_sum != rows.len() {
                    return Err(order_error());
                }
                total_rows += rows.len();
                for run in runs {
                    pending.push((run.key, src, run.len));
                }
                sources.push(rows.into_iter());
            }
            if !pending.is_empty() {
                pending.sort_unstable_by_key(|&(key, src, _)| (key, src));
                out.$name.reserve(total_rows);
                for (_, src, len_u32) in pending {
                    let len = index_from_u32(len_u32);
                    out.$name.extend(sources[src].by_ref().take(len));
                }
            }
            arena += 1;
        )*};
    }
    asm_arenas!(merge_batch_arenas);
    debug_assert_eq!(arena, ARENAS);
    for (ordinal, key) in out.body_native_keys.iter_mut().enumerate() {
        key.body_ordinal = u32::try_from(ordinal)
            .map_err(|_| malformed("ASM native record index exceeds the u32 range"))?;
    }
    for batch in &mut batches {
        stats_add(&mut out.stats, &batch.stats);
        out.chain_order
            .body_regions
            .extend(std::mem::take(&mut batch.chain_order.body_regions));
        out.chain_order
            .shell_faces
            .extend(std::mem::take(&mut batch.chain_order.shell_faces));
    }
    Ok(out)
}

/// Returns the arena index corresponding to an `AsmBrep` field name.
#[must_use]
pub const fn arena_index(name: &str) -> Option<usize> {
    arena_idx(name)
}

const fn arena_idx(name: &str) -> Option<usize> {
    let target = name.as_bytes();
    let mut i = 0;
    while i < ARENA_NAMES.len() {
        if bytes_eq(ARENA_NAMES[i].as_bytes(), target) {
            return Some(i);
        }
        i += 1;
    }
    None
}

macro_rules! mark_arena {
    ($order:expr, $self:expr, $arena:ident) => {
        if let Some(idx) = const { arena_idx(stringify!($arena)) } {
            $order.mark_one(idx, $self.$arena.len());
        }
    };
}

impl AsmBrep {
    /// Starts the rows that `pass` emits for the record `index`, where the
    /// decode records the order of the rows.
    pub(crate) fn mark(&mut self, pass: Pass, index: usize) {
        let Some(order) = self.order.as_deref_mut() else {
            return;
        };
        let next_key = key(pass, index);
        let prev = order.pass;
        order.pass = pass;
        if matches!(pass, Pass::End) || matches!(prev, Pass::End) {
            let lens = lens(self);
            if let Some(order) = self.order.as_deref_mut() {
                order.at(next_key, &lens);
            }
            return;
        }
        match prev {
            Pass::Points => mark_arena!(order, self, points),
            Pass::Vertices => {
                mark_arena!(order, self, vertices);
                mark_arena!(order, self, vertex_ownerships);
                mark_arena!(order, self, tolerant_vertex_tails);
            }
            Pass::Edges => {
                mark_arena!(order, self, edges);
                mark_arena!(order, self, edge_continuities);
                mark_arena!(order, self, edge_ownerships);
                mark_arena!(order, self, tolerant_edge_tails);
                mark_arena!(order, self, undecoded_procedural_curve_edges);
                mark_arena!(order, self, approximated_procedural_curve_edges);
            }
            Pass::Coedges => {
                mark_arena!(order, self, coedges);
                mark_arena!(order, self, tolerant_coedge_parameters);
                mark_arena!(order, self, pcurves);
                mark_arena!(order, self, curves);
                mark_arena!(order, self, procedural_curves);
            }
            Pass::Loops => mark_arena!(order, self, loops),
            Pass::FaceRows => {
                mark_arena!(order, self, faces);
                mark_arena!(order, self, face_sidedness);
                mark_arena!(order, self, face_native_keys);
                mark_arena!(order, self, unbounded_faces);
            }
            Pass::Shells => {
                mark_arena!(order, self, shells);
                mark_arena!(order, self, unknowns);
            }
            Pass::Carriers => {
                mark_arena!(order, self, surfaces);
                mark_arena!(order, self, curves);
                mark_arena!(order, self, procedural_surfaces);
                mark_arena!(order, self, procedural_curves);
                mark_arena!(order, self, unknowns);
            }
            Pass::Pcurves => {
                mark_arena!(order, self, pcurves);
                mark_arena!(order, self, curves);
                mark_arena!(order, self, procedural_curves);
                mark_arena!(order, self, unknowns);
            }
            Pass::Containers => {
                mark_arena!(order, self, bodies);
                mark_arena!(order, self, regions);
                mark_arena!(order, self, shells);
                mark_arena!(order, self, transform_hints);
                mark_arena!(order, self, body_native_keys);
            }
            Pass::Attributes | Pass::InheritedAttributes => {
                mark_arena!(order, self, attributes);
            }
            Pass::Unknowns => {
                mark_arena!(order, self, unknowns);
                mark_arena!(order, self, unbounded_faces);
            }
            Pass::Faces => {
                mark_arena!(order, self, mesh_surface_sentinels);
                mark_arena!(order, self, unbounded_faces);
                mark_arena!(order, self, unknowns);
            }
            Pass::WireShells => {
                mark_arena!(order, self, wire_topologies);
                mark_arena!(order, self, shells);
            }
            Pass::SavedEdges => {
                mark_arena!(order, self, bodies);
                mark_arena!(order, self, regions);
                mark_arena!(order, self, shells);
                mark_arena!(order, self, faces);
                mark_arena!(order, self, loops);
                mark_arena!(order, self, coedges);
                mark_arena!(order, self, edges);
                mark_arena!(order, self, body_native_keys);
            }
            Pass::PointEdges => {
                mark_arena!(order, self, edges);
                mark_arena!(order, self, points);
                mark_arena!(order, self, curves);
            }
            Pass::End => {}
        }
        order.key = next_key;
    }
}

/// A contiguous stretch of rows in the tail (`prefix_len..`) of an arena
/// spliced by [`ArenaOrigins::PrefixIdentity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TailSegment {
    /// `len` consecutive rows copied unchanged from `old_start..old_start + len`
    /// in the last graph.
    Copy {
        /// Starting row index in the last graph.
        old_start: u32,
        /// Number of consecutive copied rows.
        len: u32,
    },
    /// Individual row origins (`old_idx` in the last graph after reclaim, or
    /// [`NEW`]) for decoded dirty runs.
    Rows(Vec<u32>),
}

impl TailSegment {
    /// Number of rows represented by this segment.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Copy { len, .. } => index_from_u32(*len),
            Self::Rows(rows) => rows.len(),
        }
    }

    /// Whether this segment represents zero rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where the rows of one arena of a graph come from in the last graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArenaOrigins {
    /// Every row `0..len` equals row `0..len` of the last graph.
    Identity(u32),
    /// Rows `0..prefix_len` equal rows `0..prefix_len` of the last graph;
    /// `segments` cover `prefix_len..new_len` in order;
    /// `removed_tail` lists old indices `>= prefix_len` no longer referenced.
    PrefixIdentity {
        /// Number of unchanged leading rows.
        prefix_len: u32,
        /// Contiguous segments covering `prefix_len..new_len` in order.
        segments: Vec<TailSegment>,
        /// Old indices `>= prefix_len` that no row in `segments` references.
        removed_tail: Vec<u32>,
    },
    /// Full per-row origins vector (`old_idx` or [`NEW`]).
    Full(Vec<u32>),
}

impl Default for ArenaOrigins {
    fn default() -> Self {
        Self::Identity(0)
    }
}

impl ArenaOrigins {
    /// Number of rows described by this origin map.
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Identity(len) => index_from_u32(*len),
            Self::PrefixIdentity {
                prefix_len,
                segments,
                ..
            } => index_from_u32(*prefix_len) + segments.iter().map(TailSegment::len).sum::<usize>(),
            Self::Full(origins) => origins.len(),
        }
    }

    /// Whether this origin map describes zero rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

macro_rules! origins {
    ($($arena:ident),*) => {
        /// Of each row of each arena of a graph, the position in the last
        /// graph of the row that it is; [`NEW`] for a row of a unit that the
        /// graph decodes that equals no row of the last graph.
        #[derive(Debug, Default)]
        pub struct Origins {
            $(
                #[doc = concat!("The origins of the rows of `", stringify!($arena), "`.")]
                pub $arena: ArenaOrigins,
            )*
        }
    };
}
asm_arenas!(origins);

/// Sparse delta result of decoding a record table by unit without retaining
/// clean rows of the previous graph.
pub struct DeltaDecoded {
    /// Where each row of the full logical graph comes from.
    pub origins: Origins,
    /// Sparse arenas holding only rows whose origin is [`NEW`], in exact arena
    /// order. Clean rows are not stored or copied.
    pub new_rows: AsmBrep,
    /// Ordered body ids across all live units.
    pub bodies: Vec<BodyId>,
    /// Ordered body native keys across all live units, with `body_ordinal` set.
    pub body_native_keys: Vec<BodyNativeKey>,
    /// Bodies satisfying the caller-supplied sketch-region predicate.
    pub sketch_region_bodies: FastSet<BodyId>,
    /// Metadata folded across all live units.
    pub unbounded_faces: Vec<UnboundedFace>,
    /// Edges with undecoded procedural curves folded across all live units.
    pub undecoded_procedural_curve_edges: Vec<UndecodedProceduralCurveEdge>,
    /// Edges with approximated procedural curves folded across all live units.
    pub approximated_procedural_curve_edges: Vec<ApproximatedProceduralCurveEdge>,
    /// Withheld records folded across all live units.
    pub withheld: Vec<super::given_up::WithheldRecord>,
    /// Sum of `Stats` across all live units.
    pub stats: Stats,
}

/// On-demand decoded clean units returned by [`StreamUnits::materialize_units`].
pub struct MaterializedUnits {
    units: FastMap<u32, AsmBrep>,
}

impl MaterializedUnits {
    /// The materialized graph for unit `unit`, if requested.
    #[must_use]
    pub fn get(&self, unit: u32) -> Option<&AsmBrep> {
        self.units.get(&unit)
    }
}

/// What the decode of one unit gave besides its rows.
struct Unit {
    /// The resource operations of its decode.
    trace: Rc<DecodeTrace>,
    stats: Stats,
    /// Sorted record slot indices (`record.index`) of this unit's records.
    slots: Vec<usize>,
    /// Bitmask of arenas (`0..ARENAS`) this unit emitted rows into.
    arenas_mask: u64,
    /// Minimum run key per touched arena `(arena_idx, min_key)`.
    arena_min_keys: Box<[(u8, u64)]>,
    /// Whether a record of the unit refers to a slot that its table does
    /// not hold, which a later table may fill.
    open: bool,
    bodies: Box<[BodyId]>,
    body_native_keys: Box<[BodyNativeKey]>,
    region_flags: Box<[(BodyId, bool)]>,
    unbounded_faces: Box<[UnboundedFace]>,
    undecoded_procedural_curve_edges: Box<[UndecodedProceduralCurveEdge]>,
    approximated_procedural_curve_edges: Box<[ApproximatedProceduralCurveEdge]>,
    withheld: Box<[super::given_up::WithheldRecord]>,
}

/// Computes per-region sketch-region flags for one decoded unit graph.
fn compute_region_flags(
    asm: &AsmBrep,
    is_sketch_curve_link: &(impl Fn(&SourceAttribute) -> bool + Sync),
) -> Box<[(BodyId, bool)]> {
    if asm.regions.is_empty() {
        return Box::new([]);
    }
    let mut linked_edges = FastSet::default();
    let mut attributed_faces = FastSet::default();
    for attribute in &asm.attributes {
        match &attribute.target.entity {
            AttributeTarget::Edge(edge) if is_sketch_curve_link(attribute) => {
                linked_edges.insert(edge.as_str());
            }
            AttributeTarget::Face(face) => {
                attributed_faces.insert(face.as_str());
            }
            _ => {}
        }
    }
    let mut loops_by_face = FastMap::<&str, Vec<&str>>::default();
    for row in &asm.loops {
        loops_by_face
            .entry(row.face.as_str())
            .or_default()
            .push(row.id.as_str());
    }
    let mut faces_by_shell = FastMap::<&str, Vec<&str>>::default();
    for face in &asm.faces {
        faces_by_shell
            .entry(face.shell.as_str())
            .or_default()
            .push(face.id.as_str());
    }
    let mut edges_by_loop = FastMap::<&str, Vec<&str>>::default();
    for coedge in &asm.coedges {
        edges_by_loop
            .entry(coedge.owner_loop.as_str())
            .or_default()
            .push(coedge.edge.as_str());
    }
    let mut shells_by_region = FastMap::<&str, Vec<&cadmpeg_ir::topology::Shell>>::default();
    for shell in &asm.shells {
        shells_by_region
            .entry(shell.region.as_str())
            .or_default()
            .push(shell);
    }
    let mut flags = Vec::with_capacity(asm.regions.len());
    for row in &asm.regions {
        let shells = shells_by_region
            .get(row.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let mut edge_count = 0_usize;
        let is_region = shells.iter().all(|shell| {
            shell.wire_edges().next().is_none()
                && faces_by_shell
                    .get(shell.id.as_str())
                    .into_iter()
                    .flatten()
                    .all(|face| {
                        !attributed_faces.contains(face)
                            && loops_by_face
                                .get(face)
                                .into_iter()
                                .flatten()
                                .flat_map(|ring| edges_by_loop.get(ring).into_iter().flatten())
                                .all(|edge| {
                                    edge_count += 1;
                                    linked_edges.contains(edge)
                                })
                    })
        });
        flags.push((row.body.clone(), is_region && edge_count != 0));
    }
    flags.into_boxed_slice()
}

/// One record revision of a record table: its slot, its token buffer and
/// its byte extent in the stream.
#[derive(Clone)]
struct Held {
    index: usize,
    tokens: TokenSlice,
    offset: usize,
    len: usize,
}

impl Held {
    fn of(record: &Record) -> Self {
        Self {
            index: record.index,
            tokens: record.tokens.clone(),
            offset: record.offset,
            len: record.len,
        }
    }

    /// Whether `record` is this revision. The held token slice stays
    /// allocated, so no other revision shares its slab range.
    fn is(&self, record: &Record) -> bool {
        self.index == record.index
            && self.tokens.ptr_eq(&record.tokens)
            && self.offset == record.offset
            && self.len == record.len
    }
}

/// Persistent mapping from `record.index` slot to position in `records`.
#[derive(Clone)]
enum PersistentSlotIndex {
    Dense { table: Vec<u32>, max_slot: usize },
    Sparse(FastMap<usize, u32>),
}

impl Default for PersistentSlotIndex {
    fn default() -> Self {
        Self::Dense {
            table: Vec::new(),
            max_slot: 0,
        }
    }
}

impl PersistentSlotIndex {
    fn build(records: &[impl AsRef<Record>]) -> Result<Self, CodecError> {
        let len = records.len();
        if len == 0 {
            return Ok(Self::default());
        }
        let max_slot = records.last().map_or(0, |r| r.as_ref().index);
        let dense_limit = len.checked_mul(4).map(|scaled| scaled.max(1024));
        if let Some(limit) = dense_limit {
            if max_slot <= limit {
                let mut table = Vec::new();
                table.resize(max_slot + 1, NEW);
                for (pos, rec) in records.iter().enumerate() {
                    let pos_u32 = u32::try_from(pos)
                        .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
                    table[rec.as_ref().index] = pos_u32;
                }
                return Ok(Self::Dense { table, max_slot });
            }
        }
        let mut map = FastMap::default();
        map.reserve(len);
        for (pos, rec) in records.iter().enumerate() {
            let pos_u32 = u32::try_from(pos)
                .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
            map.insert(rec.as_ref().index, pos_u32);
        }
        Ok(Self::Sparse(map))
    }

    #[inline]
    fn position(&self, slot: usize) -> Option<usize> {
        match self {
            Self::Dense { table, .. } => {
                let p = *table.get(slot)?;
                (p != NEW).then(|| index_from_u32(p))
            }
            Self::Sparse(map) => map.get(&slot).copied().map(index_from_u32),
        }
    }

    fn set(&mut self, slot: usize, pos: u32, len_after: usize) {
        match self {
            Self::Dense { table, max_slot } => {
                if slot < table.len() {
                    table[slot] = pos;
                    if pos != NEW && slot > *max_slot {
                        *max_slot = slot;
                    }
                    return;
                }
                if pos == NEW {
                    return;
                }
                let dense_limit = len_after.checked_mul(4).map(|scaled| scaled.max(1024));
                if dense_limit.is_some_and(|limit| slot <= limit) {
                    table.resize(slot + 1, NEW);
                    table[slot] = pos;
                    *max_slot = slot;
                    return;
                }
                let mut map = FastMap::default();
                map.reserve(len_after);
                for (s, &p) in table.iter().enumerate() {
                    if p != NEW {
                        map.insert(s, p);
                    }
                }
                map.insert(slot, pos);
                *self = Self::Sparse(map);
            }
            Self::Sparse(map) => {
                if pos == NEW {
                    map.remove(&slot);
                } else {
                    map.insert(slot, pos);
                }
            }
        }
    }
}

/// Additive charge totals and depth-peak histogram across clean units.
#[derive(Clone, Default)]
struct TraceSummary {
    amounts: [u128; 3],
    peak_counts: [usize; 32],
    overflow_peaks: BTreeMap<u64, usize>,
    count: usize,
}

impl TraceSummary {
    fn add(&mut self, amounts: [u64; 3], peak: u64) {
        for (total, amount) in self.amounts.iter_mut().zip(amounts) {
            *total += u128::from(amount);
        }
        if let Ok(idx) = usize::try_from(peak) {
            if idx < self.peak_counts.len() {
                self.peak_counts[idx] += 1;
                self.count += 1;
                return;
            }
        }
        *self.overflow_peaks.entry(peak).or_default() += 1;
        self.count += 1;
    }

    fn remove(&mut self, amounts: [u64; 3], peak: u64) {
        for (total, amount) in self.amounts.iter_mut().zip(amounts) {
            *total -= u128::from(amount);
        }
        if let Ok(idx) = usize::try_from(peak) {
            if idx < self.peak_counts.len() {
                self.peak_counts[idx] -= 1;
                self.count -= 1;
                return;
            }
        }
        if let std::collections::btree_map::Entry::Occupied(mut entry) =
            self.overflow_peaks.entry(peak)
        {
            if *entry.get() <= 1 {
                entry.remove();
            } else {
                *entry.get_mut() -= 1;
            }
        }
        self.count -= 1;
    }

    fn summary(&self) -> Option<([u64; 3], u64)> {
        if self.count == 0 {
            return Some(([0, 0, 0], 0));
        }
        let amounts = [
            u64::try_from(self.amounts[0]).ok()?,
            u64::try_from(self.amounts[1]).ok()?,
            u64::try_from(self.amounts[2]).ok()?,
        ];
        let max_peak = if let Some((&peak, _)) = self.overflow_peaks.iter().next_back() {
            peak
        } else {
            let mut found = 0_u64;
            for (idx, &count) in self.peak_counts.iter().enumerate().rev() {
                if count > 0 {
                    found = u64_from_index(idx);
                    break;
                }
            }
            found
        };
        Some((amounts, max_peak))
    }
}

fn stats_add(dst: &mut Stats, src: &Stats) {
    dst.mesh_surface_faces += src.mesh_surface_faces;
    dst.nurbs_surfaces += src.nurbs_surfaces;
    dst.nurbs_curves += src.nurbs_curves;
    dst.partial_procedural_supports += src.partial_procedural_supports;
    dst.helix_axes_assumed += src.helix_axes_assumed;
    for (target, source) in [
        (
            &mut dst.missing_face_surface_kinds,
            &src.missing_face_surface_kinds,
        ),
        (&mut dst.unknown_surface_kinds, &src.unknown_surface_kinds),
        (&mut dst.procedural_curve_kinds, &src.procedural_curve_kinds),
        (&mut dst.undecoded_pcurve_kinds, &src.undecoded_pcurve_kinds),
        (&mut dst.other_record_kinds, &src.other_record_kinds),
    ] {
        for (kind, count) in source {
            *target.entry(kind.clone()).or_default() += count;
        }
    }
}

fn stats_sub(dst: &mut Stats, src: &Stats) {
    dst.mesh_surface_faces -= src.mesh_surface_faces;
    dst.nurbs_surfaces -= src.nurbs_surfaces;
    dst.nurbs_curves -= src.nurbs_curves;
    dst.partial_procedural_supports -= src.partial_procedural_supports;
    dst.helix_axes_assumed -= src.helix_axes_assumed;
    for (target, source) in [
        (
            &mut dst.missing_face_surface_kinds,
            &src.missing_face_surface_kinds,
        ),
        (&mut dst.unknown_surface_kinds, &src.unknown_surface_kinds),
        (&mut dst.procedural_curve_kinds, &src.procedural_curve_kinds),
        (&mut dst.undecoded_pcurve_kinds, &src.undecoded_pcurve_kinds),
        (&mut dst.other_record_kinds, &src.other_record_kinds),
    ] {
        for (kind, count) in source {
            if let std::collections::btree_map::Entry::Occupied(mut entry) =
                target.entry(kind.clone())
            {
                if *entry.get() <= *count {
                    entry.remove();
                } else {
                    *entry.get_mut() -= count;
                }
            }
        }
    }
}

/// The units of the last record table of one stream that a decode by unit
/// read, and the rows of its graph.
pub struct StreamUnits {
    /// The record revisions of the table, in slot order.
    records: Vec<Held>,
    /// The unit of each of `records`.
    labels: Vec<usize>,
    /// Persistent slot-to-position map over `records`.
    slot_to_pos: PersistentSlotIndex,
    units: Vec<Option<Unit>>,
    /// The labels of `units` that hold no unit.
    free: Vec<usize>,
    /// Unit labels whose `open` flag is true.
    open_units: Vec<usize>,
    /// Epoch-stamped broken-unit marks (`broken_marks[label] == epoch`).
    broken_marks: Vec<u32>,
    epoch: u32,
    /// Additive trace totals across live units with purely additive traces.
    clean_trace_totals: TraceSummary,
    /// Live units whose trace cannot be summarized additively.
    complex_units: BTreeSet<usize>,
    /// Sum of `Stats` across live units.
    clean_stats: Stats,
    /// Whether at least one table has already been decoded into `self`.
    has_state: bool,
    /// The runs of the rows of each arena of the graph, in order.
    runs: [Vec<Run>; ARENAS],
    /// Reusable scratch storage for record-table splicing.
    scratch_records: Vec<Held>,
    /// Reusable scratch storage for unit-label splicing.
    scratch_labels: Vec<usize>,
}

impl Default for StreamUnits {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            labels: Vec::new(),
            slot_to_pos: PersistentSlotIndex::default(),
            units: Vec::new(),
            free: Vec::new(),
            open_units: Vec::new(),
            broken_marks: Vec::new(),
            epoch: 0,
            clean_trace_totals: TraceSummary::default(),
            complex_units: BTreeSet::new(),
            clean_stats: Stats::default(),
            has_state: false,
            runs: std::array::from_fn(|_| Vec::new()),
            scratch_records: Vec::new(),
            scratch_labels: Vec::new(),
        }
    }
}

/// The slots that `record` refers to.
fn references(record: &Record) -> impl Iterator<Item = usize> + '_ {
    let slice = if record.tokens.has_ref() {
        record.tokens.as_slice()
    } else {
        &[]
    };
    slice.iter().filter_map(|token| match *token {
        Token::Ref(target) => usize::try_from(target).ok(),
        _ => None,
    })
}

fn find(parent: &mut [usize], mut at: usize) -> usize {
    while parent[at] != at {
        let up = parent[parent[at]];
        parent[at] = up;
        at = up;
    }
    at
}

fn malformed(what: &'static str) -> CodecError {
    CodecError::malformed(what)
}

/// The rows of one arena of a graph, the row of the last graph that each
/// is, and their runs.
#[cfg(test)]
struct Merged<T> {
    rows: Vec<T>,
    origins: Vec<u32>,
    runs: Vec<Run>,
}

#[cfg(test)]
impl<T> Merged<T> {
    fn empty() -> Self {
        Self {
            rows: Vec::new(),
            origins: Vec::new(),
            runs: Vec::new(),
        }
    }
}

fn order_error() -> CodecError {
    malformed("an ASM unit's rows do not follow the order of its decode")
}

/// One newly decoded run emitted into `segments[seg_idx]` at
/// `seg_off..seg_off + run.len` and `out_rows[row_start..row_start + run.len]`.
#[cfg(test)]
#[expect(dead_code)]
struct NewRun {
    seg_idx: usize,
    seg_off: usize,
    row_start: usize,
    run: Run,
}

/// Result of splicing one dirty arena tail.
#[cfg(test)]
struct TailSpliced<T> {
    segments: Vec<TailSegment>,
    #[expect(dead_code)]
    new_runs: Vec<NewRun>,
    stale: Merged<T>,
}

/// Fused single-pass prune and merge for a tail slice `prefix_len..` of one
/// arena: coalesces clean runs into [`TailSegment::Copy`] chunks without
/// materializing flat `u32` origins for clean rows.
#[cfg(test)]
fn prune_and_merge_tail<T>(
    out_rows: &mut Vec<T>,
    out_runs: &mut Vec<Run>,
    tail_last_rows: Vec<T>,
    tail_last_runs: Vec<Run>,
    prefix_len: usize,
    is_clean: impl Fn(usize) -> bool,
    decoded: Vec<(usize, Vec<T>, Vec<Run>)>,
) -> Result<TailSpliced<T>, CodecError> {
    let mut counts = [0_usize; 2];
    let mut run_counts = [0_usize; 2];
    for run in &tail_last_runs {
        let part = usize::from(!is_clean(index_from_u32(run.unit)));
        counts[part] += index_from_u32(run.len);
        run_counts[part] += 1;
    }
    if counts[0] + counts[1] != tail_last_rows.len() {
        return Err(order_error());
    }
    let too_long = || malformed("an ASM graph holds more rows than its origins count");
    let tail_total_u32 = u32::try_from(tail_last_rows.len()).map_err(|_| too_long())?;
    let prefix_u32 = u32::try_from(prefix_len).map_err(|_| too_long())?;

    let mut pending_cap = 0_usize;
    let mut decoded_total_rows = 0_usize;
    for (_, rows, runs) in &decoded {
        if runs
            .iter()
            .map(|run| index_from_u32(run.len))
            .sum::<usize>()
            != rows.len()
            || runs.windows(2).any(|pair| pair[0].key >= pair[1].key)
        {
            return Err(order_error());
        }
        pending_cap += runs.len();
        decoded_total_rows += rows.len();
    }

    if pending_cap == 0 && counts[1] == 0 {
        out_rows.extend(tail_last_rows);
        out_runs.extend(tail_last_runs);
        let segments = if tail_total_u32 == 0 {
            Vec::new()
        } else {
            vec![TailSegment::Copy {
                old_start: prefix_u32,
                len: tail_total_u32,
            }]
        };
        return Ok(TailSpliced {
            segments,
            new_runs: Vec::new(),
            stale: Merged::empty(),
        });
    }
    if pending_cap == 0 && counts[0] == 0 {
        let mut stale_origins = Vec::with_capacity(tail_last_rows.len());
        stale_origins.extend(prefix_u32..prefix_u32 + tail_total_u32);
        return Ok(TailSpliced {
            segments: Vec::new(),
            new_runs: Vec::new(),
            stale: Merged {
                rows: tail_last_rows,
                origins: stale_origins,
                runs: tail_last_runs,
            },
        });
    }

    let mut pending = Vec::with_capacity(pending_cap);
    let mut sources = Vec::with_capacity(decoded.len());
    for (source, (unit, rows, runs)) in decoded.into_iter().enumerate() {
        let unit_u32 = u32::try_from(unit).map_err(|_| too_long())?;
        pending.extend(
            runs.into_iter()
                .map(|run| (run.key, source, unit_u32, run.len)),
        );
        sources.push(rows.into_iter());
    }
    pending.sort_unstable_by_key(|(key, ..)| *key);
    if pending.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(order_error());
    }

    let mut next_start = u32::try_from(out_rows.len()).map_err(|_| too_long())?;

    if counts[0] == 0 {
        out_rows.reserve(decoded_total_rows);
        out_runs.reserve(pending.len());
        let mut row_origins = Vec::with_capacity(decoded_total_rows);
        let mut new_runs = Vec::with_capacity(pending.len());
        for (key, source, unit, len_u32) in pending {
            let len = index_from_u32(len_u32);
            if sources[source].len() < len {
                return Err(order_error());
            }
            let row_start = out_rows.len();
            let seg_off = row_origins.len();
            out_rows.extend(sources[source].by_ref().take(len));
            row_origins.resize(row_origins.len() + len, NEW);
            let run = Run {
                key,
                unit,
                len: len_u32,
                start: next_start,
                local_start: 0,
            };
            next_start = next_start.checked_add(len_u32).ok_or_else(too_long)?;
            out_runs.push(run);
            new_runs.push(NewRun {
                seg_idx: 0,
                seg_off,
                row_start,
                run,
            });
        }
        let segments = if row_origins.is_empty() {
            Vec::new()
        } else {
            vec![TailSegment::Rows(row_origins)]
        };
        let mut stale_origins = Vec::with_capacity(tail_last_rows.len());
        stale_origins.extend(prefix_u32..prefix_u32 + tail_total_u32);
        return Ok(TailSpliced {
            segments,
            new_runs,
            stale: Merged {
                rows: tail_last_rows,
                origins: stale_origins,
                runs: tail_last_runs,
            },
        });
    }

    let out_cap = counts[0] + decoded_total_rows;
    out_rows.reserve(out_cap);
    out_runs.reserve(run_counts[0] + pending.len());
    let mut segments = Vec::new();
    let mut new_runs = Vec::with_capacity(pending.len());
    let mut stale = Merged {
        rows: Vec::with_capacity(counts[1]),
        origins: Vec::with_capacity(counts[1]),
        runs: Vec::with_capacity(run_counts[1]),
    };

    let mut clean_span: Option<(u32, u32)> = None;
    let mut dirty_rows: Vec<u32> = Vec::new();
    let mut last_rows_iter = tail_last_rows.into_iter();
    let mut pending_iter = pending.into_iter().peekable();
    let mut position = prefix_len;

    let flush_clean = |clean_span: &mut Option<(u32, u32)>,
                       last_rows_iter: &mut std::vec::IntoIter<T>,
                       out_rows: &mut Vec<T>,
                       segments: &mut Vec<TailSegment>| {
        if let Some((old_start, len_u32)) = clean_span.take() {
            let len = index_from_u32(len_u32);
            out_rows.extend(last_rows_iter.by_ref().take(len));
            segments.push(TailSegment::Copy {
                old_start,
                len: len_u32,
            });
        }
    };
    let flush_dirty = |dirty_rows: &mut Vec<u32>, segments: &mut Vec<TailSegment>| {
        if !dirty_rows.is_empty() {
            segments.push(TailSegment::Rows(std::mem::take(dirty_rows)));
        }
    };

    for mut run in tail_last_runs {
        let len = index_from_u32(run.len);
        let clean = is_clean(index_from_u32(run.unit));
        let start = u32::try_from(position).map_err(|_| too_long())?;
        position += len;
        let end = u32::try_from(position).map_err(|_| too_long())?;
        if !clean {
            flush_clean(
                &mut clean_span,
                &mut last_rows_iter,
                out_rows,
                &mut segments,
            );
            stale.rows.extend(last_rows_iter.by_ref().take(len));
            stale.origins.extend(start..end);
            stale.runs.push(run);
            continue;
        }
        if pending_iter.peek().is_some_and(|next| next.0 < run.key) {
            flush_clean(
                &mut clean_span,
                &mut last_rows_iter,
                out_rows,
                &mut segments,
            );
            let seg_idx = segments.len();
            while let Some((key, source, unit, len_u32)) =
                pending_iter.next_if(|next| next.0 < run.key)
            {
                let p_len = index_from_u32(len_u32);
                if sources[source].len() < p_len {
                    return Err(order_error());
                }
                let row_start = out_rows.len();
                let seg_off = dirty_rows.len();
                out_rows.extend(sources[source].by_ref().take(p_len));
                dirty_rows.resize(dirty_rows.len() + p_len, NEW);
                let new_run = Run {
                    key,
                    unit,
                    len: len_u32,
                    start: next_start,
                    local_start: 0,
                };
                next_start = next_start.checked_add(len_u32).ok_or_else(too_long)?;
                out_runs.push(new_run);
                new_runs.push(NewRun {
                    seg_idx,
                    seg_off,
                    row_start,
                    run: new_run,
                });
            }
            flush_dirty(&mut dirty_rows, &mut segments);
        }
        if pending_iter.peek().is_some_and(|next| next.0 == run.key) {
            return Err(order_error());
        }
        flush_dirty(&mut dirty_rows, &mut segments);
        match &mut clean_span {
            Some((span_start, span_len)) if *span_start + *span_len == start => {
                *span_len = span_len.checked_add(run.len).ok_or_else(too_long)?;
            }
            Some(_) => {
                flush_clean(
                    &mut clean_span,
                    &mut last_rows_iter,
                    out_rows,
                    &mut segments,
                );
                clean_span = Some((start, run.len));
            }
            None => {
                clean_span = Some((start, run.len));
            }
        }
        run.start = next_start;
        next_start = next_start.checked_add(run.len).ok_or_else(too_long)?;
        out_runs.push(run);
    }
    flush_clean(
        &mut clean_span,
        &mut last_rows_iter,
        out_rows,
        &mut segments,
    );
    if pending_iter.peek().is_some() {
        let seg_idx = segments.len();
        for (key, source, unit, len_u32) in pending_iter {
            let p_len = index_from_u32(len_u32);
            if sources[source].len() < p_len {
                return Err(order_error());
            }
            let row_start = out_rows.len();
            let seg_off = dirty_rows.len();
            out_rows.extend(sources[source].by_ref().take(p_len));
            dirty_rows.resize(dirty_rows.len() + p_len, NEW);
            let new_run = Run {
                key,
                unit,
                len: len_u32,
                start: next_start,
                local_start: 0,
            };
            next_start = next_start.checked_add(len_u32).ok_or_else(too_long)?;
            out_runs.push(new_run);
            new_runs.push(NewRun {
                seg_idx,
                seg_off,
                row_start,
                run: new_run,
            });
        }
        flush_dirty(&mut dirty_rows, &mut segments);
    } else {
        flush_dirty(&mut dirty_rows, &mut segments);
    }

    Ok(TailSpliced {
        segments,
        new_runs,
        stale,
    })
}

/// Flattens [`TailSegment`]s back into per-row origin indices for `test` helpers.
#[cfg(test)]
fn flatten_segments(segments: &[TailSegment]) -> Vec<u32> {
    let mut out = Vec::new();
    for seg in segments {
        match seg {
            TailSegment::Copy { old_start, len } => {
                out.extend(*old_start..*old_start + *len);
            }
            TailSegment::Rows(rows) => {
                out.extend_from_slice(rows);
            }
        }
    }
    out
}

#[cfg(test)]
fn prune_and_merge<T>(
    last_rows: Vec<T>,
    last_runs: Vec<Run>,
    clean: &[bool],
    decoded: Vec<(usize, Vec<T>, Vec<Run>)>,
) -> Result<(Merged<T>, Merged<T>), CodecError> {
    if decoded.is_empty()
        && last_runs.iter().all(|run| {
            clean
                .get(index_from_u32(run.unit))
                .copied()
                .unwrap_or(false)
        })
        && last_runs
            .iter()
            .map(|run| index_from_u32(run.len))
            .sum::<usize>()
            == last_rows.len()
    {
        let total_u32 = u32::try_from(last_rows.len())
            .map_err(|_| malformed("an ASM graph holds more rows than its origins count"))?;
        return Ok((
            Merged {
                rows: last_rows,
                origins: (0..total_u32).collect(),
                runs: last_runs,
            },
            Merged::empty(),
        ));
    }
    let mut out_rows = Vec::new();
    let mut out_runs = Vec::new();
    let spliced = prune_and_merge_tail(
        &mut out_rows,
        &mut out_runs,
        last_rows,
        last_runs,
        0,
        |unit| clean.get(unit).copied().unwrap_or(false),
        decoded,
    )?;
    Ok((
        Merged {
            rows: out_rows,
            origins: flatten_segments(&spliced.segments),
            runs: out_runs,
        },
        spliced.stale,
    ))
}

/// The rows of one arena of the last graph, `rows`, split into those that
/// the units `clean` keep and those of the other units, each with the
/// position of each row in the last graph and their runs.
#[cfg(test)]
fn prune<T>(rows: Vec<T>, runs: &[Run], clean: &[bool]) -> Result<[Merged<T>; 2], CodecError> {
    let mut counts = [0_usize; 2];
    let mut run_counts = [0_usize; 2];
    for run in runs {
        let part = usize::from(
            !clean
                .get(index_from_u32(run.unit))
                .copied()
                .unwrap_or(false),
        );
        counts[part] += index_from_u32(run.len);
        run_counts[part] += 1;
    }
    if counts[0] + counts[1] != rows.len() {
        return Err(order_error());
    }
    let too_long = || malformed("an ASM graph holds more rows than its origins count");
    let total_u32 = u32::try_from(rows.len()).map_err(|_| too_long())?;
    if counts[1] == 0 {
        return Ok([
            Merged {
                rows,
                origins: (0..total_u32).collect(),
                runs: runs.to_vec(),
            },
            Merged {
                rows: Vec::new(),
                origins: Vec::new(),
                runs: Vec::new(),
            },
        ]);
    }
    if counts[0] == 0 {
        return Ok([
            Merged {
                rows: Vec::new(),
                origins: Vec::new(),
                runs: Vec::new(),
            },
            Merged {
                rows,
                origins: (0..total_u32).collect(),
                runs: runs.to_vec(),
            },
        ]);
    }
    let mut parts: [Merged<T>; 2] = std::array::from_fn(|idx| Merged {
        rows: Vec::with_capacity(counts[idx]),
        origins: Vec::with_capacity(counts[idx]),
        runs: Vec::with_capacity(run_counts[idx]),
    });
    let mut rows = rows.into_iter();
    let mut position = 0_usize;
    let mut i = 0_usize;
    while i < runs.len() {
        let idx = usize::from(
            !clean
                .get(index_from_u32(runs[i].unit))
                .copied()
                .unwrap_or(false),
        );
        let span_start = position;
        let mut span_len = 0_usize;
        let part = &mut parts[idx];
        while i < runs.len()
            && usize::from(
                !clean
                    .get(index_from_u32(runs[i].unit))
                    .copied()
                    .unwrap_or(false),
            ) == idx
        {
            let run = runs[i];
            span_len += index_from_u32(run.len);
            part.runs.push(run);
            i += 1;
        }
        position += span_len;
        let start = u32::try_from(span_start).map_err(|_| too_long())?;
        let end = u32::try_from(position).map_err(|_| too_long())?;
        part.origins.extend(start..end);
        part.rows.extend(rows.by_ref().take(span_len));
    }
    Ok(parts)
}

/// Gives each row of a decoded unit, of `rows` with `origins` and `runs`,
/// the origin of the row of `stale` that the same pass emitted for the same
/// record at the same place, where `same` holds for the two rows.
/// Updates `PersistentSlotIndex` over `records[first_old..]` sequentially.
impl PersistentSlotIndex {
    fn update_tail(
        &mut self,
        records: &[Held],
        first_old: usize,
        new_len: usize,
    ) -> Result<(), CodecError> {
        u32::try_from(new_len).map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
        if first_old >= new_len {
            return Ok(());
        }
        let mut pos_u32 = u32::try_from(first_old)
            .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
        match self {
            Self::Dense { table, max_slot } => {
                for held in &records[first_old..] {
                    if let Some(entry) = table.get_mut(held.index) {
                        *entry = pos_u32;
                        if held.index > *max_slot {
                            *max_slot = held.index;
                        }
                    }
                    pos_u32 += 1;
                }
            }
            Self::Sparse(map) => {
                for held in &records[first_old..] {
                    map.insert(held.index, pos_u32);
                    pos_u32 += 1;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[expect(dead_code)]
struct StaleSlice<'a, T> {
    rows: &'a [T],
    origins: &'a [u32],
    runs: &'a [Run],
}

/// Reclaims equal stale rows ONLY on newly decoded dirty runs in `new_runs`.
#[cfg(test)]
#[expect(dead_code)]
fn reclaim_segments<T>(
    rows: &[T],
    segments: &mut [TailSegment],
    new_runs: &[NewRun],
    stale: &StaleSlice<'_, T>,
    stale_reclaimed: &mut [bool],
    mut same: impl FnMut(&T, &T) -> bool,
) {
    if stale.runs.is_empty() || new_runs.is_empty() {
        return;
    }
    let mut stale_run_iter = stale.runs.iter().peekable();
    let mut stale_start = 0_usize;
    for new in new_runs {
        while let Some(skipped) = stale_run_iter.next_if(|old| old.key < new.run.key) {
            stale_start += index_from_u32(skipped.len);
        }
        let Some(old) = stale_run_iter.next_if(|old| old.key == new.run.key) else {
            continue;
        };
        let old_len = index_from_u32(old.len);
        let old_range = stale_start..stale_start + old_len;
        stale_start = old_range.end;
        if old.len != new.run.len {
            continue;
        }
        let run_len = index_from_u32(new.run.len);
        let Some(TailSegment::Rows(seg_origins)) = segments.get_mut(new.seg_idx) else {
            continue;
        };
        let (Some(cur_rows), Some(origins), Some(old_rows), Some(old_origs), Some(rec_flags)) = (
            rows.get(new.row_start..new.row_start + run_len),
            seg_origins.get_mut(new.seg_off..new.seg_off + run_len),
            stale.rows.get(old_range.clone()),
            stale.origins.get(old_range.clone()),
            stale_reclaimed.get_mut(old_range),
        ) else {
            continue;
        };
        for ((((row, origin), old_row), old_origin), flag) in cur_rows
            .iter()
            .zip(origins)
            .zip(old_rows)
            .zip(old_origs)
            .zip(rec_flags)
        {
            if *origin == NEW && same(row, old_row) {
                *origin = *old_origin;
                *flag = true;
            }
        }
    }
}

#[cfg(test)]
#[expect(dead_code)]
struct ShrunkTail {
    segments: Vec<TailSegment>,
    removed: Vec<u32>,
}

/// Attempts in-place tail shrink when an arena has broken runs but no new
/// decoded units (`parts.is_empty()`). Returns `Ok(None)` when too many
/// fragmented broken intervals exist (caller falls back to split/merge).
#[cfg(test)]
#[expect(dead_code)]
fn try_shrink_clean_tail<T>(
    out_rows: &mut Vec<T>,
    out_runs: &mut Vec<Run>,
    prefix_len: usize,
    first_dirty_run: usize,
    is_clean: impl Fn(usize) -> bool,
) -> Result<Option<ShrunkTail>, CodecError> {
    let tail_total = out_rows.len() - prefix_len;
    let too_long = || malformed("an ASM graph holds more rows than its origins count");
    let mut pos = prefix_len;
    let mut clean_total = 0_usize;
    let mut broken_total = 0_usize;
    let mut clean_span: Option<(u32, u32)> = None;
    let mut segments = Vec::new();
    let mut broken_ranges: Vec<(usize, usize)> = Vec::new();

    for run in &out_runs[first_dirty_run..] {
        let len = index_from_u32(run.len);
        let clean = is_clean(index_from_u32(run.unit));
        let start = pos;
        pos += len;
        if clean {
            clean_total += len;
            let start_u32 = u32::try_from(start).map_err(|_| too_long())?;
            match &mut clean_span {
                Some((s, l)) if *s + *l == start_u32 => {
                    *l = l.checked_add(run.len).ok_or_else(too_long)?;
                }
                _ => {
                    if let Some((old_start, len_u32)) = clean_span.take() {
                        segments.push(TailSegment::Copy {
                            old_start,
                            len: len_u32,
                        });
                    }
                    clean_span = Some((start_u32, run.len));
                }
            }
        } else {
            broken_total += len;
            if let Some((old_start, len_u32)) = clean_span.take() {
                segments.push(TailSegment::Copy {
                    old_start,
                    len: len_u32,
                });
            }
            if let Some(last) = broken_ranges.last_mut().filter(|last| last.1 == start) {
                last.1 = pos;
            } else {
                broken_ranges.push((start, pos));
                if broken_ranges.len() > 8 && clean_total > 0 {
                    return Ok(None);
                }
            }
        }
    }
    if clean_total + broken_total != tail_total {
        return Err(order_error());
    }
    if let Some((old_start, len_u32)) = clean_span {
        segments.push(TailSegment::Copy {
            old_start,
            len: len_u32,
        });
    }
    if broken_total == 0 {
        return Ok(Some(ShrunkTail {
            segments,
            removed: Vec::new(),
        }));
    }
    if clean_total == 0 {
        let start_u32 = u32::try_from(prefix_len).map_err(|_| too_long())?;
        let end_u32 = u32::try_from(out_rows.len()).map_err(|_| too_long())?;
        out_rows.truncate(prefix_len);
        out_runs.truncate(first_dirty_run);
        return Ok(Some(ShrunkTail {
            segments: Vec::new(),
            removed: (start_u32..end_u32).collect(),
        }));
    }

    let mut removed = Vec::with_capacity(broken_total);
    let mut shifted = 0_usize;
    for (s, e) in broken_ranges {
        let s_u32 = u32::try_from(s).map_err(|_| too_long())?;
        let e_u32 = u32::try_from(e).map_err(|_| too_long())?;
        removed.extend(s_u32..e_u32);
        out_rows.drain(s - shifted..e - shifted);
        shifted += e - s;
    }

    let mut write_run = first_dirty_run;
    let mut next_start = u32::try_from(prefix_len).map_err(|_| too_long())?;
    for read_run in first_dirty_run..out_runs.len() {
        let mut run = out_runs[read_run];
        if is_clean(index_from_u32(run.unit)) {
            run.start = next_start;
            next_start = next_start.checked_add(run.len).ok_or_else(too_long)?;
            out_runs[write_run] = run;
            write_run += 1;
        }
    }
    out_runs.truncate(write_run);
    Ok(Some(ShrunkTail { segments, removed }))
}

#[cfg(test)]
fn reclaim<T>(
    rows: &[T],
    origins: &mut [u32],
    runs: &[Run],
    stale: &Merged<T>,
    mut same: impl FnMut(&T, &T) -> bool,
) {
    if stale.runs.is_empty() || rows.is_empty() {
        return;
    }
    let mut stale_runs = stale.runs.iter().peekable();
    let mut stale_start = 0;
    let mut start = 0;
    for run in runs {
        let run_len = index_from_u32(run.len);
        let range = start..start + run_len;
        start = range.end;
        if origins.get(range.start) != Some(&NEW) {
            continue;
        }
        while let Some(skipped) = stale_runs.next_if(|old| old.key < run.key) {
            stale_start += index_from_u32(skipped.len);
        }
        let Some(old) = stale_runs.next_if(|old| old.key == run.key) else {
            continue;
        };
        let old_len = index_from_u32(old.len);
        let old_range = stale_start..stale_start + old_len;
        stale_start = old_range.end;
        if old.len != run.len {
            continue;
        }
        let (Some(rows), Some(origins), Some(old_rows), Some(old_origins)) = (
            rows.get(range.clone()),
            origins.get_mut(range),
            stale.rows.get(old_range.clone()),
            stale.origins.get(old_range),
        ) else {
            continue;
        };
        for (((row, origin), old_row), old_origin) in
            rows.iter().zip(origins).zip(old_rows).zip(old_origins)
        {
            if same(row, old_row) {
                *origin = *old_origin;
            }
        }
    }
}

/// The rows of one arena of a graph: the rows `last` of the units that
/// keep their rows, with the rows of each decoded unit, in the order of
/// their runs.
#[cfg(test)]
fn merge<T>(
    last: Merged<T>,
    decoded: Vec<(usize, Vec<T>, Vec<Run>)>,
) -> Result<Merged<T>, CodecError> {
    let pending_cap: usize = decoded.iter().map(|(_, _, runs)| runs.len()).sum();
    let mut pending = Vec::with_capacity(pending_cap);
    let mut sources = Vec::with_capacity(decoded.len());
    for (source, (unit, rows, runs)) in decoded.into_iter().enumerate() {
        if runs
            .iter()
            .map(|run| index_from_u32(run.len))
            .sum::<usize>()
            != rows.len()
            || runs.windows(2).any(|pair| pair[0].key >= pair[1].key)
        {
            return Err(order_error());
        }
        let unit_u32 = u32::try_from(unit).map_err(|_| order_error())?;
        pending.extend(
            runs.into_iter()
                .map(|run| (run.key, source, unit_u32, run.len)),
        );
        sources.push(rows.into_iter());
    }
    pending.sort_unstable_by_key(|(key, ..)| *key);
    let Merged {
        rows: last_rows,
        origins: last_origins,
        runs: last_runs,
    } = last;
    if pending.windows(2).any(|pair| pair[0].0 == pair[1].0)
        || last_runs
            .iter()
            .map(|run| index_from_u32(run.len))
            .sum::<usize>()
            != last_rows.len()
        || last_origins.len() != last_rows.len()
    {
        return Err(order_error());
    }
    if pending.is_empty() {
        return Ok(Merged {
            rows: last_rows,
            origins: last_origins,
            runs: last_runs,
        });
    }
    let capacity = last_rows.len() + sources.iter().map(ExactSizeIterator::len).sum::<usize>();
    let mut rows = Vec::with_capacity(capacity);
    let mut origins = Vec::with_capacity(capacity);
    let mut runs = Vec::with_capacity(last_runs.len() + pending.len());
    let mut last_rows = last_rows.into_iter();
    let mut last_origins = last_origins.into_iter();
    let mut pending = pending.into_iter().peekable();
    let mut next_start = 0_u32;
    let mut emit = |rows: &mut Vec<T>,
                    origins: &mut Vec<u32>,
                    runs: &mut Vec<Run>,
                    next_start: &mut u32,
                    (key, source, unit, len_u32): (u64, usize, u32, u32)|
     -> Result<(), CodecError> {
        let len = index_from_u32(len_u32);
        if sources[source].len() < len {
            return Err(order_error());
        }
        rows.extend(sources[source].by_ref().take(len));
        origins.resize(origins.len() + len, NEW);
        runs.push(Run {
            key,
            unit,
            len: len_u32,
            start: *next_start,
            local_start: 0,
        });
        *next_start += len_u32;
        Ok(())
    };
    for mut run in last_runs {
        while let Some(next) = pending.next_if(|next| next.0 < run.key) {
            emit(&mut rows, &mut origins, &mut runs, &mut next_start, next)?;
        }
        if pending.peek().is_some_and(|next| next.0 == run.key) {
            return Err(order_error());
        }
        let len = index_from_u32(run.len);
        rows.extend(last_rows.by_ref().take(len));
        origins.extend(last_origins.by_ref().take(len));
        run.start = next_start;
        next_start += run.len;
        runs.push(run);
    }
    for next in pending {
        emit(&mut rows, &mut origins, &mut runs, &mut next_start, next)?;
    }
    Ok(Merged {
        rows,
        origins,
        runs,
    })
}

/// The stream whose record tables a [`StreamUnits`] decodes.
#[derive(Clone, Copy)]
pub struct Source<'s, 't> {
    /// The bytes of the stream.
    pub bytes: &'s [u8],
    /// Its kernel header.
    pub header: Option<&'s crate::kernel_header::KernelHeader>,
    /// The decoded carriers that its record tables share.
    pub carriers: &'s super::carriers::StreamCarriers<'t>,
    /// The name of the stream.
    pub stream: &'s str,
    /// The ids of its rows.
    pub format: IdFormat,
}

impl StreamUnits {
    /// No units.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `(unit_id, unit_local_row)` for global row `row` in arena `arena`.
    #[must_use]
    pub fn unit_for_row(&self, arena: usize, row: usize) -> Option<(u32, usize)> {
        let runs = self.runs.get(arena)?;
        let pos = runs.partition_point(|r| index_from_u32(r.start) <= row);
        let run = runs.get(pos.checked_sub(1)?)?;
        let start = index_from_u32(run.start);
        let len = index_from_u32(run.len);
        (row < start + len).then(|| (run.unit, index_from_u32(run.local_start) + (row - start)))
    }

    /// Materializes only the requested live clean units using an exact-policy
    /// scratch context so `ctx` is not double-charged for already-replayed traces.
    ///
    /// # Errors
    ///
    /// Returns an error if a unit id or slot is missing, or if decoding fails.
    pub fn materialize_units(
        &self,
        ctx: &DecodeContext<'_>,
        unit_ids: &[u32],
        records: &[impl AsRef<Record> + Sync],
        source: Source<'_, '_>,
    ) -> Result<MaterializedUnits, CodecError> {
        let mut out = FastMap::default();
        if unit_ids.is_empty() {
            return Ok(MaterializedUnits { units: out });
        }
        let table = source.carriers.table();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (local, _) = DecodeContext::from_root_bytes(source.bytes, &arena, ctx.policy())?;
        for &unit_id in unit_ids {
            let Some(unit) = self
                .units
                .get(index_from_u32(unit_id))
                .and_then(Option::as_ref)
            else {
                return Err(malformed("requested ASM unit is not live"));
            };
            let mut rows = Vec::with_capacity(unit.slots.len());
            for &slot in &unit.slots {
                let pos = self
                    .slot_to_pos
                    .position(slot)
                    .ok_or_else(|| malformed("requested ASM unit slot is missing"))?;
                rows.push(
                    records
                        .get(pos)
                        .ok_or_else(|| malformed("requested ASM unit position is out of bounds"))?
                        .as_ref(),
                );
            }
            let graph = super::decode_graph(
                &local,
                &rows,
                (source.header, table),
                source.stream,
                source.format,
                Purpose::Unit(source.bytes),
                None,
            )?;
            out.insert(unit_id, graph);
        }
        Ok(MaterializedUnits { units: out })
    }

    /// Materializes the complete `AsmBrep` for `records` on a scratch context
    /// (used for `#[cfg(test)]` shadow verification and rare full fallbacks).
    ///
    /// # Errors
    ///
    /// Returns an error if decoding fails.
    pub fn materialize_all(
        &self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        source: Source<'_, '_>,
    ) -> Result<AsmBrep, CodecError> {
        let table = source.carriers.table();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (local, _) = DecodeContext::from_root_bytes(source.bytes, &arena, ctx.policy())?;
        let mut graph = super::decode_graph(
            &local,
            records,
            (source.header, table),
            source.stream,
            source.format,
            Purpose::Unit(source.bytes),
            None,
        )?;
        graph.order = None;
        Ok(graph)
    }

    /// Decodes `records` by unit without retaining clean rows of the previous
    /// graph. Only rows belonging to broken or newly inserted units are placed
    /// in [`DeltaDecoded::new_rows`].
    ///
    /// # Errors
    ///
    /// The error of the decode of a unit, a refusal, or a graph whose rows
    /// do not keep the order of their decode.
    pub fn decode_delta_sparse_with_workers(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        delta: TableDelta<'_>,
        source: Source<'_, '_>,
        max_workers: usize,
        is_sketch_curve_link: impl Fn(&SourceAttribute) -> bool + Sync,
    ) -> Result<DeltaDecoded, CodecError> {
        let had_last = self.has_state;
        if !had_last {
            *self = Self::default();
        }
        let decoded = self.decode_from_sparse(
            ctx,
            records,
            if had_last { delta } else { TableDelta::Full },
            source,
            max_workers,
            &is_sketch_curve_link,
        );
        if decoded.is_err() || ctx.resource_refusal().is_some() {
            *self = Self::default();
        }
        decoded
    }

    fn next_epoch(&mut self) {
        self.epoch = match self.epoch.checked_add(1) {
            Some(next) => next,
            None => {
                self.broken_marks.fill(0);
                1
            }
        };
        if self.broken_marks.len() < self.units.len() {
            self.broken_marks.resize(self.units.len(), 0);
        }
    }

    #[inline]
    fn is_broken(&self, label: usize) -> bool {
        self.broken_marks
            .get(label)
            .is_some_and(|&mark| mark == self.epoch)
    }

    #[inline]
    fn mark_broken(&mut self, label: usize, broken_units: &mut Vec<usize>) {
        if let Some(mark) = self.broken_marks.get_mut(label) {
            if *mark != self.epoch {
                *mark = self.epoch;
                broken_units.push(label);
            }
        }
    }

    fn apply_record_updates(
        &mut self,
        records: &[impl AsRef<Record>],
        updated: &[(usize, usize)],
        deleted_old: &[usize],
        inserted: &[usize],
        first_shift_old: Option<usize>,
    ) -> Result<(), CodecError> {
        for &(op, np) in updated {
            self.records[op] = Held::of(records[np].as_ref());
        }
        if deleted_old.is_empty() && inserted.is_empty() {
            return Ok(());
        }
        let first_old = first_shift_old.unwrap_or(self.records.len());
        let old_len = self.records.len();
        let new_len = records.len();
        for &op in deleted_old {
            let slot = self.records[op].index;
            self.slot_to_pos.set(slot, NEW, new_len);
        }

        if inserted.is_empty() && deleted_old.len() <= 64 {
            let mut read = 0_usize;
            let mut shifted = 0_usize;
            while read < deleted_old.len() {
                let start = deleted_old[read];
                let mut end = start + 1;
                while read + 1 < deleted_old.len() && deleted_old[read + 1] == end {
                    read += 1;
                    end += 1;
                }
                self.records.drain(start - shifted..end - shifted);
                self.labels.drain(start - shifted..end - shifted);
                shifted += end - start;
                read += 1;
            }
            return self
                .slot_to_pos
                .update_tail(&self.records, first_old, new_len);
        }

        // Ensure dense capacity (or sparse fallback) once for all inserted slots before bulk tail write.
        if let Some(&last_np) = inserted.last() {
            let last_slot = records[last_np].as_ref().index;
            let pos_u32 = u32::try_from(last_np)
                .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
            self.slot_to_pos.set(last_slot, pos_u32, new_len);
        }

        self.scratch_records.clear();
        self.scratch_labels.clear();
        if let Some(tail_cap) = new_len.checked_sub(first_old) {
            if self.scratch_records.capacity() < tail_cap {
                self.scratch_records.reserve(tail_cap);
            }
            if self.scratch_labels.capacity() < tail_cap {
                self.scratch_labels.reserve(tail_cap);
            }
        }

        let mut cur = first_old;
        let mut del_idx = 0_usize;
        let mut ins_idx = 0_usize;
        while cur < old_len {
            if del_idx < deleted_old.len() && deleted_old[del_idx] == cur {
                del_idx += 1;
                cur += 1;
                continue;
            }
            let cur_slot = self.records[cur].index;
            while ins_idx < inserted.len() {
                let np = inserted[ins_idx];
                let ins_rec = records[np].as_ref();
                if ins_rec.index >= cur_slot {
                    break;
                }
                self.scratch_records.push(Held::of(ins_rec));
                self.scratch_labels.push(NONE);
                ins_idx += 1;
            }
            let next_del = deleted_old.get(del_idx).copied().unwrap_or(old_len);
            let span_end = match inserted.get(ins_idx) {
                Some(&np) => {
                    let next_ins_slot = records[np].as_ref().index;
                    let rel = self.records[cur..next_del]
                        .partition_point(|held| held.index < next_ins_slot);
                    cur + rel
                }
                None => next_del,
            };
            if span_end > cur {
                self.scratch_records
                    .extend_from_slice(&self.records[cur..span_end]);
                self.scratch_labels
                    .extend_from_slice(&self.labels[cur..span_end]);
                cur = span_end;
            }
        }
        while ins_idx < inserted.len() {
            let np = inserted[ins_idx];
            self.scratch_records.push(Held::of(records[np].as_ref()));
            self.scratch_labels.push(NONE);
            ins_idx += 1;
        }
        self.records.truncate(first_old);
        self.labels.truncate(first_old);
        self.records.append(&mut self.scratch_records);
        self.labels.append(&mut self.scratch_labels);

        for &np in inserted {
            let slot = records[np].as_ref().index;
            let pos_u32 = u32::try_from(np)
                .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
            self.slot_to_pos.set(slot, pos_u32, new_len);
        }
        self.slot_to_pos
            .update_tail(&self.records, first_old, new_len)
    }
}

struct SparseSpliced {
    segments: Vec<TailSegment>,
    removed_tail: Vec<u32>,
    next_start: u32,
}

/// Splices one dirty arena tail without retaining or copying clean rows.
/// Only rows from `decoded` are appended to `new_rows`.
fn splice_runs_sparse<T>(
    new_rows: &mut Vec<T>,
    out_runs: &mut Vec<Run>,
    tail_old_runs: Vec<Run>,
    prefix_len: usize,
    is_clean: impl Fn(usize) -> bool,
    decoded: Vec<(usize, Vec<T>, Vec<Run>)>,
) -> Result<SparseSpliced, CodecError> {
    let too_long = || malformed("an ASM graph holds more rows than its origins count");
    let mut pending_cap = 0_usize;
    let mut decoded_total_rows = 0_usize;
    for (_, rows, runs) in &decoded {
        if runs
            .iter()
            .map(|run| index_from_u32(run.len))
            .sum::<usize>()
            != rows.len()
            || runs.windows(2).any(|pair| pair[0].key >= pair[1].key)
        {
            return Err(order_error());
        }
        pending_cap += runs.len();
        decoded_total_rows += rows.len();
    }
    let mut pending = Vec::with_capacity(pending_cap);
    let mut sources = Vec::with_capacity(decoded.len());
    for (source, (unit, rows, runs)) in decoded.into_iter().enumerate() {
        let unit_u32 = u32::try_from(unit).map_err(|_| too_long())?;
        pending.extend(
            runs.into_iter()
                .map(|run| (run.key, source, unit_u32, run.len, run.local_start)),
        );
        sources.push(rows.into_iter());
    }
    pending.sort_unstable_by_key(|(key, ..)| *key);
    if pending.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(order_error());
    }

    let mut next_start = u32::try_from(prefix_len).map_err(|_| too_long())?;
    new_rows.reserve(decoded_total_rows);
    out_runs.reserve(tail_old_runs.len() + pending.len());

    let mut segments = Vec::new();
    let mut removed_tail = Vec::new();
    let mut clean_span: Option<(u32, u32)> = None;
    let mut dirty_rows: Vec<u32> = Vec::new();
    let mut pending_iter = pending.into_iter().peekable();

    let flush_clean = |clean_span: &mut Option<(u32, u32)>, segments: &mut Vec<TailSegment>| {
        if let Some((old_start, len)) = clean_span.take() {
            segments.push(TailSegment::Copy { old_start, len });
        }
    };
    let flush_dirty = |dirty_rows: &mut Vec<u32>, segments: &mut Vec<TailSegment>| {
        if !dirty_rows.is_empty() {
            segments.push(TailSegment::Rows(std::mem::take(dirty_rows)));
        }
    };

    for mut run in tail_old_runs {
        if !is_clean(index_from_u32(run.unit)) {
            flush_clean(&mut clean_span, &mut segments);
            let end = run.start.checked_add(run.len).ok_or_else(too_long)?;
            removed_tail.extend(run.start..end);
            continue;
        }
        if pending_iter.peek().is_some_and(|next| next.0 < run.key) {
            flush_clean(&mut clean_span, &mut segments);
            while let Some((key, source, unit, len_u32, local_start)) =
                pending_iter.next_if(|next| next.0 < run.key)
            {
                let p_len = index_from_u32(len_u32);
                if sources[source].len() < p_len {
                    return Err(order_error());
                }
                new_rows.extend(sources[source].by_ref().take(p_len));
                dirty_rows.resize(dirty_rows.len() + p_len, NEW);
                out_runs.push(Run {
                    key,
                    unit,
                    len: len_u32,
                    start: next_start,
                    local_start,
                });
                next_start = next_start.checked_add(len_u32).ok_or_else(too_long)?;
            }
            flush_dirty(&mut dirty_rows, &mut segments);
        }
        if pending_iter.peek().is_some_and(|next| next.0 == run.key) {
            return Err(order_error());
        }
        flush_dirty(&mut dirty_rows, &mut segments);
        match &mut clean_span {
            Some((span_start, span_len)) if *span_start + *span_len == run.start => {
                *span_len = span_len.checked_add(run.len).ok_or_else(too_long)?;
            }
            _ => {
                flush_clean(&mut clean_span, &mut segments);
                clean_span = Some((run.start, run.len));
            }
        }
        run.start = next_start;
        next_start = next_start.checked_add(run.len).ok_or_else(too_long)?;
        out_runs.push(run);
    }
    flush_clean(&mut clean_span, &mut segments);
    for (key, source, unit, len_u32, local_start) in pending_iter {
        let p_len = index_from_u32(len_u32);
        if sources[source].len() < p_len {
            return Err(order_error());
        }
        new_rows.extend(sources[source].by_ref().take(p_len));
        dirty_rows.resize(dirty_rows.len() + p_len, NEW);
        out_runs.push(Run {
            key,
            unit,
            len: len_u32,
            start: next_start,
            local_start,
        });
        next_start = next_start.checked_add(len_u32).ok_or_else(too_long)?;
    }
    flush_dirty(&mut dirty_rows, &mut segments);
    Ok(SparseSpliced {
        segments,
        removed_tail,
        next_start,
    })
}

fn fold_unit_slice<T: Clone>(
    runs: &[Run],
    units: &[Option<Unit>],
    slice_of: impl Fn(&Unit) -> &[T],
) -> Vec<T> {
    if runs.is_empty() {
        return Vec::new();
    }
    let mut cursors = FastMap::<u32, usize>::default();
    let mut out = Vec::new();
    for run in runs {
        let Some(unit) = units.get(index_from_u32(run.unit)).and_then(Option::as_ref) else {
            continue;
        };
        let slice = slice_of(unit);
        let len = index_from_u32(run.len);
        let off = cursors.entry(run.unit).or_insert(0);
        if let Some(sub) = slice.get(*off..*off + len) {
            out.extend_from_slice(sub);
            *off += len;
        }
    }
    out
}

fn fold_region_bodies(runs: &[Run], units: &[Option<Unit>]) -> FastSet<BodyId> {
    let mut out = FastSet::default();
    if runs.is_empty() {
        return out;
    }
    let mut cursors = FastMap::<u32, usize>::default();
    for run in runs {
        let Some(unit) = units.get(index_from_u32(run.unit)).and_then(Option::as_ref) else {
            continue;
        };
        let len = index_from_u32(run.len);
        let off = cursors.entry(run.unit).or_insert(0);
        if let Some(sub) = unit.region_flags.get(*off..*off + len) {
            for (body, is_region) in sub {
                if *is_region {
                    out.insert(body.clone());
                } else {
                    out.remove(body);
                }
            }
            *off += len;
        }
    }
    out
}

impl StreamUnits {
    fn decode_from_sparse(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        delta: TableDelta<'_>,
        source: Source<'_, '_>,
        max_workers: usize,
        is_sketch_curve_link: &(impl Fn(&SourceAttribute) -> bool + Sync),
    ) -> Result<DeltaDecoded, CodecError> {
        let had_last = self.has_state;
        self.next_epoch();

        let mut broken_units = Vec::new();
        let mut dirty_positions = Vec::new();

        if had_last {
            let use_delta = match delta {
                TableDelta::Changed { slots } => {
                    if slots.windows(2).any(|w| w[0] >= w[1]) {
                        return Err(malformed("an ASM table delta is not in slot order"));
                    }
                    Some(slots)
                }
                TableDelta::Full => None,
            };

            let mut updated = Vec::new();
            let mut deleted_old = Vec::new();
            let mut inserted = Vec::new();
            let mut first_shift_old = None::<usize>;
            let mut fallback_full = false;

            if let Some(slots) = use_delta {
                let mut shift = 0_isize;
                let mut min_new_pos = 0_usize;
                for &slot_i64 in slots {
                    let Ok(slot) = usize::try_from(slot_i64) else {
                        continue;
                    };
                    if let Some(op) = self.slot_to_pos.position(slot) {
                        let expected_isize = isize::try_from(op)
                            .map_err(|_| malformed("ASM record count overflows isize"))?
                            + shift;
                        let expected = usize::try_from(expected_isize).ok();
                        if let Some(np) = expected
                            .filter(|&np| records.get(np).is_some_and(|r| r.as_ref().index == slot))
                        {
                            min_new_pos = np + 1;
                            if !self.records[op].is(records[np].as_ref()) {
                                self.mark_broken(self.labels[op], &mut broken_units);
                                updated.push((op, np));
                            }
                        } else if expected.is_some_and(|np| {
                            records.get(np).is_some_and(|r| r.as_ref().index < slot)
                        }) {
                            fallback_full = true;
                            break;
                        } else {
                            self.mark_broken(self.labels[op], &mut broken_units);
                            deleted_old.push(op);
                            first_shift_old = Some(first_shift_old.map_or(op, |cur| cur.min(op)));
                            shift -= 1;
                        }
                    } else {
                        match records[min_new_pos..]
                            .binary_search_by_key(&slot, |r| r.as_ref().index)
                        {
                            Ok(rel) => {
                                let np = min_new_pos + rel;
                                if (np > 0 && records[np - 1].as_ref().index >= slot)
                                    || (np + 1 < records.len()
                                        && records[np + 1].as_ref().index <= slot)
                                {
                                    return Err(malformed(
                                        "an ASM record table is not in slot order",
                                    ));
                                }
                                min_new_pos = np + 1;
                                inserted.push(np);
                                let np_isize = isize::try_from(np)
                                    .map_err(|_| malformed("ASM record count overflows isize"))?;
                                let old_equiv = usize::try_from(np_isize - shift)
                                    .map_err(|_| malformed("ASM delta shift underflow"))?;
                                first_shift_old = Some(
                                    first_shift_old.map_or(old_equiv, |cur| cur.min(old_equiv)),
                                );
                                shift += 1;
                            }
                            Err(rel) => {
                                min_new_pos += rel;
                            }
                        }
                    }
                }
                if !fallback_full {
                    let old_len = isize::try_from(self.records.len())
                        .map_err(|_| malformed("ASM record count overflows isize"))?;
                    let new_len = isize::try_from(records.len())
                        .map_err(|_| malformed("ASM record count overflows isize"))?;
                    if old_len + shift != new_len {
                        fallback_full = true;
                    }
                }
                if fallback_full {
                    // Reset broken marks and fall back to full table comparison.
                    self.next_epoch();
                    broken_units.clear();
                    updated.clear();
                    deleted_old.clear();
                    inserted.clear();
                    first_shift_old = None;
                }
            }

            if use_delta.is_none() || fallback_full {
                if records
                    .windows(2)
                    .any(|pair| pair[0].as_ref().index >= pair[1].as_ref().index)
                {
                    return Err(malformed("an ASM record table is not in slot order"));
                }
                let mut old = 0_usize;
                for (np, record) in records.iter().map(AsRef::as_ref).enumerate() {
                    while self
                        .records
                        .get(old)
                        .is_some_and(|held| held.index < record.index)
                    {
                        self.mark_broken(self.labels[old], &mut broken_units);
                        deleted_old.push(old);
                        first_shift_old = Some(first_shift_old.map_or(old, |cur| cur.min(old)));
                        old += 1;
                    }
                    if let Some(held) = self
                        .records
                        .get(old)
                        .filter(|held| held.index == record.index)
                    {
                        if !held.is(record) {
                            self.mark_broken(self.labels[old], &mut broken_units);
                            updated.push((old, np));
                        }
                        old += 1;
                    } else {
                        inserted.push(np);
                        first_shift_old = Some(first_shift_old.map_or(old, |cur| cur.min(old)));
                    }
                }
                while old < self.records.len() {
                    self.mark_broken(self.labels[old], &mut broken_units);
                    deleted_old.push(old);
                    first_shift_old = Some(first_shift_old.map_or(old, |cur| cur.min(old)));
                    old += 1;
                }
            }

            let open_units = std::mem::take(&mut self.open_units);
            for label in open_units {
                self.mark_broken(label, &mut broken_units);
            }

            for &np in updated.iter().map(|(_, np)| np).chain(inserted.iter()) {
                let record = records[np].as_ref();
                for target in references(record) {
                    if let Some(old_t_pos) = self.slot_to_pos.position(target) {
                        let t_label = self.labels[old_t_pos];
                        self.mark_broken(t_label, &mut broken_units);
                    }
                }
            }

            self.apply_record_updates(records, &updated, &deleted_old, &inserted, first_shift_old)?;

            for &label in &broken_units {
                if let Some(unit) = &self.units[label] {
                    for &slot in &unit.slots {
                        if let Some(pos) = self.slot_to_pos.position(slot) {
                            dirty_positions.push(pos);
                        }
                    }
                }
            }
            dirty_positions.extend_from_slice(&inserted);
            dirty_positions.sort_unstable();
            dirty_positions.dedup();
        } else {
            if records
                .windows(2)
                .any(|pair| pair[0].as_ref().index >= pair[1].as_ref().index)
            {
                return Err(malformed("an ASM record table is not in slot order"));
            }
            self.slot_to_pos = PersistentSlotIndex::build(records)?;
            self.records = records.iter().map(|r| Held::of(r.as_ref())).collect();
            self.labels.clear();
            self.labels.resize(records.len(), NONE);
            dirty_positions.extend(0..records.len());
        }

        // Subtract broken units from clean-unit summaries and replay remaining clean units.
        for &label in &broken_units {
            if let Some(unit) = &self.units[label] {
                if let Some((amounts, peak)) = unit.trace.additive_charges() {
                    self.clean_trace_totals.remove(amounts, peak);
                } else {
                    self.complex_units.remove(&label);
                }
                stats_sub(&mut self.clean_stats, &unit.stats);
            }
        }

        let replayed_fast = if self.complex_units.is_empty() {
            match self.clean_trace_totals.summary() {
                Some((amounts, max_peak)) => {
                    self.clean_trace_totals.count == 0
                        || ctx.accept_additive_summary(amounts, max_peak)
                }
                None => false,
            }
        } else {
            false
        };

        if !replayed_fast {
            for (label, unit) in self.units.iter().enumerate() {
                if self.is_broken(label) {
                    continue;
                }
                if let Some(unit) = unit {
                    if !ctx.accept_trace(&unit.trace) {
                        return Err(malformed("an ASM unit's operations do not fit the decode"));
                    }
                }
            }
        }

        // Run DSU only over `dirty_positions` (which is sorted in ascending `pos` order).
        let is_full_dirty = dirty_positions.len() == records.len();
        let mut parent: Vec<usize> = (0..dirty_positions.len()).collect();
        let mut dangling = Vec::new();
        for (local_at, &at) in dirty_positions.iter().enumerate() {
            let record = records[at].as_ref();
            for target_slot in references(record) {
                let Some(target_pos) = self.slot_to_pos.position(target_slot) else {
                    dangling.push(local_at);
                    continue;
                };
                let local_target = if is_full_dirty {
                    Ok(target_pos)
                } else {
                    dirty_positions.binary_search(&target_pos)
                };
                let Ok(local_target) = local_target else {
                    return Err(malformed("an ASM record refers into a unit it is not in"));
                };
                let (a, b) = (find(&mut parent, local_at), find(&mut parent, local_target));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        let dangling = dangling
            .into_iter()
            .map(|local_at| find(&mut parent, local_at))
            .collect::<FastSet<_>>();
        let mut members = BTreeMap::<usize, Vec<usize>>::new();
        for (local_at, &at) in dirty_positions.iter().enumerate() {
            members
                .entry(find(&mut parent, local_at))
                .or_default()
                .push(at);
        }

        // Each dirty unit decodes alone, under a label that no surviving unit holds.
        let mut next_label = self.units.len();
        let mut fresh = std::mem::take(&mut self.free);
        let mut decoded = Vec::with_capacity(members.len());
        let mut units = Vec::with_capacity(members.len());
        let members = members.into_iter().collect::<Vec<_>>();
        let table = source.carriers.table();
        let decode = |local: &DecodeContext<'_>,
                      positions: &[usize],
                      carriers: Option<&super::carriers::StreamCarriers<'_>>| {
            let rows = positions
                .iter()
                .map(|&at| records[at].as_ref())
                .collect::<Vec<_>>();
            local.record_trace(|| {
                super::decode_graph(
                    local,
                    &rows,
                    (source.header, table),
                    source.stream,
                    source.format,
                    Purpose::Unit(source.bytes),
                    carriers,
                )
            })
        };
        let available = cadmpeg_core::parallelism::available_helpers();
        let workers = match available.checked_add(1) {
            Some(limit) => max_workers.min(limit),
            None => max_workers,
        }
        .max(1);
        let mut pending = Vec::new();
        if workers > 1 && members.len() >= 2 && dirty_positions.len() >= 512 {
            // Bound the number of private subtype reach tables even when
            // the stream holds many disconnected single-record units.
            let chunks = members
                .chunks(members.len().div_ceil(2 * workers))
                .collect::<Vec<_>>();
            for fork in ctx.fork_each(workers, &chunks, |local, chunk| {
                let carriers = had_last.then(|| super::carriers::StreamCarriers::new(table));
                chunk
                    .iter()
                    .map(|(_, positions)| {
                        let (graph, trace) = decode(local, positions, carriers.as_ref());
                        Some((graph.ok()?, trace))
                    })
                    .collect::<Option<Vec<_>>>()
            }) {
                if !ctx.commit_fork(&fork) {
                    break;
                }
                pending.extend(fork.value);
            }
        }
        let mut pending = pending.into_iter();
        let mut dirty_arenas_mask = 0_u64;
        let mut first_dirty_key = [u64::MAX; ARENAS];
        for &label in &broken_units {
            if let Some(unit) = &self.units[label] {
                dirty_arenas_mask |= unit.arenas_mask;
                for &(arena_idx, min_key) in &unit.arena_min_keys {
                    let idx = usize::from(arena_idx);
                    first_dirty_key[idx] = first_dirty_key[idx].min(min_key);
                }
            }
        }

        for (root, positions) in members {
            let label = fresh.pop().unwrap_or_else(|| {
                next_label += 1;
                next_label - 1
            });
            let (graph, trace) = match pending.next() {
                Some((graph, trace)) => (Ok(graph), trace),
                None => decode(ctx, &positions, had_last.then_some(source.carriers)),
            };
            let mut graph = graph?;
            if ctx.resource_refusal().is_some() {
                return Err(malformed("an ASM unit's decode is refused"));
            }
            let order = graph
                .order
                .take()
                .ok_or_else(|| malformed("an ASM unit's decode records no order"))?;
            if order.broken {
                return Err(malformed("an ASM unit's decode drops rows it emitted"));
            }
            let mut arenas_mask = 0_u64;
            let mut arena_min_keys = Vec::new();
            for (arena_idx, arena_runs) in order.runs.iter().enumerate() {
                if let Some(first_run) = arena_runs.first() {
                    let bit = 1_u64 << arena_idx;
                    arenas_mask |= bit;
                    dirty_arenas_mask |= bit;
                    first_dirty_key[arena_idx] = first_dirty_key[arena_idx].min(first_run.key);
                    let arena_u8 = u8::try_from(arena_idx)
                        .map_err(|_| malformed("ASM arena count exceeds u8"))?;
                    arena_min_keys.push((arena_u8, first_run.key));
                }
            }
            let mut slots = Vec::with_capacity(positions.len());
            for &at in &positions {
                self.labels[at] = label;
                slots.push(records[at].as_ref().index);
            }
            let trace = Rc::new(trace);
            let stats = std::mem::take(&mut graph.stats);
            let bodies = graph
                .bodies
                .iter()
                .map(|b| b.id.clone())
                .collect::<Vec<_>>()
                .into_boxed_slice();
            let body_native_keys = graph.body_native_keys.clone().into_boxed_slice();
            let region_flags = compute_region_flags(&graph, is_sketch_curve_link);
            let unbounded_faces = graph.unbounded_faces.clone().into_boxed_slice();
            let undecoded_procedural_curve_edges = graph
                .undecoded_procedural_curve_edges
                .clone()
                .into_boxed_slice();
            let approximated_procedural_curve_edges = graph
                .approximated_procedural_curve_edges
                .clone()
                .into_boxed_slice();
            let withheld = graph.withheld.clone().into_boxed_slice();
            let open = dangling.contains(&root);
            units.push((
                label,
                Unit {
                    trace,
                    stats,
                    slots,
                    arenas_mask,
                    arena_min_keys: arena_min_keys.into_boxed_slice(),
                    open,
                    bodies,
                    body_native_keys,
                    region_flags,
                    unbounded_faces,
                    undecoded_procedural_curve_edges,
                    approximated_procedural_curve_edges,
                    withheld,
                },
            ));
            decoded.push((label, graph, order.runs));
        }
        for (_, unit, order) in &decoded {
            let lens = lens(unit);
            for (&len, runs) in lens.iter().zip(order.iter()) {
                if len > 0 && runs.is_empty() {
                    return Err(order_error());
                }
            }
        }

        let mut new_rows = AsmBrep::default();
        let mut origins = Origins::default();
        let mut runs: [Vec<Run>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let too_long = || malformed("an ASM graph holds more rows than its origins count");
        let epoch = self.epoch;
        let broken_marks = &self.broken_marks;
        let is_clean = |unit_label: usize| -> bool {
            broken_marks
                .get(unit_label)
                .is_none_or(|&mark| mark != epoch)
        };

        let mut arena = 0_usize;
        macro_rules! merge_arenas_sparse {
            ($($name:ident),*) => {$(
                let bit = 1_u64 << arena;
                if !had_last {
                    let parts = decoded
                        .iter_mut()
                        .filter_map(|(label, unit, order)| {
                            let unit_rows = std::mem::take(&mut unit.$name);
                            let mut unit_runs = std::mem::take(&mut order[arena]);
                            if unit_rows.is_empty() && unit_runs.is_empty() {
                                return None;
                            }
                            let label_u32 = u32::try_from(*label).ok()?;
                            for run in &mut unit_runs {
                                run.unit = label_u32;
                            }
                            Some((*label, unit_rows, unit_runs))
                        })
                        .collect::<Vec<_>>();
                    let spliced = splice_runs_sparse(
                        &mut new_rows.$name,
                        &mut runs[arena],
                        Vec::new(),
                        0,
                        is_clean,
                        parts,
                    )?;
                    let len = index_from_u32(spliced.next_start);
                    origins.$name = if len == 0 {
                        ArenaOrigins::Identity(0)
                    } else {
                        let mut full = Vec::new();
                        full.resize(len, NEW);
                        ArenaOrigins::Full(full)
                    };
                } else if (dirty_arenas_mask & bit) == 0 {
                    runs[arena] = std::mem::take(&mut self.runs[arena]);
                    let len_u32 = runs[arena]
                        .last()
                        .map_or(Ok(0), |r| r.start.checked_add(r.len).ok_or_else(too_long))?;
                    origins.$name = ArenaOrigins::Identity(len_u32);
                } else {
                    let mut out_runs = std::mem::take(&mut self.runs[arena]);
                    let old_total_len = out_runs
                        .last()
                        .map_or(Ok(0), |r| {
                            r.start
                                .checked_add(r.len)
                                .map(index_from_u32)
                                .ok_or_else(too_long)
                        })?;
                    let first_dirty_run =
                        out_runs.partition_point(|r| r.key < first_dirty_key[arena]);
                    let prefix_len = out_runs
                        .get(first_dirty_run)
                        .map_or(old_total_len, |r| index_from_u32(r.start));
                    let tail_old_runs = out_runs.split_off(first_dirty_run);
                    let parts = decoded
                        .iter_mut()
                        .filter_map(|(label, unit, order)| {
                            let unit_rows = std::mem::take(&mut unit.$name);
                            let mut unit_runs = std::mem::take(&mut order[arena]);
                            if unit_rows.is_empty() && unit_runs.is_empty() {
                                return None;
                            }
                            let label_u32 = u32::try_from(*label).ok()?;
                            for run in &mut unit_runs {
                                run.unit = label_u32;
                            }
                            Some((*label, unit_rows, unit_runs))
                        })
                        .collect::<Vec<_>>();
                    let spliced = splice_runs_sparse(
                        &mut new_rows.$name,
                        &mut out_runs,
                        tail_old_runs,
                        prefix_len,
                        is_clean,
                        parts,
                    )?;
                    let prefix_u32 = u32::try_from(prefix_len).map_err(|_| too_long())?;
                    origins.$name = if spliced.removed_tail.is_empty() && spliced.segments.is_empty()
                    {
                        ArenaOrigins::Identity(prefix_u32)
                    } else if spliced.removed_tail.is_empty()
                        && spliced.segments.len() == 1
                        && matches!(
                            spliced.segments[0],
                            TailSegment::Copy { old_start, .. } if old_start == prefix_u32
                        )
                    {
                        ArenaOrigins::Identity(spliced.next_start)
                    } else {
                        ArenaOrigins::PrefixIdentity {
                            prefix_len: prefix_u32,
                            segments: spliced.segments,
                            removed_tail: spliced.removed_tail,
                        }
                    };
                    runs[arena] = out_runs;
                }
                arena += 1;
            )*};
        }
        asm_arenas!(merge_arenas_sparse);
        debug_assert_eq!(arena, ARENAS);

        // Update `self.free`, `self.units`, `self.open_units`, `self.clean_trace_totals`,
        // `self.complex_units`, and `self.clean_stats`.
        self.free = fresh;
        broken_units.sort_unstable();
        for label in broken_units {
            if self.units[label].take().is_some() {
                self.free.push(label);
            }
        }
        if self.units.len() < next_label {
            self.units.resize_with(next_label, || None);
        }
        self.open_units.clear();
        for (label, unit) in units {
            if let Some((amounts, peak)) = unit.trace.additive_charges() {
                self.clean_trace_totals.add(amounts, peak);
            } else {
                self.complex_units.insert(label);
            }
            stats_add(&mut self.clean_stats, &unit.stats);
            if unit.open {
                self.open_units.push(label);
            }
            self.units[label] = Some(unit);
        }
        self.runs = runs;
        self.has_state = true;

        let bodies_idx = const { arena_idx("bodies").unwrap() };
        let body_keys_idx = const { arena_idx("body_native_keys").unwrap() };
        let regions_idx = const { arena_idx("regions").unwrap() };
        let unbounded_idx = const { arena_idx("unbounded_faces").unwrap() };
        let undec_idx = const { arena_idx("undecoded_procedural_curve_edges").unwrap() };
        let approx_idx = const { arena_idx("approximated_procedural_curve_edges").unwrap() };
        let withheld_idx = const { arena_idx("withheld").unwrap() };

        let bodies = fold_unit_slice(&self.runs[bodies_idx], &self.units, |u| &u.bodies);
        let mut body_native_keys = fold_unit_slice(&self.runs[body_keys_idx], &self.units, |u| {
            &u.body_native_keys
        });
        for (ordinal, key) in body_native_keys.iter_mut().enumerate() {
            key.body_ordinal = u32::try_from(ordinal)
                .map_err(|_| malformed("ASM native record index exceeds the u32 range"))?;
        }
        if !had_last {
            for (ordinal, key) in new_rows.body_native_keys.iter_mut().enumerate() {
                key.body_ordinal = u32::try_from(ordinal)
                    .map_err(|_| malformed("ASM native record index exceeds the u32 range"))?;
            }
        }
        let sketch_region_bodies = fold_region_bodies(&self.runs[regions_idx], &self.units);
        let unbounded_faces = fold_unit_slice(&self.runs[unbounded_idx], &self.units, |u| {
            &u.unbounded_faces
        });
        let undecoded_procedural_curve_edges =
            fold_unit_slice(&self.runs[undec_idx], &self.units, |u| {
                &u.undecoded_procedural_curve_edges
            });
        let approximated_procedural_curve_edges =
            fold_unit_slice(&self.runs[approx_idx], &self.units, |u| {
                &u.approximated_procedural_curve_edges
            });
        let withheld = fold_unit_slice(&self.runs[withheld_idx], &self.units, |u| &u.withheld);

        Ok(DeltaDecoded {
            origins,
            new_rows,
            bodies,
            body_native_keys,
            sketch_region_bodies,
            unbounded_faces,
            undecoded_procedural_curve_edges,
            approximated_procedural_curve_edges,
            withheld,
            stats: self.clean_stats.clone(),
        })
    }
}

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
impl Clone for StreamUnits {
    fn clone(&self) -> Self {
        Self {
            records: self.records.clone(),
            labels: self.labels.clone(),
            slot_to_pos: self.slot_to_pos.clone(),
            units: self
                .units
                .iter()
                .map(|unit| {
                    unit.as_ref().map(|unit| Unit {
                        trace: Rc::clone(&unit.trace),
                        stats: unit.stats.clone(),
                        slots: unit.slots.clone(),
                        arenas_mask: unit.arenas_mask,
                        arena_min_keys: unit.arena_min_keys.clone(),
                        open: unit.open,
                        bodies: unit.bodies.clone(),
                        body_native_keys: unit.body_native_keys.clone(),
                        region_flags: unit.region_flags.clone(),
                        unbounded_faces: unit.unbounded_faces.clone(),
                        undecoded_procedural_curve_edges: unit
                            .undecoded_procedural_curve_edges
                            .clone(),
                        approximated_procedural_curve_edges: unit
                            .approximated_procedural_curve_edges
                            .clone(),
                        withheld: unit.withheld.clone(),
                    })
                })
                .collect(),
            free: self.free.clone(),
            open_units: self.open_units.clone(),
            broken_marks: self.broken_marks.clone(),
            epoch: self.epoch,
            clean_trace_totals: self.clean_trace_totals.clone(),
            complex_units: self.complex_units.clone(),
            clean_stats: self.clean_stats.clone(),
            has_state: self.has_state,
            runs: self.runs.clone(),
            scratch_records: Vec::new(),
            scratch_labels: Vec::new(),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
use super::ChainOrder;

/// A copy of a graph of a decode by unit, which holds no annotation records.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn clone_graph(graph: &AsmBrep) -> AsmBrep {
    assert!(graph.annotation_records.is_empty());
    macro_rules! copy {
        ($($arena:ident),*) => {
            AsmBrep {
                $($arena: copy!(@ $arena),)*
                stats: graph.stats.clone(),
                chain_order: ChainOrder {
                    body_regions: graph.chain_order.body_regions.clone(),
                    shell_faces: graph.chain_order.shell_faces.clone(),
                },
                order: graph.order.clone(),
            }
        };
        (@ annotation_records) => { Vec::new() };
        (@ $arena:ident) => { graph.$arena.clone() };
    }
    asm_arenas!(copy)
}
