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

use cadmpeg_core::bytes::bytes_eq;
use cadmpeg_ir::disjoint_set;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};

use super::{asm_arenas, AsmBrep, ChainOrder, FastMap, FastSet, Purpose, Stats};
use crate::ids::IdFormat;
use crate::sab::{Record, Token, TokenSlice};

mod floats;

/// The origin of a row that the last graph does not hold.
pub const NEW: u32 = u32::MAX;

const NONE: usize = usize::MAX;

macro_rules! count {
    ($($arena:ident),*) => {
        const ARENAS: usize = [$(stringify!($arena)),*].len();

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

fn key(pass: Pass, index: usize) -> u64 {
    (pass.ordinal() << 48) | (u64_from_index(index) & ((1 << 48) - 1))
}

#[derive(Clone, Copy, Debug)]
struct Run {
    key: u64,
    unit: u32,
    len: u32,
    start: u32,
}

/// The pass and record that emitted each row of each arena of a graph.
#[derive(Clone)]
pub struct RowOrder {
    pass: Pass,
    key: u64,
    lens: [usize; ARENAS],
    runs: [Vec<Run>; ARENAS],
    broken: bool,
}

impl Default for RowOrder {
    fn default() -> Self {
        Self {
            pass: Pass::End,
            key: 0,
            lens: [0; ARENAS],
            runs: std::array::from_fn(|_| Vec::new()),
            broken: false,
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

/// The graph of a record table, and where its rows come from.
pub struct Decoded {
    /// The graph, with no row order.
    pub graph: AsmBrep,
    /// Where each row of `graph` comes from.
    pub origins: Origins,
}

struct Unit {
    trace: Rc<DecodeTrace>,
    stats: Stats,
    slots: Vec<usize>,
    arenas_mask: u64,
    arena_min_keys: Box<[(u8, u64)]>,
    open: bool,
}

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

    fn is(&self, record: &Record) -> bool {
        self.index == record.index
            && self.tokens.ptr_eq(&record.tokens)
            && self.offset == record.offset
            && self.len == record.len
    }
}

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

/// The units of the last record table of one stream that a decode by unit
/// read, and the rows of its graph.
pub struct StreamUnits {
    records: Vec<Held>,
    labels: Vec<usize>,
    slot_to_pos: PersistentSlotIndex,
    units: Vec<Option<Unit>>,
    free: Vec<usize>,
    open_units: Vec<usize>,
    broken_marks: Vec<u32>,
    epoch: u32,
    /// Epoch-stamped mapping from table position to DSU local index.
    dirty_local: Vec<(u32, u32)>,
    dirty_epoch: u32,
    clean_trace_totals: TraceSummary,
    complex_units: BTreeSet<usize>,
    clean_stats: Stats,
    graph: Option<AsmBrep>,
    shadow: Option<ShadowGraph>,
    shadow_prior_seq: Option<u64>,
    active_scope: (Option<String>, String),
    runs: [Vec<Run>; ARENAS],
    scratch_records: Vec<Held>,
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
            dirty_local: Vec::new(),
            dirty_epoch: 0,
            clean_trace_totals: TraceSummary::default(),
            complex_units: BTreeSet::new(),
            clean_stats: Stats::default(),
            graph: None,
            shadow: None,
            shadow_prior_seq: None,
            active_scope: (None, String::new()),
            runs: std::array::from_fn(|_| Vec::new()),
            scratch_records: Vec::new(),
            scratch_labels: Vec::new(),
        }
    }
}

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

fn malformed(what: &'static str) -> CodecError {
    CodecError::malformed(what)
}

struct Merged<T> {
    rows: Vec<T>,
    origins: Vec<u32>,
    runs: Vec<Run>,
}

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

struct NewRun {
    seg_idx: usize,
    seg_off: usize,
    row_start: usize,
    run: Run,
}

struct TailSpliced<T> {
    segments: Vec<TailSegment>,
    new_runs: Vec<NewRun>,
    stale: Merged<T>,
}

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

struct StaleSlice<'a, T> {
    rows: &'a [T],
    origins: &'a [u32],
    runs: &'a [Run],
}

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

struct ShrunkTail {
    segments: Vec<TailSegment>,
    removed: Vec<u32>,
}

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

/// Optional namespace qualifier and format-local prefix applied directly when
/// decoding stream units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdentityScope<'s> {
    /// Multi-blob ASM namespace (`brep/<namespace>/brep`).
    pub namespace: Option<&'s str>,
    /// Format-local prefix inserted directly after `<format>:`.
    pub prefix: &'s str,
}

impl IdentityScope<'_> {
    /// Whether this scope can be applied directly during unit decoding without
    /// altering malformed-id refusal semantics.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        let ns_ok = self
            .namespace
            .is_none_or(crate::ids::is_valid_brep_namespace);
        let prefix_ok = self.prefix.is_empty()
            || cadmpeg_ir::ids::IdentityComponent::try_new(format!("{}brep", self.prefix)).is_ok();
        ns_ok && prefix_ok
    }

    #[inline]
    fn matches(&self, active: &(Option<String>, String)) -> bool {
        active.0.as_deref() == self.namespace && active.1.as_str() == self.prefix
    }

    fn to_owned_pair(self) -> (Option<String>, String) {
        (self.namespace.map(str::to_owned), self.prefix.to_owned())
    }
}

fn prefix_unit_graph(
    ctx: &DecodeContext<'_>,
    graph: &mut AsmBrep,
    format: IdFormat,
    prefix: &str,
) -> Result<(), CodecError> {
    if prefix.is_empty() {
        return Ok(());
    }
    let format_prefix = format!("{format}:");
    let owned_format_prefix = format_prefix.clone();
    let owned_prefix = prefix.to_owned();
    let mut map = IdentityMap::bijective_prefix(&format_prefix, prefix, move |id: &str| {
        Ok(id.strip_prefix(&owned_format_prefix).map_or_else(
            || id.to_owned(),
            |local| format!("{owned_format_prefix}{owned_prefix}{local}"),
        ))
    })
    .unwrap_or_else(|| {
        let fp = format!("{format}:");
        IdentityMap::new(move |id: &str| {
            Ok(id
                .strip_prefix(&fp)
                .map_or_else(|| id.to_owned(), |local| format!("{fp}{prefix}{local}")))
        })
    });
    macro_rules! rewrite_arena {
        ($($field:ident),* $(,)?) => {
            $(
                if !graph.$field.is_empty() {
                    let taken = std::mem::take(&mut graph.$field);
                    graph.$field = taken.rewrite_identities(ctx, &mut map)?;
                }
            )*
        };
    }
    asm_arenas!(rewrite_arena);
    let stats = std::mem::take(&mut graph.stats);
    graph.stats = stats.rewrite_identities(ctx, &mut map)?;
    map.finish()
}

const LOCAL_BIT: u32 = 1 << 31;

/// One arena whose unchanged kept rows may live in the caller's prior
/// [`Topology`] instead of being duplicated inside [`StreamUnits`].
#[derive(Debug)]
pub struct ShadowArena<T> {
    tags: Vec<u32>,
    local: Vec<T>,
    evicted_count: usize,
}

impl<T> Default for ShadowArena<T> {
    fn default() -> Self {
        Self {
            tags: Vec::new(),
            local: Vec::new(),
            evicted_count: 0,
        }
    }
}

impl<T> ShadowArena<T> {
    fn from_vec(rows: Vec<T>) -> Result<Self, CodecError> {
        let len = rows.len();
        let len_u32 = u32::try_from(len)
            .map_err(|_| malformed("ASM arena holds more rows than shadow tags support"))?;
        if len_u32 >= LOCAL_BIT {
            return Err(malformed(
                "ASM arena holds more rows than shadow tags support",
            ));
        }
        let tags = (0..len_u32).map(|i| LOCAL_BIT | i).collect();
        Ok(Self {
            tags,
            local: rows,
            evicted_count: 0,
        })
    }

    /// Logical number of rows in this arena.
    #[must_use]
    #[inline]
    pub fn len(&self) -> usize {
        self.tags.len()
    }

    /// Whether this arena holds zero logical rows.
    #[must_use]
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }

    /// Number of rows currently shared with `prior` instead of stored locally.
    #[must_use]
    #[inline]
    pub fn evicted_count(&self) -> usize {
        self.evicted_count
    }

    /// Borrow logical row `row`, reading from `prior` when evicted.
    #[must_use]
    #[inline]
    pub fn get<'a>(&'a self, row: usize, prior: &'a [T]) -> Option<&'a T> {
        let tag = *self.tags.get(row)?;
        if (tag & LOCAL_BIT) != 0 {
            self.local.get(index_from_u32(tag & !LOCAL_BIT))
        } else {
            prior.get(index_from_u32(tag))
        }
    }

    /// Materialize all evicted rows into local storage from `prior`.
    pub fn materialize(&mut self, prior: &[T])
    where
        T: Clone,
    {
        if self.evicted_count == 0 {
            return;
        }
        for tag in &mut self.tags {
            if (*tag & LOCAL_BIT) == 0 {
                if let Some(val) = prior.get(index_from_u32(*tag)) {
                    if let Ok(idx) = u32::try_from(self.local.len()) {
                        if idx < LOCAL_BIT {
                            self.local.push(val.clone());
                            *tag = LOCAL_BIT | idx;
                            self.evicted_count -= 1;
                        }
                    }
                }
            }
        }
    }

    /// Drain all logical rows into a dense `Vec<T>`, cloning evicted rows from `prior`.
    #[must_use]
    pub fn into_vec(mut self, prior: &[T]) -> Vec<T>
    where
        T: Clone,
    {
        if self.evicted_count == 0 && self.tags.len() == self.local.len() {
            let in_order =
                self.tags.iter().enumerate().all(|(i, &tag)| {
                    (tag & LOCAL_BIT) != 0 && index_from_u32(tag & !LOCAL_BIT) == i
                });
            if in_order {
                return self.local;
            }
        }
        let mut slots: Vec<Option<T>> = self.local.drain(..).map(Some).collect();
        let mut out = Vec::with_capacity(self.tags.len());
        for tag in self.tags {
            if (tag & LOCAL_BIT) != 0 {
                let idx = index_from_u32(tag & !LOCAL_BIT);
                if let Some(val) = slots.get_mut(idx).and_then(Option::take) {
                    out.push(val);
                }
            } else if let Some(val) = prior.get(index_from_u32(tag)) {
                out.push(val.clone());
            }
        }
        out
    }

    /// Copy the logical slice into a contiguous `Vec`, cloning evicted rows from `prior`.
    fn clone_into_vec(&self, prior: &[T]) -> Vec<T>
    where
        T: Clone,
    {
        let mut out = Vec::with_capacity(self.tags.len());
        for &tag in &self.tags {
            if let Some(item) = if (tag & LOCAL_BIT) != 0 {
                self.local.get(index_from_u32(tag & !LOCAL_BIT))
            } else {
                prior.get(index_from_u32(tag))
            } {
                out.push(item.clone());
            }
        }
        out
    }

    /// Evict unmutated kept rows after a full transfer into `prior`.
    pub fn evict_from_full(
        &mut self,
        kept_rows: &[u32],
        prior_slice: &[T],
        is_mutated: impl Fn(usize, &T) -> bool,
    ) {
        let mut had_dropped_local = false;
        for (kept_pos, &asm_row_u32) in kept_rows.iter().enumerate() {
            let asm_row = index_from_u32(asm_row_u32);
            let Some(tag_slot) = self.tags.get_mut(asm_row) else {
                continue;
            };
            let Some(prior_item) = prior_slice.get(kept_pos) else {
                continue;
            };
            if is_mutated(kept_pos, prior_item) {
                continue;
            }
            let Ok(pos_u32) = u32::try_from(kept_pos) else {
                continue;
            };
            if pos_u32 >= LOCAL_BIT {
                continue;
            }
            if (*tag_slot & LOCAL_BIT) != 0 {
                had_dropped_local = true;
                *tag_slot = pos_u32;
                self.evicted_count += 1;
            } else {
                *tag_slot = pos_u32;
            }
        }
        if had_dropped_local {
            self.compact_local();
        }
    }

    /// Update evicted row tags after a live delta transfer into the next `prior`.
    ///
    /// Any previously evicted row removed from `prior` (`there`/`removed`) that
    /// is still referenced by a clean unit in `self.tags` is moved back into
    /// `self.local` without cloning or re-decoding.
    pub fn update_from_live(
        &mut self,
        update: &LiveShadowUpdate<'_, T>,
        row_of: impl Fn(usize) -> usize,
        is_mutated: impl Fn(usize, &T) -> bool,
    ) where
        T: Clone,
    {
        let &LiveShadowUpdate {
            old_identity_prefix,
            kept_count,
            there,
            removed,
            prior_slice,
        } = update;
        if !removed.is_empty() && self.evicted_count > 0 {
            let mut removed_map = FastMap::default();
            removed_map.reserve(removed.len());
            for (&old_pos, val) in there.iter().zip(removed) {
                if let Ok(key) = u32::try_from(old_pos) {
                    removed_map.insert(key, val);
                }
            }
            for tag in &mut self.tags {
                if (*tag & LOCAL_BIT) == 0 {
                    if let Some(val) = removed_map.remove(tag) {
                        if let Ok(idx) = u32::try_from(self.local.len()) {
                            if idx < LOCAL_BIT {
                                self.local.push(val.clone());
                                *tag = LOCAL_BIT | idx;
                                self.evicted_count -= 1;
                            }
                        }
                        if removed_map.is_empty() {
                            break;
                        }
                    }
                }
            }
        }
        let mut had_dropped_local = false;
        for new_kept_pos in old_identity_prefix..kept_count {
            let asm_row = row_of(new_kept_pos);
            let Some(tag_slot) = self.tags.get_mut(asm_row) else {
                continue;
            };
            let Some(prior_item) = prior_slice.get(new_kept_pos) else {
                continue;
            };
            if is_mutated(new_kept_pos, prior_item) {
                continue;
            }
            let Ok(pos_u32) = u32::try_from(new_kept_pos) else {
                continue;
            };
            if pos_u32 >= LOCAL_BIT {
                continue;
            }
            if (*tag_slot & LOCAL_BIT) != 0 {
                had_dropped_local = true;
                *tag_slot = pos_u32;
                self.evicted_count += 1;
            } else {
                *tag_slot = pos_u32;
            }
        }
        if had_dropped_local {
            self.compact_local();
        }
    }

    /// Update evicted row tags after a full transfer into the next `prior`
    /// without materializing unchanged evicted rows.
    ///
    /// Any previously evicted row that is no longer kept (or became mutated) is
    /// cloned from `old_prior_slice` into `self.local`.
    pub fn update_from_full(
        &mut self,
        update: &FullShadowUpdate<'_, T>,
        is_mutated: impl Fn(usize, &T) -> bool,
    ) where
        T: Clone,
    {
        if self.evicted_count == 0 {
            self.evict_from_full(update.kept_rows, update.new_prior_slice, is_mutated);
            return;
        }
        let &FullShadowUpdate {
            kept_rows,
            old_prior_slice,
            new_prior_slice,
        } = update;
        let len = self.tags.len();
        let mut new_pos_by_row = Vec::new();
        new_pos_by_row.resize(len, u32::MAX);
        for (new_pos, &asm_row_u32) in kept_rows.iter().enumerate() {
            let asm_row = index_from_u32(asm_row_u32);
            if let Ok(pos_u32) = u32::try_from(new_pos) {
                if pos_u32 < LOCAL_BIT {
                    if let Some(slot) = new_pos_by_row.get_mut(asm_row) {
                        *slot = pos_u32;
                    }
                }
            }
        }
        let mut had_dropped_local = false;
        for (asm_row, tag_slot) in self.tags.iter_mut().enumerate() {
            let new_pos = new_pos_by_row[asm_row];
            let keep_evicted = new_pos != u32::MAX
                && new_prior_slice
                    .get(index_from_u32(new_pos))
                    .is_some_and(|item| !is_mutated(index_from_u32(new_pos), item));
            if keep_evicted {
                if (*tag_slot & LOCAL_BIT) != 0 {
                    had_dropped_local = true;
                    self.evicted_count += 1;
                }
                *tag_slot = new_pos;
            } else if (*tag_slot & LOCAL_BIT) == 0 {
                if let Some(val) = old_prior_slice.get(index_from_u32(*tag_slot)) {
                    if let Ok(idx) = u32::try_from(self.local.len()) {
                        if idx < LOCAL_BIT {
                            self.local.push(val.clone());
                            *tag_slot = LOCAL_BIT | idx;
                            self.evicted_count -= 1;
                        }
                    }
                }
            }
        }
        if had_dropped_local {
            self.compact_local();
        }
    }

    fn compact_local(&mut self) {
        if self.local.is_empty() {
            return;
        }
        let old_len = self.local.len();
        let mut keep = Vec::new();
        keep.resize(old_len, false);
        let mut kept_count = 0_usize;
        for &tag in &self.tags {
            if (tag & LOCAL_BIT) != 0 {
                let old_idx = index_from_u32(tag & !LOCAL_BIT);
                if let Some(flag) = keep.get_mut(old_idx) {
                    if !*flag {
                        *flag = true;
                        kept_count += 1;
                    }
                }
            }
        }
        if kept_count == old_len {
            return;
        }
        if kept_count == 0 {
            self.local.clear();
            self.local.shrink_to_fit();
            return;
        }
        let mut remap = Vec::new();
        remap.resize(old_len, u32::MAX);
        let mut write_idx = 0_u32;
        for (old_idx, &is_kept) in keep.iter().enumerate() {
            if is_kept {
                remap[old_idx] = write_idx;
                write_idx += 1;
            }
        }
        let mut read_idx = 0_usize;
        self.local.retain(|_| {
            let is_kept = keep[read_idx];
            read_idx += 1;
            is_kept
        });
        if self.local.is_empty() || self.local.capacity() > self.local.len() * 2 + 64 {
            self.local.shrink_to_fit();
        }
        for tag in &mut self.tags {
            if (*tag & LOCAL_BIT) != 0 {
                let old_idx = index_from_u32(*tag & !LOCAL_BIT);
                *tag = LOCAL_BIT | remap[old_idx];
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    fn clone_arena(&self) -> Self
    where
        T: Clone,
    {
        Self {
            tags: self.tags.clone(),
            local: self.local.clone(),
            evicted_count: self.evicted_count,
        }
    }
}

/// Shadow storage for the heavy topology/geometry arenas shared with the
/// caller's prior [`Topology`].
#[derive(Default, Debug)]
pub struct ShadowGraph {
    /// Regions.
    pub regions: ShadowArena<cadmpeg_ir::topology::Region>,
    /// Shells.
    pub shells: ShadowArena<cadmpeg_ir::topology::Shell>,
    /// Faces.
    pub faces: ShadowArena<cadmpeg_ir::topology::Face>,
    /// Loops.
    pub loops: ShadowArena<cadmpeg_ir::topology::Loop>,
    /// Coedges.
    pub coedges: ShadowArena<cadmpeg_ir::topology::Coedge>,
    /// Edges.
    pub edges: ShadowArena<cadmpeg_ir::topology::Edge>,
    /// Vertices.
    pub vertices: ShadowArena<cadmpeg_ir::topology::Vertex>,
    /// Points.
    pub points: ShadowArena<cadmpeg_ir::topology::Point>,
    /// Surfaces.
    pub surfaces: ShadowArena<cadmpeg_ir::geometry::Surface>,
    /// Curves.
    pub curves: ShadowArena<cadmpeg_ir::geometry::Curve>,
    /// Pcurves.
    pub pcurves: ShadowArena<cadmpeg_ir::geometry::pcurve::Pcurve>,
}

impl ShadowGraph {
    /// Whether any arena currently shares evicted rows with `prior`.
    #[must_use]
    pub fn has_evicted(&self) -> bool {
        self.regions.evicted_count > 0
            || self.shells.evicted_count > 0
            || self.faces.evicted_count > 0
            || self.loops.evicted_count > 0
            || self.coedges.evicted_count > 0
            || self.edges.evicted_count > 0
            || self.vertices.evicted_count > 0
            || self.points.evicted_count > 0
            || self.surfaces.evicted_count > 0
            || self.curves.evicted_count > 0
            || self.pcurves.evicted_count > 0
    }

    /// Materialize all evicted rows from `prior` into local storage.
    pub fn materialize(&mut self, prior: &Topology) {
        self.regions.materialize(&prior.regions);
        self.shells.materialize(&prior.shells);
        self.faces.materialize(&prior.faces);
        self.loops.materialize(&prior.loops);
        self.coedges.materialize(&prior.coedges);
        self.edges.materialize(&prior.edges);
        self.vertices.materialize(&prior.vertices);
        self.points.materialize(&prior.points);
        self.surfaces.materialize(&prior.surfaces);
        self.curves.materialize(&prior.curves);
        self.pcurves.materialize(&prior.pcurves);
    }

    /// Fill only the 5 topology arenas needed by `sketch_region_bodies`
    /// (`regions`, `shells`, `faces`, `loops`, `coedges`) without cloning
    /// geometry arenas.
    pub fn fill_region_topology(&self, prior: &Topology, dst: &mut AsmBrep) {
        dst.regions = self.regions.clone_into_vec(&prior.regions);
        dst.shells = self.shells.clone_into_vec(&prior.shells);
        dst.faces = self.faces.clone_into_vec(&prior.faces);
        dst.loops = self.loops.clone_into_vec(&prior.loops);
        dst.coedges = self.coedges.clone_into_vec(&prior.coedges);
    }

    /// Restore all 11 heavy arenas into `graph`, cloning any evicted rows from `prior`.
    pub fn restore_into(self, graph: &mut AsmBrep, prior: &Topology) {
        graph.regions = self.regions.into_vec(&prior.regions);
        graph.shells = self.shells.into_vec(&prior.shells);
        graph.faces = self.faces.into_vec(&prior.faces);
        graph.loops = self.loops.into_vec(&prior.loops);
        graph.coedges = self.coedges.into_vec(&prior.coedges);
        graph.edges = self.edges.into_vec(&prior.edges);
        graph.vertices = self.vertices.into_vec(&prior.vertices);
        graph.points = self.points.into_vec(&prior.points);
        graph.surfaces = self.surfaces.into_vec(&prior.surfaces);
        graph.curves = self.curves.into_vec(&prior.curves);
        graph.pcurves = self.pcurves.into_vec(&prior.pcurves);
    }

    #[cfg(any(test, feature = "test-support"))]
    fn clone_shadow(&self) -> Self {
        Self {
            regions: self.regions.clone_arena(),
            shells: self.shells.clone_arena(),
            faces: self.faces.clone_arena(),
            loops: self.loops.clone_arena(),
            coedges: self.coedges.clone_arena(),
            edges: self.edges.clone_arena(),
            vertices: self.vertices.clone_arena(),
            points: self.points.clone_arena(),
            surfaces: self.surfaces.clone_arena(),
            curves: self.curves.clone_arena(),
            pcurves: self.pcurves.clone_arena(),
        }
    }
}

/// Decoded graph with heavy arenas stored in [`ShadowGraph`] so unchanged kept
/// rows are shared with the caller's prior [`Topology`] instead of duplicated.
pub struct DirtyDecoded {
    /// The graph with the 11 shadowed arenas left empty.
    pub graph: AsmBrep,
    /// Sparse local rows + prior references for the 11 shadowed arenas.
    pub shadow: ShadowGraph,
    /// Where each row of the logical graph comes from.
    pub origins: Origins,
}

struct ShadowTailSpliced {
    segments: Vec<TailSegment>,
    new_runs: Vec<NewRun>,
    stale_tags: Vec<u32>,
    stale_origins: Vec<u32>,
    stale_runs: Vec<Run>,
}

fn splice_shadow_tail<T>(
    out_tags: &mut Vec<u32>,
    out_runs: &mut Vec<Run>,
    out_local: &mut Vec<T>,
    (tail_last_tags, tail_last_runs): (Vec<u32>, Vec<Run>),
    prefix_len: usize,
    is_clean: impl Fn(usize) -> bool,
    decoded: Vec<(usize, Vec<T>, Vec<Run>)>,
) -> Result<ShadowTailSpliced, CodecError> {
    let mut counts = [0_usize; 2];
    let mut run_counts = [0_usize; 2];
    for run in &tail_last_runs {
        let part = usize::from(!is_clean(index_from_u32(run.unit)));
        counts[part] += index_from_u32(run.len);
        run_counts[part] += 1;
    }
    if counts[0] + counts[1] != tail_last_tags.len() {
        return Err(order_error());
    }
    let too_long = || malformed("an ASM graph holds more rows than its origins count");
    let tail_total_u32 = u32::try_from(tail_last_tags.len()).map_err(|_| too_long())?;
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
        out_tags.extend(tail_last_tags);
        out_runs.extend(tail_last_runs);
        let segments = if tail_total_u32 == 0 {
            Vec::new()
        } else {
            vec![TailSegment::Copy {
                old_start: prefix_u32,
                len: tail_total_u32,
            }]
        };
        return Ok(ShadowTailSpliced {
            segments,
            new_runs: Vec::new(),
            stale_tags: Vec::new(),
            stale_origins: Vec::new(),
            stale_runs: Vec::new(),
        });
    }
    if pending_cap == 0 && counts[0] == 0 {
        let mut stale_origins = Vec::with_capacity(tail_last_tags.len());
        stale_origins.extend(prefix_u32..prefix_u32 + tail_total_u32);
        return Ok(ShadowTailSpliced {
            segments: Vec::new(),
            new_runs: Vec::new(),
            stale_tags: tail_last_tags,
            stale_origins,
            stale_runs: tail_last_runs,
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

    let push_new = |out_tags: &mut Vec<u32>,
                    out_local: &mut Vec<T>,
                    iter: &mut std::vec::IntoIter<T>,
                    len: usize|
     -> Result<(), CodecError> {
        out_local.reserve(len);
        for item in iter.take(len) {
            let idx = u32::try_from(out_local.len())
                .ok()
                .filter(|&i| i < LOCAL_BIT)
                .ok_or_else(too_long)?;
            out_local.push(item);
            out_tags.push(LOCAL_BIT | idx);
        }
        Ok(())
    };

    let mut next_start = u32::try_from(out_tags.len()).map_err(|_| too_long())?;

    if counts[0] == 0 {
        out_tags.reserve(decoded_total_rows);
        out_runs.reserve(pending.len());
        let mut row_origins = Vec::with_capacity(decoded_total_rows);
        let mut new_runs = Vec::with_capacity(pending.len());
        for (key, source, unit, len_u32) in pending {
            let len = index_from_u32(len_u32);
            if sources[source].len() < len {
                return Err(order_error());
            }
            let row_start = out_tags.len();
            let seg_off = row_origins.len();
            push_new(out_tags, out_local, &mut sources[source], len)?;
            row_origins.resize(row_origins.len() + len, NEW);
            let run = Run {
                key,
                unit,
                len: len_u32,
                start: next_start,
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
        let mut stale_origins = Vec::with_capacity(tail_last_tags.len());
        stale_origins.extend(prefix_u32..prefix_u32 + tail_total_u32);
        return Ok(ShadowTailSpliced {
            segments,
            new_runs,
            stale_tags: tail_last_tags,
            stale_origins,
            stale_runs: tail_last_runs,
        });
    }

    out_tags.reserve(counts[0] + decoded_total_rows);
    out_runs.reserve(run_counts[0] + pending.len());
    let mut segments = Vec::new();
    let mut new_runs = Vec::with_capacity(pending.len());
    let mut stale_tags = Vec::with_capacity(counts[1]);
    let mut stale_origins = Vec::with_capacity(counts[1]);
    let mut stale_runs = Vec::with_capacity(run_counts[1]);

    let mut clean_span: Option<(u32, u32)> = None;
    let mut dirty_rows: Vec<u32> = Vec::new();
    let mut last_tags_iter = tail_last_tags.into_iter();
    let mut pending_iter = pending.into_iter().peekable();
    let mut position = prefix_len;

    let flush_clean = |clean_span: &mut Option<(u32, u32)>,
                       last_tags_iter: &mut std::vec::IntoIter<u32>,
                       out_tags: &mut Vec<u32>,
                       segments: &mut Vec<TailSegment>| {
        if let Some((old_start, len_u32)) = clean_span.take() {
            let len = index_from_u32(len_u32);
            out_tags.extend(last_tags_iter.by_ref().take(len));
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
                &mut last_tags_iter,
                out_tags,
                &mut segments,
            );
            stale_tags.extend(last_tags_iter.by_ref().take(len));
            stale_origins.extend(start..end);
            stale_runs.push(run);
            continue;
        }
        if pending_iter.peek().is_some_and(|next| next.0 < run.key) {
            flush_clean(
                &mut clean_span,
                &mut last_tags_iter,
                out_tags,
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
                let row_start = out_tags.len();
                let seg_off = dirty_rows.len();
                push_new(out_tags, out_local, &mut sources[source], p_len)?;
                dirty_rows.resize(dirty_rows.len() + p_len, NEW);
                let new_run = Run {
                    key,
                    unit,
                    len: len_u32,
                    start: next_start,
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
                    &mut last_tags_iter,
                    out_tags,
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
        &mut last_tags_iter,
        out_tags,
        &mut segments,
    );
    if pending_iter.peek().is_some() {
        let seg_idx = segments.len();
        for (key, source, unit, len_u32) in pending_iter {
            let p_len = index_from_u32(len_u32);
            if sources[source].len() < p_len {
                return Err(order_error());
            }
            let row_start = out_tags.len();
            let seg_off = dirty_rows.len();
            push_new(out_tags, out_local, &mut sources[source], p_len)?;
            dirty_rows.resize(dirty_rows.len() + p_len, NEW);
            let new_run = Run {
                key,
                unit,
                len: len_u32,
                start: next_start,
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
    }
    flush_dirty(&mut dirty_rows, &mut segments);

    Ok(ShadowTailSpliced {
        segments,
        new_runs,
        stale_tags,
        stale_origins,
        stale_runs,
    })
}

/// Inputs to [`ShadowArena::update_from_full`].
pub struct FullShadowUpdate<'a, T> {
    /// ASM row index for each kept position in the new state.
    pub kept_rows: &'a [u32],
    /// Previous kept slice that existing evicted tags reference.
    pub old_prior_slice: &'a [T],
    /// New kept slice held in the committed `prior`.
    pub new_prior_slice: &'a [T],
}

/// Inputs to [`ShadowArena::update_from_live`].
pub struct LiveShadowUpdate<'a, T> {
    /// Leading kept positions unchanged since the previous state.
    pub old_identity_prefix: usize,
    /// Total kept positions in the new state.
    pub kept_count: usize,
    /// Old kept positions removed from `prior`.
    pub there: &'a [usize],
    /// Values removed from `prior` matching `there`.
    pub removed: &'a [T],
    /// New kept slice held in `prior`.
    pub prior_slice: &'a [T],
}

struct ShadowStale<'a> {
    tags: &'a [u32],
    origins: &'a [u32],
    runs: &'a [Run],
}

fn reclaim_shadow_segments<T>(
    (local, prior): (&[T], &[T]),
    tags: &[u32],
    segments: &mut [TailSegment],
    new_runs: &[NewRun],
    stale: &ShadowStale<'_>,
    stale_reclaimed: &mut [bool],
    mut same: impl FnMut(&T, &T) -> bool,
) {
    let &ShadowStale {
        tags: stale_tags,
        origins: stale_origins,
        runs: stale_runs,
    } = stale;
    if stale_runs.is_empty() || new_runs.is_empty() {
        return;
    }
    let mut stale_run_iter = stale_runs.iter().peekable();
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
        let (Some(cur_tags), Some(origins), Some(old_tags), Some(old_origs), Some(rec_flags)) = (
            tags.get(new.row_start..new.row_start + run_len),
            seg_origins.get_mut(new.seg_off..new.seg_off + run_len),
            stale_tags.get(old_range.clone()),
            stale_origins.get(old_range.clone()),
            stale_reclaimed.get_mut(old_range),
        ) else {
            continue;
        };
        for ((((cur_tag, origin), old_tag), old_origin), flag) in cur_tags
            .iter()
            .zip(origins)
            .zip(old_tags)
            .zip(old_origs)
            .zip(rec_flags)
        {
            if *origin != NEW {
                continue;
            }
            let Some(row) = ((*cur_tag & LOCAL_BIT) != 0)
                .then(|| local.get(index_from_u32(*cur_tag & !LOCAL_BIT)))
                .flatten()
            else {
                continue;
            };
            let old_row = if (*old_tag & LOCAL_BIT) != 0 {
                local.get(index_from_u32(*old_tag & !LOCAL_BIT))
            } else {
                prior.get(index_from_u32(*old_tag))
            };
            if let Some(old_row) = old_row {
                if same(row, old_row) {
                    *origin = *old_origin;
                    *flag = true;
                }
            }
        }
    }
}

fn try_shrink_clean_shadow_tail(
    out_tags: &mut Vec<u32>,
    out_runs: &mut Vec<Run>,
    prefix_len: usize,
    first_dirty_run: usize,
    is_clean: impl Fn(usize) -> bool,
) -> Result<Option<(ShrunkTail, usize, bool)>, CodecError> {
    let tail_total = out_tags.len() - prefix_len;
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
        return Ok(Some((
            ShrunkTail {
                segments,
                removed: Vec::new(),
            },
            0,
            false,
        )));
    }
    if clean_total == 0 {
        let start_u32 = u32::try_from(prefix_len).map_err(|_| too_long())?;
        let end_u32 = u32::try_from(out_tags.len()).map_err(|_| too_long())?;
        let mut evicted_removed = 0_usize;
        let mut dropped_local = false;
        for &tag in &out_tags[prefix_len..] {
            if (tag & LOCAL_BIT) != 0 {
                dropped_local = true;
            } else {
                evicted_removed += 1;
            }
        }
        out_tags.truncate(prefix_len);
        out_runs.truncate(first_dirty_run);
        return Ok(Some((
            ShrunkTail {
                segments: Vec::new(),
                removed: (start_u32..end_u32).collect(),
            },
            evicted_removed,
            dropped_local,
        )));
    }

    let mut removed = Vec::with_capacity(broken_total);
    let mut evicted_removed = 0_usize;
    let mut dropped_local = false;
    let mut shifted = 0_usize;
    for (s, e) in broken_ranges {
        let s_u32 = u32::try_from(s).map_err(|_| too_long())?;
        let e_u32 = u32::try_from(e).map_err(|_| too_long())?;
        removed.extend(s_u32..e_u32);
        for tag in out_tags.drain(s - shifted..e - shifted) {
            if (tag & LOCAL_BIT) != 0 {
                dropped_local = true;
            } else {
                evicted_removed += 1;
            }
        }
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
    Ok(Some((
        ShrunkTail { segments, removed },
        evicted_removed,
        dropped_local,
    )))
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

    /// Whether the retained graph currently shares evicted rows with a prior
    /// [`Topology`].
    #[must_use]
    pub fn has_evicted(&self) -> bool {
        self.shadow.as_ref().is_some_and(ShadowGraph::has_evicted)
    }

    /// Takes back the graph that the last decode gave, unchanged, so that
    /// the next table may take its rows.
    pub fn keep(&mut self, graph: AsmBrep) {
        self.graph = Some(graph);
        self.shadow = None;
        self.shadow_prior_seq = None;
    }

    /// Takes back the graph and its [`ShadowGraph`] so unchanged kept rows
    /// remain shared with the caller's prior [`Topology`] at `prior_seq`.
    pub fn keep_shadow(&mut self, graph: AsmBrep, shadow: ShadowGraph, prior_seq: u64) {
        self.graph = Some(graph);
        self.shadow_prior_seq = shadow.has_evicted().then_some(prior_seq);
        self.shadow = Some(shadow);
    }

    /// The graph of `records`, a record table of `source` in slot order, as
    /// [`super::decode_with_carriers`] decodes it, with the row of the last
    /// graph that each row is. Each unit that the last table held as it is
    /// keeps its rows where `ctx` accepts the resource operations of its
    /// decode; each other unit decodes alone. An error leaves no units, and
    /// the caller decodes the table whole.
    ///
    /// # Errors
    ///
    /// The error of the decode of a unit, a refusal, or a graph whose rows
    /// do not keep the order of their decode.
    pub fn decode(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        source: Source<'_, '_>,
    ) -> Result<Decoded, CodecError> {
        self.decode_delta(ctx, records, TableDelta::Full, source)
    }

    /// Like [`Self::decode`], using `delta` when the caller supplies the exact
    /// sorted slots that changed since the last decoded table.
    ///
    /// # Errors
    ///
    /// The error of the decode of a unit, a refusal, or a graph whose rows
    /// do not keep the order of their decode.
    pub fn decode_delta(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        delta: TableDelta<'_>,
        source: Source<'_, '_>,
    ) -> Result<Decoded, CodecError> {
        let max_workers = (cadmpeg_core::parallelism() / 2).max(1);
        self.decode_delta_with_workers(ctx, records, delta, source, max_workers)
    }

    /// Like [`Self::decode_delta`], capping nested unit fan-out to
    /// `max_workers` and the worker pool's currently available helpers.
    ///
    /// # Errors
    ///
    /// The error of the decode of a unit, a refusal, or a graph whose rows
    /// do not keep the order of their decode.
    pub fn decode_delta_with_workers(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        delta: TableDelta<'_>,
        source: Source<'_, '_>,
        max_workers: usize,
    ) -> Result<Decoded, CodecError> {
        self.decode_delta_scoped_with_workers(
            ctx,
            records,
            delta,
            source,
            IdentityScope::default(),
            max_workers,
        )
    }

    /// Like [`Self::decode_delta_with_workers`], minting qualified and
    /// prefixed identities directly when each unit is decoded.
    ///
    /// # Errors
    ///
    /// The error of the decode of a unit, a refusal, or a graph whose rows
    /// do not keep the order of their decode.
    pub fn decode_delta_scoped_with_workers(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        delta: TableDelta<'_>,
        source: Source<'_, '_>,
        scope: IdentityScope<'_>,
        max_workers: usize,
    ) -> Result<Decoded, CodecError> {
        let scope_changed = !scope.matches(&self.active_scope);
        if scope_changed || self.has_evicted() {
            *self = Self::default();
            self.active_scope = scope.to_owned_pair();
        }
        let last = self.graph.take();
        let decoded = match last {
            Some(last) => self.decode_from(
                ctx,
                (records, delta),
                Some(last),
                source,
                scope,
                max_workers,
            ),
            None => {
                *self = Self::default();
                self.active_scope = scope.to_owned_pair();
                self.decode_from(
                    ctx,
                    (records, TableDelta::Full),
                    None,
                    source,
                    scope,
                    max_workers,
                )
            }
        };
        if decoded.is_err() || ctx.resource_refusal().is_some() {
            *self = Self::default();
        }
        decoded
    }

    /// Like [`Self::decode_delta_scoped_with_workers`], keeping the 11 heavy
    /// topology/geometry arenas in a [`ShadowGraph`] so unchanged kept rows are
    /// shared with `prior` instead of duplicated inside [`StreamUnits`].
    ///
    /// # Errors
    ///
    /// The error of the decode of a unit, a refusal, or a graph whose rows
    /// do not keep the order of their decode.
    pub fn decode_delta_shadow_with_workers(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        delta: TableDelta<'_>,
        source: Source<'_, '_>,
        (scope, prior): (IdentityScope<'_>, Option<(u64, &Topology)>),
        max_workers: usize,
    ) -> Result<DirtyDecoded, CodecError> {
        let scope_changed = !scope.matches(&self.active_scope);
        let prior_mismatch = self.has_evicted()
            && match (self.shadow_prior_seq, prior) {
                (Some(expected), Some((actual, _))) => expected != actual,
                _ => true,
            };
        if scope_changed || prior_mismatch {
            *self = Self::default();
            self.active_scope = scope.to_owned_pair();
        }
        let prior_topo = prior.map(|(_, topo)| topo);
        let last = self.graph.take();
        let last_shadow = self.shadow.take();
        self.shadow_prior_seq = None;
        let decoded = match last {
            Some(last) => self.decode_shadow_from(
                ctx,
                (records, delta),
                Some((last, last_shadow)),
                source,
                (scope, prior_topo),
                max_workers,
            ),
            None => {
                *self = Self::default();
                self.active_scope = scope.to_owned_pair();
                self.decode_shadow_from(
                    ctx,
                    (records, TableDelta::Full),
                    None,
                    source,
                    (scope, prior_topo),
                    max_workers,
                )
            }
        };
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

    fn decode_from(
        &mut self,
        ctx: &DecodeContext<'_>,
        (records, delta): (&[impl AsRef<Record> + Sync], TableDelta<'_>),
        last: Option<AsmBrep>,
        source: Source<'_, '_>,
        scope: IdentityScope<'_>,
        max_workers: usize,
    ) -> Result<Decoded, CodecError> {
        let dirty = self.decode_shadow_inner(
            ctx,
            (records, delta),
            last.map(|g| (g, None)),
            source,
            (scope, None, false),
            max_workers,
        )?;
        Ok(Decoded {
            graph: dirty.graph,
            origins: dirty.origins,
        })
    }

    fn decode_shadow_from(
        &mut self,
        ctx: &DecodeContext<'_>,
        (records, delta): (&[impl AsRef<Record> + Sync], TableDelta<'_>),
        last: Option<(AsmBrep, Option<ShadowGraph>)>,
        source: Source<'_, '_>,
        (scope, prior): (IdentityScope<'_>, Option<&Topology>),
        max_workers: usize,
    ) -> Result<DirtyDecoded, CodecError> {
        self.decode_shadow_inner(
            ctx,
            (records, delta),
            last,
            source,
            (scope, prior, true),
            max_workers,
        )
    }

    fn decode_shadow_inner(
        &mut self,
        ctx: &DecodeContext<'_>,
        (records, delta): (&[impl AsRef<Record> + Sync], TableDelta<'_>),
        last: Option<(AsmBrep, Option<ShadowGraph>)>,
        source: Source<'_, '_>,
        (scope, prior, shadow_mode): (IdentityScope<'_>, Option<&Topology>, bool),
        max_workers: usize,
    ) -> Result<DirtyDecoded, CodecError> {
        let had_last = last.is_some();
        let (mut last, last_shadow) = match last {
            Some((g, s)) => (g, s),
            None => (AsmBrep::default(), None),
        };
        let mut last_shadow = if shadow_mode {
            match last_shadow {
                Some(s) => s,
                None => ShadowGraph {
                    regions: ShadowArena::from_vec(std::mem::take(&mut last.regions))?,
                    shells: ShadowArena::from_vec(std::mem::take(&mut last.shells))?,
                    faces: ShadowArena::from_vec(std::mem::take(&mut last.faces))?,
                    loops: ShadowArena::from_vec(std::mem::take(&mut last.loops))?,
                    coedges: ShadowArena::from_vec(std::mem::take(&mut last.coedges))?,
                    edges: ShadowArena::from_vec(std::mem::take(&mut last.edges))?,
                    vertices: ShadowArena::from_vec(std::mem::take(&mut last.vertices))?,
                    points: ShadowArena::from_vec(std::mem::take(&mut last.points))?,
                    surfaces: ShadowArena::from_vec(std::mem::take(&mut last.surfaces))?,
                    curves: ShadowArena::from_vec(std::mem::take(&mut last.curves))?,
                    pcurves: ShadowArena::from_vec(std::mem::take(&mut last.pcurves))?,
                },
            }
        } else {
            ShadowGraph::default()
        };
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

        for &label in &broken_units {
            if let Some(unit) = &self.units[label] {
                if let Some((amounts, peak)) = unit.trace.additive_charges() {
                    self.clean_trace_totals.remove(amounts, peak);
                } else {
                    self.complex_units.remove(&label);
                }
                self.clean_stats.remove(&unit.stats);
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

        let is_full_dirty = dirty_positions.len() == records.len();
        if !is_full_dirty {
            self.dirty_epoch = match self.dirty_epoch.checked_add(1) {
                Some(next) => next,
                None => {
                    self.dirty_local.fill((0, 0));
                    1
                }
            };
            if self.dirty_local.len() < records.len() {
                self.dirty_local.resize(records.len(), (0, 0));
            }
            for (local_at, &at) in dirty_positions.iter().enumerate() {
                let local_u32 = u32::try_from(local_at)
                    .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
                self.dirty_local[at] = (self.dirty_epoch, local_u32);
            }
        }
        let dirty_epoch = self.dirty_epoch;
        let dirty_local = &self.dirty_local;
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
                    Some(target_pos)
                } else {
                    let (stamp, idx) = dirty_local[target_pos];
                    (stamp == dirty_epoch).then(|| index_from_u32(idx))
                };
                let Some(local_target) = local_target else {
                    return Err(malformed("an ASM record refers into a unit it is not in"));
                };
                disjoint_set::union_to_least(&mut parent, local_at, local_target);
            }
        }
        let dangling = dangling
            .into_iter()
            .map(|local_at| disjoint_set::root(&mut parent, local_at))
            .collect::<FastSet<_>>();
        let mut root_pairs = Vec::with_capacity(dirty_positions.len());
        for (local_at, &at) in dirty_positions.iter().enumerate() {
            root_pairs.push((disjoint_set::root(&mut parent, local_at), at));
        }
        root_pairs.sort_unstable_by_key(|&(root, at)| (root, at));
        let mut members: Vec<(usize, Vec<usize>)> = Vec::new();
        let mut pair_idx = 0_usize;
        while pair_idx < root_pairs.len() {
            let root = root_pairs[pair_idx].0;
            let start = pair_idx;
            while pair_idx < root_pairs.len() && root_pairs[pair_idx].0 == root {
                pair_idx += 1;
            }
            let mut group = Vec::with_capacity(pair_idx - start);
            for &(_, at) in &root_pairs[start..pair_idx] {
                group.push(at);
            }
            members.push((root, group));
        }

        let mut next_label = self.units.len();
        let mut fresh = std::mem::take(&mut self.free);
        let mut decoded = Vec::with_capacity(members.len());
        let mut units = Vec::with_capacity(members.len());
        let table = source.carriers.table();
        let decode = |local: &DecodeContext<'_>,
                      positions: &[usize],
                      carriers: &super::carriers::StreamCarriers<'_>| {
            let rows = positions
                .iter()
                .map(|&at| records[at].as_ref())
                .collect::<Vec<_>>();
            local.record_trace(|| {
                let mut unit_graph = crate::ids::with_brep_namespace(scope.namespace, || {
                    super::decode_graph(
                        local,
                        &rows,
                        (source.header, table),
                        (source.stream, scope.namespace),
                        source.format,
                        Purpose::Unit(source.bytes),
                        Some(carriers),
                    )
                })?;
                if !scope.prefix.is_empty() {
                    prefix_unit_graph(local, &mut unit_graph, source.format, scope.prefix)?;
                }
                Ok::<_, CodecError>(unit_graph)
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
            let chunks = members
                .chunks(members.len().div_ceil(2 * workers))
                .collect::<Vec<_>>();
            for fork in ctx.fork_each(workers, &chunks, |local, chunk| {
                let carriers = super::carriers::StreamCarriers::reach_only(table);
                chunk
                    .iter()
                    .map(|(_, positions)| {
                        let (graph, trace) = decode(local, positions, &carriers);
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
                None => decode(ctx, &positions, source.carriers),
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
                },
            ));
            decoded.push((label, graph, order.runs));
        }
        for (_, unit, order) in &decoded {
            let lens = lens(unit);
            for (arena_idx, (&len, runs)) in lens.iter().zip(order.iter()).enumerate() {
                if len > 0 && runs.is_empty() {
                    dirty_arenas_mask |= 1_u64 << arena_idx;
                    first_dirty_key[arena_idx] = 0;
                }
            }
        }

        let mut graph = AsmBrep::default();
        let mut out_shadow = ShadowGraph::default();
        let mut origins = Origins::default();
        let mut runs: [Vec<Run>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut stale = AsmBrep::default();
        let mut stale_origins: [Vec<u32>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut stale_runs: [Vec<Run>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut stale_shadow_tags: [Vec<u32>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut tail_segments_arr: [Vec<TailSegment>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut new_runs_arr: [Vec<NewRun>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut direct_removed_arr: [Option<Vec<u32>>; ARENAS] = std::array::from_fn(|_| None);
        let mut shadow_dropped_local = [false; ARENAS];
        let mut prefix_lens = [0_usize; ARENAS];

        let too_long = || malformed("an ASM graph holds more rows than its origins count");
        let epoch = self.epoch;
        let broken_marks = &self.broken_marks;
        let is_clean = |unit_label: usize| -> bool {
            broken_marks
                .get(unit_label)
                .is_none_or(|&mark| mark != epoch)
        };

        let mut arena = 0_usize;
        macro_rules! merge_shadow_arena {
            ($name:ident) => {
                let bit = 1_u64 << arena;
                if (dirty_arenas_mask & bit) == 0 {
                    out_shadow.$name = std::mem::take(&mut last_shadow.$name);
                    runs[arena] = std::mem::take(&mut self.runs[arena]);
                    let len_u32 = u32::try_from(out_shadow.$name.len()).map_err(|_| too_long())?;
                    origins.$name = ArenaOrigins::Identity(len_u32);
                } else {
                    let mut out_s = std::mem::take(&mut last_shadow.$name);
                    let mut out_runs = std::mem::take(&mut self.runs[arena]);
                    let old_len = out_s.tags.len();
                    let first_dirty_run =
                        out_runs.partition_point(|r| r.key < first_dirty_key[arena]);
                    let prefix_len = match out_runs.get(first_dirty_run) {
                        Some(run) => index_from_u32(run.start),
                        None => old_len,
                    };
                    prefix_lens[arena] = prefix_len;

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

                    let handled_shrink = if had_last && parts.is_empty() {
                        try_shrink_clean_shadow_tail(
                            &mut out_s.tags,
                            &mut out_runs,
                            prefix_len,
                            first_dirty_run,
                            is_clean,
                        )?
                    } else {
                        None
                    };
                    if let Some((shrunk, evicted_removed, dropped_local)) = handled_shrink {
                        out_s.evicted_count = out_s
                            .evicted_count
                            .checked_sub(evicted_removed)
                            .ok_or_else(too_long)?;
                        if dropped_local {
                            out_s.compact_local();
                        }
                        out_shadow.$name = out_s;
                        runs[arena] = out_runs;
                        tail_segments_arr[arena] = shrunk.segments;
                        direct_removed_arr[arena] = Some(shrunk.removed);
                    } else {
                        let tail_last_tags = out_s.tags.split_off(prefix_len);
                        let tail_last_runs = out_runs.split_off(first_dirty_run);
                        let spliced = splice_shadow_tail(
                            &mut out_s.tags,
                            &mut out_runs,
                            &mut out_s.local,
                            (tail_last_tags, tail_last_runs),
                            prefix_len,
                            is_clean,
                            parts,
                        )?;
                        let mut evicted_removed = 0_usize;
                        for &tag in &spliced.stale_tags {
                            if (tag & LOCAL_BIT) != 0 {
                                shadow_dropped_local[arena] = true;
                            } else {
                                evicted_removed += 1;
                            }
                        }
                        out_s.evicted_count = out_s
                            .evicted_count
                            .checked_sub(evicted_removed)
                            .ok_or_else(too_long)?;
                        out_shadow.$name = out_s;
                        runs[arena] = out_runs;
                        tail_segments_arr[arena] = spliced.segments;
                        new_runs_arr[arena] = spliced.new_runs;
                        stale_shadow_tags[arena] = spliced.stale_tags;
                        stale_origins[arena] = spliced.stale_origins;
                        stale_runs[arena] = spliced.stale_runs;
                    }
                }
            };
        }
        macro_rules! merge_plain_arena {
            ($name:ident) => {
                let bit = 1_u64 << arena;
                if (dirty_arenas_mask & bit) == 0 {
                    graph.$name = std::mem::take(&mut last.$name);
                    runs[arena] = std::mem::take(&mut self.runs[arena]);
                    let len_u32 = u32::try_from(graph.$name.len()).map_err(|_| too_long())?;
                    origins.$name = ArenaOrigins::Identity(len_u32);
                } else {
                    let mut out_rows = std::mem::take(&mut last.$name);
                    let mut out_runs = std::mem::take(&mut self.runs[arena]);
                    let old_len = out_rows.len();
                    let first_dirty_run =
                        out_runs.partition_point(|r| r.key < first_dirty_key[arena]);
                    let prefix_len = match out_runs.get(first_dirty_run) {
                        Some(run) => index_from_u32(run.start),
                        None => old_len,
                    };
                    prefix_lens[arena] = prefix_len;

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

                    let handled_shrink = if had_last && parts.is_empty() {
                        try_shrink_clean_tail(
                            &mut out_rows,
                            &mut out_runs,
                            prefix_len,
                            first_dirty_run,
                            is_clean,
                        )?
                    } else {
                        None
                    };
                    if let Some(shrunk) = handled_shrink {
                        graph.$name = out_rows;
                        runs[arena] = out_runs;
                        tail_segments_arr[arena] = shrunk.segments;
                        direct_removed_arr[arena] = Some(shrunk.removed);
                    } else {
                        let tail_last_rows = out_rows.split_off(prefix_len);
                        let tail_last_runs = out_runs.split_off(first_dirty_run);
                        let spliced = prune_and_merge_tail(
                            &mut out_rows,
                            &mut out_runs,
                            tail_last_rows,
                            tail_last_runs,
                            prefix_len,
                            is_clean,
                            parts,
                        )?;
                        graph.$name = out_rows;
                        runs[arena] = out_runs;
                        tail_segments_arr[arena] = spliced.segments;
                        new_runs_arr[arena] = spliced.new_runs;
                        stale.$name = spliced.stale.rows;
                        stale_origins[arena] = spliced.stale.origins;
                        stale_runs[arena] = spliced.stale.runs;
                    }
                }
            };
        }
        macro_rules! dispatch_merge {
            (regions) => {
                if shadow_mode {
                    merge_shadow_arena!(regions);
                } else {
                    merge_plain_arena!(regions);
                }
            };
            (shells) => {
                if shadow_mode {
                    merge_shadow_arena!(shells);
                } else {
                    merge_plain_arena!(shells);
                }
            };
            (faces) => {
                if shadow_mode {
                    merge_shadow_arena!(faces);
                } else {
                    merge_plain_arena!(faces);
                }
            };
            (loops) => {
                if shadow_mode {
                    merge_shadow_arena!(loops);
                } else {
                    merge_plain_arena!(loops);
                }
            };
            (coedges) => {
                if shadow_mode {
                    merge_shadow_arena!(coedges);
                } else {
                    merge_plain_arena!(coedges);
                }
            };
            (edges) => {
                if shadow_mode {
                    merge_shadow_arena!(edges);
                } else {
                    merge_plain_arena!(edges);
                }
            };
            (vertices) => {
                if shadow_mode {
                    merge_shadow_arena!(vertices);
                } else {
                    merge_plain_arena!(vertices);
                }
            };
            (points) => {
                if shadow_mode {
                    merge_shadow_arena!(points);
                } else {
                    merge_plain_arena!(points);
                }
            };
            (surfaces) => {
                if shadow_mode {
                    merge_shadow_arena!(surfaces);
                } else {
                    merge_plain_arena!(surfaces);
                }
            };
            (curves) => {
                if shadow_mode {
                    merge_shadow_arena!(curves);
                } else {
                    merge_plain_arena!(curves);
                }
            };
            (pcurves) => {
                if shadow_mode {
                    merge_shadow_arena!(pcurves);
                } else {
                    merge_plain_arena!(pcurves);
                }
            };
            ($name:ident) => {
                merge_plain_arena!($name);
            };
        }
        macro_rules! merge_arenas {
            ($($name:ident),*) => {$(
                dispatch_merge!($name);
                arena += 1;
            )*};
        }
        asm_arenas!(merge_arenas);
        debug_assert_eq!(arena, ARENAS);

        let mut body_arena_idx = 0_usize;
        let mut idx_counter = 0_usize;
        macro_rules! find_body_idx {
            ($($name:ident),*) => {$(
                if stringify!($name) == "body_native_keys" {
                    body_arena_idx = idx_counter;
                }
                idx_counter += 1;
            )*};
        }
        asm_arenas!(find_body_idx);
        if (dirty_arenas_mask & (1_u64 << body_arena_idx)) != 0 {
            let start = prefix_lens[body_arena_idx];
            for (ordinal, key) in graph.body_native_keys.iter_mut().enumerate().skip(start) {
                key.body_ordinal = u32::try_from(ordinal)
                    .map_err(|_| malformed("ASM native record index exceeds the u32 range"))?;
            }
        }

        // Reclaim equal stale rows on dirty runs only and finalize `ArenaOrigins`.
        let mut total_reclaim_rows = 0_usize;
        let mut reclaim_arenas = 0_usize;
        for i in 0..ARENAS {
            if (dirty_arenas_mask & (1_u64 << i)) != 0
                && !stale_runs[i].is_empty()
                && !new_runs_arr[i].is_empty()
            {
                total_reclaim_rows += stale_origins[i].len();
                reclaim_arenas += 1;
            }
        }
        let parallel_reclaim = workers > 1 && reclaim_arenas > 1 && total_reclaim_rows >= 4096;
        let empty_regions: &[cadmpeg_ir::topology::Region] = &[];
        let empty_shells: &[cadmpeg_ir::topology::Shell] = &[];
        let empty_faces: &[cadmpeg_ir::topology::Face] = &[];
        let empty_loops: &[cadmpeg_ir::topology::Loop] = &[];
        let empty_coedges: &[cadmpeg_ir::topology::Coedge] = &[];
        let empty_edges: &[cadmpeg_ir::topology::Edge] = &[];
        let empty_vertices: &[cadmpeg_ir::topology::Vertex] = &[];
        let empty_points: &[cadmpeg_ir::topology::Point] = &[];
        let empty_surfaces: &[cadmpeg_ir::geometry::Surface] = &[];
        let empty_curves: &[cadmpeg_ir::geometry::Curve] = &[];
        let empty_pcurves: &[cadmpeg_ir::geometry::pcurve::Pcurve] = &[];
        macro_rules! prior_slice {
            (regions) => {
                prior.map_or(empty_regions, |p| &p.regions)
            };
            (shells) => {
                prior.map_or(empty_shells, |p| &p.shells)
            };
            (faces) => {
                prior.map_or(empty_faces, |p| &p.faces)
            };
            (loops) => {
                prior.map_or(empty_loops, |p| &p.loops)
            };
            (coedges) => {
                prior.map_or(empty_coedges, |p| &p.coedges)
            };
            (edges) => {
                prior.map_or(empty_edges, |p| &p.edges)
            };
            (vertices) => {
                prior.map_or(empty_vertices, |p| &p.vertices)
            };
            (points) => {
                prior.map_or(empty_points, |p| &p.points)
            };
            (surfaces) => {
                prior.map_or(empty_surfaces, |p| &p.surfaces)
            };
            (curves) => {
                prior.map_or(empty_curves, |p| &p.curves)
            };
            (pcurves) => {
                prior.map_or(empty_pcurves, |p| &p.pcurves)
            };
        }
        arena = 0;
        let reclaim_err: Result<(), CodecError> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            macro_rules! reclaim_shadow_same {
                (regions, $local:expr, $prior:expr, $tags:expr, $seg:expr, $new_r:expr, $stale_tags:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_shadow_segments(
                        ($local, $prior),
                        $tags,
                        $seg,
                        $new_r,
                        &ShadowStale {
                            tags: $stale_tags,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (shells, $local:expr, $prior:expr, $tags:expr, $seg:expr, $new_r:expr, $stale_tags:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_shadow_segments(
                        ($local, $prior),
                        $tags,
                        $seg,
                        $new_r,
                        &ShadowStale {
                            tags: $stale_tags,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                ($name:ident, $local:expr, $prior:expr, $tags:expr, $seg:expr, $new_r:expr, $stale_tags:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    let mut scratch = Vec::new();
                    reclaim_shadow_segments(
                        ($local, $prior),
                        $tags,
                        $seg,
                        $new_r,
                        &ShadowStale {
                            tags: $stale_tags,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old && floats::same_bits(row, old, &mut scratch),
                    );
                };
            }
            macro_rules! reclaim_same {
                (annotation_records, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    // discarded-value: annotation records have no stale reclamation path.
                    let _ = (
                        $rows,
                        $seg,
                        $new_r,
                        $stale_rows,
                        $stale_orig,
                        $stale_r,
                        $rec,
                    );
                };
                (regions, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (shells, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (edge_continuities, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (edge_ownerships, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (vertex_ownerships, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (face_sidedness, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (face_native_keys, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (tolerant_edge_tails, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (mesh_surface_sentinels, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (body_native_keys, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (wire_topologies, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (unbounded_faces, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (withheld, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (undecoded_procedural_curve_edges, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old,
                    );
                };
                (approximated_procedural_curve_edges, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| {
                            row.edge == old.edge
                                && row.record_index == old.record_index
                                && row.max_residual.to_bits() == old.max_residual.to_bits()
                        },
                    );
                };
                ($name:ident, $rows:expr, $seg:expr, $new_r:expr, $stale_rows:expr, $stale_orig:expr, $stale_r:expr, $rec:expr) => {
                    let mut scratch = Vec::new();
                    reclaim_segments(
                        $rows,
                        $seg,
                        $new_r,
                        &StaleSlice {
                            rows: $stale_rows,
                            origins: $stale_orig,
                            runs: $stale_r,
                        },
                        $rec,
                        |row, old| row == old && floats::same_bits(row, old, &mut scratch),
                    );
                };
            }
            macro_rules! reclaim_one_shadow {
                ($name:ident) => {
                    let arena_idx = arena;
                    arena += 1;
                    if (dirty_arenas_mask & (1_u64 << arena_idx)) != 0 {
                        let direct_removed = direct_removed_arr[arena_idx].take();
                        let mut tail_segs = std::mem::take(&mut tail_segments_arr[arena_idx]);
                        let stale_tags = std::mem::take(&mut stale_shadow_tags[arena_idx]);
                        let stale_r = std::mem::take(&mut stale_runs[arena_idx]);
                        let new_r = std::mem::take(&mut new_runs_arr[arena_idx]);
                        let stale_orig = std::mem::take(&mut stale_origins[arena_idx]);
                        let prefix_len = prefix_lens[arena_idx];
                        let dropped_local = shadow_dropped_local[arena_idx];
                        let shadow_ref = &mut out_shadow.$name;
                        let prior_ref = prior_slice!($name);
                        let out_origin = &mut origins.$name;
                        let has_reclaim_work =
                            direct_removed.is_none() && !stale_r.is_empty() && !new_r.is_empty();
                        let run = move || -> Result<(), CodecError> {
                            if let Some(removed_tail) = direct_removed {
                                if removed_tail.is_empty()
                                    && tail_segs
                                        .iter()
                                        .all(|seg| matches!(seg, TailSegment::Copy { .. }))
                                {
                                    let len_u32 = u32::try_from(shadow_ref.tags.len())
                                        .map_err(|_| too_long())?;
                                    *out_origin = ArenaOrigins::Identity(len_u32);
                                } else {
                                    let prefix_u32 =
                                        u32::try_from(prefix_len).map_err(|_| too_long())?;
                                    *out_origin = ArenaOrigins::PrefixIdentity {
                                        prefix_len: prefix_u32,
                                        segments: tail_segs,
                                        removed_tail,
                                    };
                                }
                            } else {
                                let mut stale_reclaimed = Vec::new();
                                stale_reclaimed.resize(stale_orig.len(), false);
                                if !stale_r.is_empty() && !new_r.is_empty() {
                                    reclaim_shadow_same!(
                                        $name,
                                        &shadow_ref.local,
                                        prior_ref,
                                        &shadow_ref.tags,
                                        &mut tail_segs,
                                        &new_r,
                                        &stale_tags,
                                        &stale_orig,
                                        &stale_r,
                                        &mut stale_reclaimed
                                    );
                                }
                                if dropped_local {
                                    shadow_ref.compact_local();
                                }
                                if !had_last {
                                    let mut full = Vec::with_capacity(shadow_ref.tags.len());
                                    for seg in tail_segs {
                                        match seg {
                                            TailSegment::Copy { old_start, len } => {
                                                full.extend(old_start..old_start + len);
                                            }
                                            TailSegment::Rows(rows) => full.extend(rows),
                                        }
                                    }
                                    *out_origin = if full.is_empty() {
                                        ArenaOrigins::Identity(0)
                                    } else {
                                        ArenaOrigins::Full(full)
                                    };
                                } else {
                                    let mut removed_tail = Vec::new();
                                    for (origin, &used) in stale_orig.iter().zip(&stale_reclaimed) {
                                        if !used {
                                            removed_tail.push(*origin);
                                        }
                                    }
                                    if tail_segs.is_empty() && removed_tail.is_empty() {
                                        let prefix_u32 =
                                            u32::try_from(prefix_len).map_err(|_| too_long())?;
                                        *out_origin = ArenaOrigins::Identity(prefix_u32);
                                    } else {
                                        let prefix_u32 =
                                            u32::try_from(prefix_len).map_err(|_| too_long())?;
                                        *out_origin = ArenaOrigins::PrefixIdentity {
                                            prefix_len: prefix_u32,
                                            segments: tail_segs,
                                            removed_tail,
                                        };
                                    }
                                }
                            }
                            Ok(())
                        };
                        if parallel_reclaim && has_reclaim_work {
                            handles.push(scope.spawn(run));
                        } else {
                            run()?;
                        }
                    }
                };
            }
            macro_rules! reclaim_one_plain {
                ($name:ident) => {
                    let arena_idx = arena;
                    arena += 1;
                    if (dirty_arenas_mask & (1_u64 << arena_idx)) != 0 {
                        let direct_removed = direct_removed_arr[arena_idx].take();
                        let mut tail_segs = std::mem::take(&mut tail_segments_arr[arena_idx]);
                        let stale_rows = std::mem::take(&mut stale.$name);
                        let stale_r = std::mem::take(&mut stale_runs[arena_idx]);
                        let new_r = std::mem::take(&mut new_runs_arr[arena_idx]);
                        let stale_orig = std::mem::take(&mut stale_origins[arena_idx]);
                        let prefix_len = prefix_lens[arena_idx];
                        let rows_ref = &graph.$name;
                        let out_origin = &mut origins.$name;
                        let has_reclaim_work =
                            direct_removed.is_none() && !stale_r.is_empty() && !new_r.is_empty();
                        let run = move || -> Result<(), CodecError> {
                            if let Some(removed_tail) = direct_removed {
                                if removed_tail.is_empty()
                                    && tail_segs
                                        .iter()
                                        .all(|seg| matches!(seg, TailSegment::Copy { .. }))
                                {
                                    let len_u32 =
                                        u32::try_from(rows_ref.len()).map_err(|_| too_long())?;
                                    *out_origin = ArenaOrigins::Identity(len_u32);
                                } else {
                                    let prefix_u32 =
                                        u32::try_from(prefix_len).map_err(|_| too_long())?;
                                    *out_origin = ArenaOrigins::PrefixIdentity {
                                        prefix_len: prefix_u32,
                                        segments: tail_segs,
                                        removed_tail,
                                    };
                                }
                            } else {
                                let mut stale_reclaimed = Vec::new();
                                stale_reclaimed.resize(stale_orig.len(), false);
                                if !stale_r.is_empty() && !new_r.is_empty() {
                                    reclaim_same!(
                                        $name,
                                        rows_ref,
                                        &mut tail_segs,
                                        &new_r,
                                        &stale_rows,
                                        &stale_orig,
                                        &stale_r,
                                        &mut stale_reclaimed
                                    );
                                }
                                if !had_last {
                                    let mut full = Vec::with_capacity(rows_ref.len());
                                    for seg in tail_segs {
                                        match seg {
                                            TailSegment::Copy { old_start, len } => {
                                                full.extend(old_start..old_start + len);
                                            }
                                            TailSegment::Rows(rows) => full.extend(rows),
                                        }
                                    }
                                    *out_origin = if full.is_empty() {
                                        ArenaOrigins::Identity(0)
                                    } else {
                                        ArenaOrigins::Full(full)
                                    };
                                } else {
                                    let mut removed_tail = Vec::new();
                                    for (origin, &used) in stale_orig.iter().zip(&stale_reclaimed) {
                                        if !used {
                                            removed_tail.push(*origin);
                                        }
                                    }
                                    if tail_segs.is_empty() && removed_tail.is_empty() {
                                        let prefix_u32 =
                                            u32::try_from(prefix_len).map_err(|_| too_long())?;
                                        *out_origin = ArenaOrigins::Identity(prefix_u32);
                                    } else {
                                        let prefix_u32 =
                                            u32::try_from(prefix_len).map_err(|_| too_long())?;
                                        *out_origin = ArenaOrigins::PrefixIdentity {
                                            prefix_len: prefix_u32,
                                            segments: tail_segs,
                                            removed_tail,
                                        };
                                    }
                                }
                            }
                            Ok(())
                        };
                        if parallel_reclaim && has_reclaim_work {
                            handles.push(scope.spawn(run));
                        } else {
                            run()?;
                        }
                    }
                };
            }
            macro_rules! dispatch_reclaim {
                (regions) => {
                    if shadow_mode {
                        reclaim_one_shadow!(regions);
                    } else {
                        reclaim_one_plain!(regions);
                    }
                };
                (shells) => {
                    if shadow_mode {
                        reclaim_one_shadow!(shells);
                    } else {
                        reclaim_one_plain!(shells);
                    }
                };
                (faces) => {
                    if shadow_mode {
                        reclaim_one_shadow!(faces);
                    } else {
                        reclaim_one_plain!(faces);
                    }
                };
                (loops) => {
                    if shadow_mode {
                        reclaim_one_shadow!(loops);
                    } else {
                        reclaim_one_plain!(loops);
                    }
                };
                (coedges) => {
                    if shadow_mode {
                        reclaim_one_shadow!(coedges);
                    } else {
                        reclaim_one_plain!(coedges);
                    }
                };
                (edges) => {
                    if shadow_mode {
                        reclaim_one_shadow!(edges);
                    } else {
                        reclaim_one_plain!(edges);
                    }
                };
                (vertices) => {
                    if shadow_mode {
                        reclaim_one_shadow!(vertices);
                    } else {
                        reclaim_one_plain!(vertices);
                    }
                };
                (points) => {
                    if shadow_mode {
                        reclaim_one_shadow!(points);
                    } else {
                        reclaim_one_plain!(points);
                    }
                };
                (surfaces) => {
                    if shadow_mode {
                        reclaim_one_shadow!(surfaces);
                    } else {
                        reclaim_one_plain!(surfaces);
                    }
                };
                (curves) => {
                    if shadow_mode {
                        reclaim_one_shadow!(curves);
                    } else {
                        reclaim_one_plain!(curves);
                    }
                };
                (pcurves) => {
                    if shadow_mode {
                        reclaim_one_shadow!(pcurves);
                    } else {
                        reclaim_one_plain!(pcurves);
                    }
                };
                ($name:ident) => {
                    reclaim_one_plain!($name);
                };
            }
            macro_rules! reclaim_and_finalize {
                ($($name:ident),*) => {$(
                    dispatch_reclaim!($name);
                )*};
            }
            asm_arenas!(reclaim_and_finalize);
            for handle in handles {
                handle
                    .join()
                    .unwrap_or_else(|err| std::panic::resume_unwind(err))?;
            }
            Ok(())
        });
        reclaim_err?;
        debug_assert_eq!(arena, ARENAS);

        let mut chain_order = std::mem::take(&mut last.chain_order);
        for &label in &broken_units {
            if let Some(unit) = &self.units[label] {
                for &slot in &unit.slots {
                    if let Ok(slot_i64) = i64::try_from(slot) {
                        chain_order.body_regions.remove(&slot_i64);
                        chain_order.shell_faces.remove(&slot_i64);
                    }
                }
            }
        }
        for (_, unit, _) in &mut decoded {
            let ChainOrder {
                body_regions,
                shell_faces,
            } = std::mem::take(&mut unit.chain_order);
            chain_order.body_regions.extend(body_regions);
            chain_order.shell_faces.extend(shell_faces);
        }
        graph.chain_order = chain_order;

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
            self.clean_stats.merge(&unit.stats);
            if unit.open {
                self.open_units.push(label);
            }
            self.units[label] = Some(unit);
        }
        graph.stats = self.clean_stats.clone();
        self.runs = runs;
        Ok(DirtyDecoded {
            graph,
            shadow: out_shadow,
            origins,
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
                    })
                })
                .collect(),
            free: self.free.clone(),
            open_units: self.open_units.clone(),
            broken_marks: self.broken_marks.clone(),
            epoch: self.epoch,
            dirty_local: Vec::new(),
            dirty_epoch: 0,
            clean_trace_totals: self.clean_trace_totals.clone(),
            complex_units: self.complex_units.clone(),
            clean_stats: self.clean_stats.clone(),
            graph: self.graph.as_ref().map(clone_graph),
            shadow: self.shadow.as_ref().map(ShadowGraph::clone_shadow),
            shadow_prior_seq: self.shadow_prior_seq,
            active_scope: self.active_scope.clone(),
            runs: self.runs.clone(),
            scratch_records: Vec::new(),
            scratch_labels: Vec::new(),
        }
    }
}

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

#[cfg(test)]
mod reclaim_parity_tests {
    use super::floats;
    use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
    use cadmpeg_ir::topology::{Body, BodyKind, Color, Region, Shell};

    #[test]
    fn float_bearing_and_float_free_reclaim_predicates_match_bit_exactness() {
        let mut scratch = Vec::new();
        // Raw f64 fields still distinguish -0.0 from +0.0 via `floats::same_bits`
        // and `to_bits()`.
        assert!(!floats::same_bits(&0.0_f64, &-0.0_f64, &mut scratch));
        assert_ne!(0.0_f64.to_bits(), (-0.0_f64).to_bits());

        // `Body` remains on the `floats::same_bits` reclaim path; `Color`
        // components normalize `-0.0` via `serialize_one_zero` on serialization.
        let body_pos = Body {
            id: BodyId::mint("f3d:brep:body#0").unwrap(),
            kind: BodyKind::Solid,
            transform: None,
            name: None,
            color: Color::new(0.0, 0.5, 1.0, 1.0),
            visible: None,
            unstated: None,
        };
        let body_neg = Body {
            color: Color::new(-0.0, 0.5, 1.0, 1.0),
            ..body_pos.clone()
        };
        assert_eq!(body_pos, body_neg);
        assert!(floats::same_bits(&body_pos, &body_neg, &mut scratch));

        // Float-free arenas (`regions`, `shells`) compare bit-exact with `==`.
        let r1 = Region::new(
            RegionId::mint("f3d:brep:region#0").unwrap(),
            BodyId::mint("f3d:brep:body#0").unwrap(),
            vec![ShellId::mint("f3d:brep:shell#0").unwrap()],
        );
        let r2 = r1.clone();
        assert_eq!(r1, r2);
        assert!(floats::same_bits(&r1, &r2, &mut scratch));

        let s1 = Shell::new(
            ShellId::mint("f3d:brep:shell#0").unwrap(),
            RegionId::mint("f3d:brep:region#0").unwrap(),
        );
        let s2 = s1.clone();
        assert_eq!(s1, s2);
        assert!(floats::same_bits(&s1, &s2, &mut scratch));
    }
}

#[cfg(test)]
mod scoped_and_shadow_tests {
    use super::{
        FullShadowUpdate, IdentityScope, ShadowArena, Source, StreamUnits, TableDelta, LOCAL_BIT,
    };
    use crate::brep::carriers::StreamCarriers;
    use crate::brep::AsmBrep;
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::document::Topology;
    use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};

    fn point_record(index: usize, x: f64, y: f64, z: f64) -> Record {
        Record {
            index,
            name: "point".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Double(x),
                Token::Double(y),
                Token::Double(z),
            ]
            .into(),
            offset: index,
            len: 1,
        }
    }

    fn body_records(base: usize, origin_x: f64) -> Vec<Record> {
        let body_idx = base;
        let lump_idx = base + 1;
        let shell_idx = base + 2;
        let face_idx = base + 3;
        let plane_idx = base + 4;
        let point_idx = base + 5;
        vec![
            Record {
                index: body_idx,
                name: "body".into(),
                tokens: vec![
                    Token::Ref(-1),
                    Token::Long(i64::try_from(base).unwrap()),
                    Token::Ref(-1),
                    Token::Ref(i64::try_from(lump_idx).unwrap()),
                    Token::Ref(-1),
                    Token::Ref(-1),
                ]
                .into(),
                offset: body_idx,
                len: 1,
            },
            Record {
                index: lump_idx,
                name: "lump".into(),
                tokens: vec![
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(i64::try_from(shell_idx).unwrap()),
                    Token::Ref(i64::try_from(body_idx).unwrap()),
                ]
                .into(),
                offset: lump_idx,
                len: 1,
            },
            Record {
                index: shell_idx,
                name: "shell".into(),
                tokens: vec![
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(i64::try_from(face_idx).unwrap()),
                    Token::Ref(-1),
                    Token::Ref(i64::try_from(lump_idx).unwrap()),
                ]
                .into(),
                offset: shell_idx,
                len: 1,
            },
            Record {
                index: face_idx,
                name: "face".into(),
                tokens: vec![
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(-1),
                    Token::Ref(i64::try_from(shell_idx).unwrap()),
                    Token::Ref(-1),
                    Token::Ref(i64::try_from(plane_idx).unwrap()),
                    Token::Ident("forward".into()),
                ]
                .into(),
                offset: face_idx,
                len: 1,
            },
            Record {
                index: plane_idx,
                name: "plane-surface".into(),
                tokens: vec![
                    Token::Ref(-1),
                    Token::Position([origin_x, 0.0, 0.0]),
                    Token::Vector3([0.0, 0.0, 1.0]),
                    Token::Vector3([1.0, 0.0, 0.0]),
                ]
                .into(),
                offset: plane_idx,
                len: 1,
            },
            point_record(point_idx, origin_x, 1.0, 2.0),
        ]
    }

    fn rewrite_expected<T: RewriteIdentities>(
        ctx: &DecodeContext<'_>,
        rows: Vec<T>,
        namespace: Option<&str>,
        prefix: &str,
    ) -> Vec<T> {
        let mut out = rows;
        if let Some(ns) = namespace {
            let ns_owned = ns.to_owned();
            let mut map = IdentityMap::new(move |id: &str| {
                Ok(id.strip_prefix("f3d:").map_or_else(
                    || id.to_owned(),
                    |local| format!("f3d:brep/{ns_owned}/{local}"),
                ))
            });
            out = out.rewrite_identities(ctx, &mut map).unwrap();
            map.finish().unwrap();
        }
        if !prefix.is_empty() {
            let p_owned = prefix.to_owned();
            let mut map = IdentityMap::new(move |id: &str| {
                Ok(id
                    .strip_prefix("f3d:")
                    .map_or_else(|| id.to_owned(), |local| format!("f3d:{p_owned}{local}")))
            });
            out = out.rewrite_identities(ctx, &mut map).unwrap();
            map.finish().unwrap();
        }
        out
    }

    #[test]
    fn direct_scoped_stream_units_match_rewrite_identities_all_cases() {
        let mut records = body_records(1, 1.0);
        records.extend(body_records(10, 2.0));
        records.sort_by_key(|r| r.index);
        let table = SubtypeTable::from_records(&records);
        let carriers = StreamCarriers::new(&table);
        let bytes = vec![0_u8; 64];
        let source = Source {
            bytes: &bytes,
            header: None,
            carriers: &carriers,
            stream: "s",
            format: crate::asm_format!("f3d"),
        };

        for (namespace, prefix) in [
            (None, ""),
            (Some("blob-7"), ""),
            (None, "member/"),
            (Some("blob-7"), "member/"),
            (Some("b9"), "k12@"),
        ] {
            let scope = IdentityScope { namespace, prefix };
            assert!(scope.is_supported());
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();

            let mut base_units = StreamUnits::new();
            let base = base_units.decode(&ctx, &records, source).unwrap().graph;

            let mut scoped_units = StreamUnits::new();
            let scoped = scoped_units
                .decode_delta_scoped_with_workers(
                    &ctx,
                    &records,
                    TableDelta::Full,
                    source,
                    scope,
                    4,
                )
                .unwrap()
                .graph;

            assert!(!scoped.bodies.is_empty());
            assert!(!scoped.regions.is_empty());
            assert!(!scoped.shells.is_empty());
            assert!(!scoped.faces.is_empty());
            assert!(!scoped.surfaces.is_empty());
            assert_eq!(
                scoped.bodies,
                rewrite_expected(&ctx, base.bodies, namespace, prefix),
                "bodies ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.regions,
                rewrite_expected(&ctx, base.regions, namespace, prefix),
                "regions ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.shells,
                rewrite_expected(&ctx, base.shells, namespace, prefix),
                "shells ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.faces,
                rewrite_expected(&ctx, base.faces, namespace, prefix),
                "faces ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.surfaces,
                rewrite_expected(&ctx, base.surfaces, namespace, prefix),
                "surfaces ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.attributes,
                rewrite_expected(&ctx, base.attributes, namespace, prefix),
                "attributes ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.edge_continuities,
                rewrite_expected(&ctx, base.edge_continuities, namespace, prefix),
                "edge_continuities ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.face_native_keys,
                rewrite_expected(&ctx, base.face_native_keys, namespace, prefix),
                "face_native_keys ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped
                    .annotation_records
                    .iter()
                    .map(|r| r.id.as_str())
                    .collect::<Vec<_>>(),
                rewrite_expected(&ctx, base.annotation_records, namespace, prefix)
                    .iter()
                    .map(|r| r.id.as_str())
                    .collect::<Vec<_>>(),
                "annotation_records ns={namespace:?} prefix={prefix:?}"
            );
            assert_eq!(
                scoped.stats.mesh_surface_faces, base.stats.mesh_surface_faces,
                "stats.mesh_surface_faces ns={namespace:?} prefix={prefix:?}"
            );
            let expected_keys = rewrite_expected(&ctx, base.body_native_keys, namespace, prefix);
            assert_eq!(scoped.body_native_keys.len(), expected_keys.len());
            for (actual, expected) in scoped.body_native_keys.iter().zip(&expected_keys) {
                assert_eq!(actual.body, expected.body);
                assert_eq!(actual.body_ordinal, expected.body_ordinal);
                assert_eq!(actual.record_index, expected.record_index);
                assert_eq!(actual.asm_body_key, expected.asm_body_key);
                assert_eq!(actual.source_brep, expected.source_brep);
            }
        }
        assert!(!IdentityScope {
            namespace: Some("bad:ns"),
            prefix: ""
        }
        .is_supported());
        assert!(!IdentityScope {
            namespace: None,
            prefix: "bad#prefix"
        }
        .is_supported());
    }

    #[test]
    fn shadow_arena_evict_update_moveback_and_reset_roundtrip() {
        let mut s = ShadowArena::from_vec(vec![10_i32, 20, 30, 40, 50]).unwrap();
        assert_eq!(s.evicted_count(), 0);
        // Keep rows [0, 2, 4] in prior0 = [10, 30, 50], mark row 2 as mutated.
        let prior0 = vec![10_i32, 999, 50];
        s.evict_from_full(&[0, 2, 4], &prior0, |pos, _| pos == 1);
        assert_eq!(s.evicted_count(), 2);
        assert_eq!(s.get(0, &prior0), Some(&10));
        assert_eq!(s.get(1, &prior0), Some(&20));
        assert_eq!(s.get(2, &prior0), Some(&30));
        assert_eq!(s.get(3, &prior0), Some(&40));
        assert_eq!(s.get(4, &prior0), Some(&50));
        assert_ne!(s.tags[2] & LOCAL_BIT, 0);

        // Next state: row 0 is dropped from kept (`there = [0]`, removed = [10]),
        // row 4 shifts to kept position 0 (`prior1 = [50, 999]`).
        let prior1 = vec![50_i32, 999];
        s.update_from_live(
            &super::LiveShadowUpdate {
                old_identity_prefix: 0,
                kept_count: 2,
                there: &[0],
                removed: &[10],
                prior_slice: &prior1,
            },
            |pos| if pos == 0 { 4 } else { 2 },
            |pos, _| pos == 1,
        );
        assert_eq!(s.evicted_count(), 1);
        assert_eq!(s.into_vec(&prior1), vec![10, 20, 30, 40, 50]);

        // Test StreamUnits shadow decode across add, mutate, delete, and missing-prior reset.
        let bytes = vec![0_u8; 64];
        let mut r0 = body_records(1, 1.0);
        r0.extend(body_records(10, 2.0));
        r0.sort_by_key(|r| r.index);
        let t0 = SubtypeTable::from_records(&r0);
        let c0 = StreamCarriers::new(&t0);
        let src0 = Source {
            bytes: &bytes,
            header: None,
            carriers: &c0,
            stream: "s",
            format: crate::asm_format!("f3d"),
        };
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
        let scope = IdentityScope {
            namespace: Some("ns"),
            prefix: "p/",
        };
        let mut units = StreamUnits::new();
        let d0 = units
            .decode_delta_shadow_with_workers(&ctx, &r0, TableDelta::Full, src0, (scope, None), 2)
            .unwrap();
        let mut topo0 = Topology::default();
        let g0 = d0.graph;
        let mut sh0 = d0.shadow;
        topo0.faces = sh0.faces.clone_arena().into_vec(&[]);
        topo0.surfaces = sh0.surfaces.clone_arena().into_vec(&[]);
        sh0.faces.evict_from_full(
            &(0..u32::try_from(topo0.faces.len()).unwrap()).collect::<Vec<_>>(),
            &topo0.faces,
            |_, _| false,
        );
        sh0.surfaces.evict_from_full(
            &(0..u32::try_from(topo0.surfaces.len()).unwrap()).collect::<Vec<_>>(),
            &topo0.surfaces,
            |_, _| false,
        );
        assert!(sh0.has_evicted());
        assert!(!g0.bodies.is_empty());
        units.keep_shadow(g0, sh0, 1);
        assert!(units.has_evicted());

        // Add third body and mutate second body plane.
        let mut r1 = body_records(1, 1.0);
        r1.extend(body_records(10, 3.0));
        r1.extend(body_records(20, 4.0));
        r1.sort_by_key(|r| r.index);
        let t1 = SubtypeTable::from_records(&r1);
        let c1 = StreamCarriers::new(&t1);
        let src1 = Source {
            bytes: &bytes,
            header: None,
            carriers: &c1,
            stream: "s",
            format: crate::asm_format!("f3d"),
        };
        let d1 = units
            .decode_delta_shadow_with_workers(
                &ctx,
                &r1,
                TableDelta::Changed {
                    slots: &[14, 20, 21, 22, 23, 24, 25],
                },
                src1,
                (scope, Some((1, &topo0))),
                2,
            )
            .unwrap();
        let mut fresh_units = StreamUnits::new();
        let fresh = fresh_units
            .decode_delta_scoped_with_workers(&ctx, &r1, TableDelta::Full, src1, scope, 1)
            .unwrap()
            .graph;
        assert_eq!(
            d1.shadow.faces.clone_arena().into_vec(&topo0.faces),
            fresh.faces
        );
        assert_eq!(
            d1.shadow.surfaces.clone_arena().into_vec(&topo0.surfaces),
            fresh.surfaces
        );
        assert_eq!(d1.graph.bodies, fresh.bodies);
        units.keep_shadow(d1.graph, d1.shadow, 2);

        // Calling with mismatched prior sequence when evicted resets safely.
        let d_mismatch = units
            .decode_delta_shadow_with_workers(
                &ctx,
                &r1,
                TableDelta::Full,
                src1,
                (scope, Some((99, &topo0))),
                1,
            )
            .unwrap();
        assert_eq!(d_mismatch.shadow.faces.into_vec(&[]), fresh.faces);

        // Calling with prior == None when evicted resets safely and matches fresh.
        let d_reset = units
            .decode_delta_shadow_with_workers(&ctx, &r1, TableDelta::Full, src1, (scope, None), 1)
            .unwrap();
        let mut region_only = AsmBrep::default();
        d_reset
            .shadow
            .fill_region_topology(&Topology::default(), &mut region_only);
        assert_eq!(region_only.regions, fresh.regions);
        assert_eq!(region_only.shells, fresh.shells);
        assert_eq!(region_only.faces, fresh.faces);
        assert_eq!(region_only.loops, fresh.loops);
        assert_eq!(region_only.coedges, fresh.coedges);
        assert!(region_only.surfaces.is_empty());
        assert!(region_only.curves.is_empty());
        assert_eq!(d_reset.shadow.faces.into_vec(&[]), fresh.faces);
        assert_eq!(d_reset.shadow.surfaces.into_vec(&[]), fresh.surfaces);

        // Exercise ShadowArena::update_from_full on both empty-evicted fast path
        // and non-empty evicted state with removed + mutated rows.
        let mut sf = ShadowArena::from_vec(vec![10, 20, 30, 40]).unwrap();
        let empty_prior: [i32; 0] = [];
        let full_p0 = vec![10, 30];
        sf.update_from_full(
            &FullShadowUpdate {
                kept_rows: &[0, 2],
                old_prior_slice: &empty_prior,
                new_prior_slice: &full_p0,
            },
            |_, _| false,
        );
        assert_eq!(sf.evicted_count(), 2);
        assert_eq!(sf.clone_arena().into_vec(&full_p0), vec![10, 20, 30, 40]);

        let full_p1 = vec![30, 99];
        sf.update_from_full(
            &FullShadowUpdate {
                kept_rows: &[2, 3],
                old_prior_slice: &full_p0,
                new_prior_slice: &full_p1,
            },
            |pos, _| pos == 1,
        );
        assert_eq!(sf.evicted_count(), 1);
        assert_eq!(sf.into_vec(&full_p1), vec![10, 20, 30, 40]);
    }
}
