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

use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;

use super::{asm_arenas, AsmBrep, ChainOrder, Purpose, Stats};
use crate::ids::IdFormat;
use crate::sab::{Record, Token, TokenSlice};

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
    unit: usize,
    len: usize,
}

/// The pass and record that emitted each row of each arena of a graph.
#[derive(Clone)]
pub struct RowOrder {
    /// The order of the rows emitted since the last mark.
    key: u64,
    /// The number of rows of each arena at the last mark.
    lens: [usize; ARENAS],
    runs: [Vec<Run>; ARENAS],
    /// Whether an arena lost rows that an earlier mark counted.
    broken: bool,
}

impl Default for RowOrder {
    fn default() -> Self {
        Self {
            key: 0,
            lens: [0; ARENAS],
            runs: std::array::from_fn(|_| Vec::new()),
            broken: false,
        }
    }
}

impl RowOrder {
    fn at(&mut self, key: u64, lens: &[usize; ARENAS]) {
        for ((runs, last), &len) in self.runs.iter_mut().zip(&mut self.lens).zip(lens) {
            if len == *last {
                continue;
            }
            match len.checked_sub(*last) {
                Some(grown) => runs.push(Run {
                    key: self.key,
                    unit: NONE,
                    len: grown,
                }),
                None => self.broken = true,
            }
            *last = len;
        }
        self.key = key;
    }
}

impl AsmBrep {
    /// Starts the rows that `pass` emits for the record `index`, where the
    /// decode records the order of the rows.
    pub(crate) fn mark(&mut self, pass: Pass, index: usize) {
        if self.order.is_none() {
            return;
        }
        let lens = lens(self);
        if let Some(order) = self.order.as_deref_mut() {
            order.at(key(pass, index), &lens);
        }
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
                pub $arena: Vec<u32>,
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

/// What the decode of one unit gave besides its rows.
struct Unit {
    /// The resource operations of its decode.
    trace: Rc<DecodeTrace>,
    stats: Stats,
    /// Whether a record of the unit refers to a slot that its table does
    /// not hold, which a later table may fill.
    open: bool,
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

/// The units of the last record table of one stream that a decode by unit
/// read, and the rows of its graph.
pub struct StreamUnits {
    /// The record revisions of the table, in slot order.
    records: Vec<Held>,
    /// The unit of each of `records`.
    labels: Vec<usize>,
    units: Vec<Option<Unit>>,
    /// The labels of `units` that hold no unit.
    free: Vec<usize>,
    /// The rows of the table's graph, while the caller keeps it.
    graph: Option<AsmBrep>,
    /// The runs of the rows of each arena of the graph, in order.
    runs: [Vec<Run>; ARENAS],
}

impl Default for StreamUnits {
    fn default() -> Self {
        Self {
            records: Vec::new(),
            labels: Vec::new(),
            units: Vec::new(),
            free: Vec::new(),
            graph: None,
            runs: std::array::from_fn(|_| Vec::new()),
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

enum SlotIndex<'a, R: AsRef<Record>> {
    Contiguous(usize),
    Dense(Vec<u32>),
    Binary(&'a [R]),
}

impl<'a, R: AsRef<Record>> SlotIndex<'a, R> {
    fn build(records: &'a [R]) -> Result<Self, CodecError> {
        let len = records.len();
        if len == 0 {
            return Ok(Self::Contiguous(0));
        }
        let max_slot = records.last().map_or(0, |r| r.as_ref().index);
        if max_slot.checked_add(1) == Some(len) {
            return Ok(Self::Contiguous(len));
        }
        let dense_limit = len.checked_mul(4).map(|scaled| scaled.max(1024));
        if let Some(limit) = dense_limit {
            if max_slot <= limit {
                let mut table: Vec<u32> = std::iter::repeat_n(NEW, max_slot + 1).collect();
                for (pos, rec) in records.iter().enumerate() {
                    let pos_u32 = u32::try_from(pos)
                        .map_err(|_| malformed("ASM record count exceeds the u32 range"))?;
                    table[rec.as_ref().index] = pos_u32;
                }
                return Ok(Self::Dense(table));
            }
        }
        Ok(Self::Binary(records))
    }

    #[inline]
    fn position(&self, slot: usize) -> Option<usize> {
        match self {
            Self::Contiguous(len) => (slot < *len).then_some(slot),
            Self::Dense(table) => {
                let p = *table.get(slot)?;
                (p != NEW).then(|| usize::try_from(p).unwrap_or(0))
            }
            Self::Binary(records) => records
                .binary_search_by_key(&slot, |record| record.as_ref().index)
                .ok(),
        }
    }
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

/// Fused single-pass prune and merge for one arena: separates kept vs stale
/// rows of `last_rows` and merges newly decoded runs into `out` without an
/// intermediate kept buffer, moving untouched arenas in O(1).
fn prune_and_merge<T>(
    last_rows: Vec<T>,
    last_runs: Vec<Run>,
    clean: &[bool],
    decoded: Vec<(usize, Vec<T>, Vec<Run>)>,
) -> Result<(Merged<T>, Merged<T>), CodecError> {
    let mut counts = [0usize; 2];
    let mut run_counts = [0usize; 2];
    for run in &last_runs {
        let part = usize::from(!clean.get(run.unit).copied().unwrap_or(false));
        counts[part] += run.len;
        run_counts[part] += 1;
    }
    if counts[0] + counts[1] != last_rows.len() {
        return Err(order_error());
    }
    let too_long = || malformed("an ASM graph holds more rows than its origins count");
    let total_u32 = u32::try_from(last_rows.len()).map_err(|_| too_long())?;

    let mut pending_cap = 0usize;
    let mut decoded_total_rows = 0usize;
    for (_, rows, runs) in &decoded {
        if runs.iter().map(|run| run.len).sum::<usize>() != rows.len()
            || runs.windows(2).any(|pair| pair[0].key >= pair[1].key)
        {
            return Err(order_error());
        }
        pending_cap += runs.len();
        decoded_total_rows += rows.len();
    }

    if pending_cap == 0 && counts[1] == 0 {
        return Ok((
            Merged {
                rows: last_rows,
                origins: (0..total_u32).collect(),
                runs: last_runs,
            },
            Merged::empty(),
        ));
    }
    if pending_cap == 0 && counts[0] == 0 {
        return Ok((
            Merged::empty(),
            Merged {
                rows: last_rows,
                origins: (0..total_u32).collect(),
                runs: last_runs,
            },
        ));
    }

    let mut pending = Vec::with_capacity(pending_cap);
    let mut sources = Vec::with_capacity(decoded.len());
    for (source, (unit, rows, runs)) in decoded.into_iter().enumerate() {
        pending.extend(runs.into_iter().map(|run| (run.key, source, unit, run.len)));
        sources.push(rows.into_iter());
    }
    pending.sort_unstable_by_key(|(key, ..)| *key);
    if pending.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(order_error());
    }

    let emit = |rows: &mut Vec<T>,
                origins: &mut Vec<u32>,
                runs: &mut Vec<Run>,
                sources: &mut [std::vec::IntoIter<T>],
                (key, source, unit, len): (u64, usize, usize, usize)|
     -> Result<(), CodecError> {
        if sources[source].len() < len {
            return Err(order_error());
        }
        rows.extend(sources[source].by_ref().take(len));
        origins.resize(origins.len() + len, NEW);
        runs.push(Run { key, unit, len });
        Ok(())
    };

    if counts[0] == 0 {
        let mut out_rows = Vec::with_capacity(decoded_total_rows);
        let mut out_origins = Vec::with_capacity(decoded_total_rows);
        let mut out_runs = Vec::with_capacity(pending.len());
        for next in pending {
            emit(
                &mut out_rows,
                &mut out_origins,
                &mut out_runs,
                &mut sources,
                next,
            )?;
        }
        return Ok((
            Merged {
                rows: out_rows,
                origins: out_origins,
                runs: out_runs,
            },
            Merged {
                rows: last_rows,
                origins: (0..total_u32).collect(),
                runs: last_runs,
            },
        ));
    }

    let out_cap = counts[0] + decoded_total_rows;
    let mut out = Merged {
        rows: Vec::with_capacity(out_cap),
        origins: Vec::with_capacity(out_cap),
        runs: Vec::with_capacity(run_counts[0] + pending.len()),
    };
    let mut stale = Merged {
        rows: Vec::with_capacity(counts[1]),
        origins: Vec::with_capacity(counts[1]),
        runs: Vec::with_capacity(run_counts[1]),
    };

    let mut last_rows_iter = last_rows.into_iter();
    let mut pending = pending.into_iter().peekable();
    let mut position = 0usize;
    for run in last_runs {
        let is_clean = clean.get(run.unit).copied().unwrap_or(false);
        let start = u32::try_from(position).map_err(|_| too_long())?;
        position += run.len;
        let end = u32::try_from(position).map_err(|_| too_long())?;
        if !is_clean {
            stale.rows.extend(last_rows_iter.by_ref().take(run.len));
            stale.origins.extend(start..end);
            stale.runs.push(run);
            continue;
        }
        while let Some(next) = pending.next_if(|next| next.0 < run.key) {
            emit(
                &mut out.rows,
                &mut out.origins,
                &mut out.runs,
                &mut sources,
                next,
            )?;
        }
        if pending.peek().is_some_and(|next| next.0 == run.key) {
            return Err(order_error());
        }
        out.rows.extend(last_rows_iter.by_ref().take(run.len));
        out.origins.extend(start..end);
        out.runs.push(run);
    }
    for next in pending {
        emit(
            &mut out.rows,
            &mut out.origins,
            &mut out.runs,
            &mut sources,
            next,
        )?;
    }

    Ok((out, stale))
}

/// The rows of one arena of the last graph, `rows`, split into those that
/// the units `clean` keep and those of the other units, each with the
/// position of each row in the last graph and their runs.
#[cfg(test)]
fn prune<T>(rows: Vec<T>, runs: &[Run], clean: &[bool]) -> Result<[Merged<T>; 2], CodecError> {
    let mut counts = [0usize; 2];
    let mut run_counts = [0usize; 2];
    for run in runs {
        let part = usize::from(!clean.get(run.unit).copied().unwrap_or(false));
        counts[part] += run.len;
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
    let mut position = 0usize;
    let mut i = 0usize;
    while i < runs.len() {
        let idx = usize::from(!clean.get(runs[i].unit).copied().unwrap_or(false));
        let span_start = position;
        let mut span_len = 0usize;
        let part = &mut parts[idx];
        while i < runs.len()
            && usize::from(!clean.get(runs[i].unit).copied().unwrap_or(false)) == idx
        {
            let run = runs[i];
            span_len += run.len;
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
        let range = start..start + run.len;
        start = range.end;
        if origins.get(range.start) != Some(&NEW) {
            continue;
        }
        while let Some(skipped) = stale_runs.next_if(|old| old.key < run.key) {
            stale_start += skipped.len;
        }
        let Some(old) = stale_runs.next_if(|old| old.key == run.key) else {
            continue;
        };
        let old_range = stale_start..stale_start + old.len;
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
        if runs.iter().map(|run| run.len).sum::<usize>() != rows.len()
            || runs.windows(2).any(|pair| pair[0].key >= pair[1].key)
        {
            return Err(order_error());
        }
        pending.extend(runs.into_iter().map(|run| (run.key, source, unit, run.len)));
        sources.push(rows.into_iter());
    }
    pending.sort_unstable_by_key(|(key, ..)| *key);
    let Merged {
        rows: last_rows,
        origins: last_origins,
        runs: last_runs,
    } = last;
    if pending.windows(2).any(|pair| pair[0].0 == pair[1].0)
        || last_runs.iter().map(|run| run.len).sum::<usize>() != last_rows.len()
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
    let mut emit = |rows: &mut Vec<T>,
                    origins: &mut Vec<u32>,
                    runs: &mut Vec<Run>,
                    (key, source, unit, len): (u64, usize, usize, usize)|
     -> Result<(), CodecError> {
        if sources[source].len() < len {
            return Err(order_error());
        }
        rows.extend(sources[source].by_ref().take(len));
        origins.resize(origins.len() + len, NEW);
        runs.push(Run { key, unit, len });
        Ok(())
    };
    for run in last_runs {
        while let Some(next) = pending.next_if(|next| next.0 < run.key) {
            emit(&mut rows, &mut origins, &mut runs, next)?;
        }
        if pending.peek().is_some_and(|next| next.0 == run.key) {
            return Err(order_error());
        }
        rows.extend(last_rows.by_ref().take(run.len));
        origins.extend(last_origins.by_ref().take(run.len));
        runs.push(run);
    }
    for next in pending {
        emit(&mut rows, &mut origins, &mut runs, next)?;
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

    /// Takes back the graph that the last decode gave, unchanged, so that
    /// the next table may take its rows.
    pub fn keep(&mut self, graph: AsmBrep) {
        self.graph = Some(graph);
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
        let last = self.graph.take();
        let decoded = match last {
            Some(last) => self.decode_from(ctx, records, last, source),
            None => {
                *self = Self::default();
                self.decode_from(ctx, records, AsmBrep::default(), source)
            }
        };
        if decoded.is_err() || ctx.resource_refusal().is_some() {
            *self = Self::default();
        }
        decoded
    }

    fn decode_from(
        &mut self,
        ctx: &DecodeContext<'_>,
        records: &[impl AsRef<Record> + Sync],
        mut last: AsmBrep,
        source: Source<'_, '_>,
    ) -> Result<Decoded, CodecError> {
        if records
            .windows(2)
            .any(|pair| pair[0].as_ref().index >= pair[1].as_ref().index)
        {
            return Err(malformed("an ASM record table is not in slot order"));
        }
        // The unit of each record that the last table holds as it is, and
        // the units of the last table that lose or change a record.
        let mut labels = vec![NONE; records.len()];
        let mut from = vec![NONE; records.len()];
        let mut broken = vec![false; self.units.len()];
        let mut old = 0;
        for (at, record) in records.iter().map(AsRef::as_ref).enumerate() {
            while self
                .records
                .get(old)
                .is_some_and(|held| held.index < record.index)
            {
                broken[self.labels[old]] = true;
                old += 1;
            }
            if let Some(held) = self
                .records
                .get(old)
                .filter(|held| held.index == record.index)
            {
                if held.is(record) {
                    labels[at] = self.labels[old];
                    from[at] = old;
                } else {
                    broken[self.labels[old]] = true;
                }
                old += 1;
            }
        }
        for &label in &self.labels[old..] {
            broken[label] = true;
        }
        for (broken, unit) in broken.iter_mut().zip(&self.units) {
            *broken |= unit.as_ref().is_some_and(|unit| unit.open);
        }
        let slot_index = SlotIndex::build(records)?;
        // A record that the last table does not hold joins each unit it
        // refers to.
        for (record, _) in records
            .iter()
            .map(AsRef::as_ref)
            .zip(&labels)
            .filter(|(_, label)| **label == NONE)
        {
            for target in references(record).filter_map(|slot| slot_index.position(slot)) {
                if labels[target] != NONE {
                    broken[labels[target]] = true;
                }
            }
        }
        // The records of the units to decode, joined by their references.
        let region = |label: usize| label == NONE || broken[label];
        let mut parent = (0..records.len()).collect::<Vec<_>>();
        let mut dangling = Vec::new();
        for (at, record) in records.iter().map(AsRef::as_ref).enumerate() {
            if !region(labels[at]) {
                continue;
            }
            for target in references(record) {
                let Some(target) = slot_index.position(target) else {
                    dangling.push(at);
                    continue;
                };
                if !region(labels[target]) {
                    return Err(malformed("an ASM record refers into a unit it is not in"));
                }
                let (a, b) = (find(&mut parent, at), find(&mut parent, target));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
        let dangling = dangling
            .into_iter()
            .map(|at| find(&mut parent, at))
            .collect::<super::FastSet<_>>();
        let mut members = std::collections::BTreeMap::<usize, Vec<usize>>::new();
        for (at, label) in labels.iter().enumerate() {
            if region(*label) {
                members.entry(find(&mut parent, at)).or_default().push(at);
            }
        }

        // The units that keep their rows replay the operations of their
        // decode.
        let clean = (0..self.units.len())
            .map(|label| self.units[label].is_some() && !broken[label])
            .collect::<Vec<_>>();
        for unit in self
            .units
            .iter()
            .zip(&clean)
            .filter_map(|(unit, clean)| unit.as_ref().filter(|_| *clean))
        {
            if !ctx.accept_trace(&unit.trace) {
                return Err(malformed("an ASM unit's operations do not fit the decode"));
            }
        }
        // Each other unit decodes alone, under a label that no unit of the
        // last table holds.
        let mut next_label = self.units.len();
        let mut fresh = std::mem::take(&mut self.free);
        let mut decoded = Vec::with_capacity(members.len());
        let mut units = Vec::with_capacity(members.len());
        let members = members.into_iter().collect::<Vec<_>>();
        let table = source.carriers.table();
        let decode = |local: &DecodeContext<'_>,
                      positions: &[usize],
                      carriers: &super::carriers::StreamCarriers<'_>| {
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
                    Some(carriers),
                )
            })
        };
        let workers = (cadmpeg_core::parallelism() / 2).max(1);
        let mut pending = Vec::new();
        if workers > 1
            && members.len() >= 2
            && members.iter().map(|(_, rows)| rows.len()).sum::<usize>() >= 512
        {
            // Bound the number of private subtype reach tables even when
            // the stream holds many disconnected single-record units.
            let chunks = members
                .chunks(members.len().div_ceil(2 * workers))
                .collect::<Vec<_>>();
            for fork in ctx.fork_each(workers, &chunks, |local, chunk| {
                let carriers = super::carriers::StreamCarriers::new(table);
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
            for &at in &positions {
                labels[at] = label;
            }
            units.push((
                label,
                Unit {
                    trace: Rc::new(trace),
                    stats: std::mem::take(&mut graph.stats),
                    open: dangling.contains(&root),
                },
            ));
            decoded.push((label, graph, order.runs));
        }

        // The rows of each arena, in the order of their decode, fused in one pass.
        let mut graph = AsmBrep::default();
        let mut origins = Origins::default();
        let mut runs: [Vec<Run>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut stale = AsmBrep::default();
        let mut stale_origins = Origins::default();
        let mut stale_runs: [Vec<Run>; ARENAS] = std::array::from_fn(|_| Vec::new());
        let mut arena = 0;
        macro_rules! merge_arenas {
            ($($name:ident),*) => {$(
                let parts = decoded
                    .iter_mut()
                    .filter_map(|(label, unit, order)| {
                        let unit_rows = std::mem::take(&mut unit.$name);
                        let mut unit_runs = std::mem::take(&mut order[arena]);
                        if unit_rows.is_empty() && unit_runs.is_empty() {
                            return None;
                        }
                        for run in &mut unit_runs {
                            run.unit = *label;
                        }
                        Some((*label, unit_rows, unit_runs))
                    })
                    .collect::<Vec<_>>();
                let (merged, dropped) = prune_and_merge(
                    std::mem::take(&mut last.$name),
                    std::mem::take(&mut self.runs[arena]),
                    &clean,
                    parts,
                )?;
                graph.$name = merged.rows;
                origins.$name = merged.origins;
                runs[arena] = merged.runs;
                stale.$name = dropped.rows;
                stale_origins.$name = dropped.origins;
                stale_runs[arena] = dropped.runs;
                arena += 1;
            )*};
        }
        asm_arenas!(merge_arenas);
        debug_assert_eq!(arena, ARENAS);
        for (ordinal, key) in graph.body_native_keys.iter_mut().enumerate() {
            key.body_ordinal = u32::try_from(ordinal)
                .map_err(|_| malformed("ASM native record index exceeds the u32 range"))?;
        }
        // A row of a decoded unit that equals the row that the same pass
        // emitted for the same record in the last graph is that row.
        // Two rows are equal where they compare equal with floats of equal
        // bits; unbounded faces and withheld records hold no float.
        // Annotation records stay new.
        let mut scratch = Default::default();
        arena = 0;
        macro_rules! reclaim_arena {
            (annotation_records) => {};
            (unbounded_faces) => {
                reclaim_arena!(unbounded_faces, |row, old| row == old)
            };
            (withheld) => {
                reclaim_arena!(withheld, |row, old| row == old)
            };
            (undecoded_procedural_curve_edges) => {
                reclaim_arena!(undecoded_procedural_curve_edges, |row, old| row == old)
            };
            (approximated_procedural_curve_edges) => {
                reclaim_arena!(approximated_procedural_curve_edges, |row, old| {
                    row.edge == old.edge
                        && row.record_index == old.record_index
                        && row.max_residual.to_bits() == old.max_residual.to_bits()
                })
            };
            ($name:ident $(, $same:expr)?) => {
                reclaim(
                    &graph.$name,
                    &mut origins.$name,
                    &runs[arena],
                    &Merged {
                        rows: std::mem::take(&mut stale.$name),
                        origins: std::mem::take(&mut stale_origins.$name),
                        runs: std::mem::take(&mut stale_runs[arena]),
                    },
                    reclaim_arena!(@same $($same)?),
                );
            };
            (@same $same:expr) => { $same };
            (@same) => {
                |row, old| row == old && floats::same_bits(row, old, &mut scratch)
            };
        }
        macro_rules! reclaim_arenas {
            ($($name:ident),*) => {$(
                reclaim_arena!($name);
                arena += 1;
            )*};
        }
        asm_arenas!(reclaim_arenas);
        debug_assert_eq!(arena, ARENAS);
        // The chains of the units that keep their rows, and of the units
        // decoded.
        let held = |slot: &i64| {
            usize::try_from(*slot)
                .ok()
                .and_then(|slot| {
                    self.records
                        .binary_search_by_key(&slot, |record| record.index)
                        .ok()
                })
                .is_some_and(|at| clean.get(self.labels[at]).copied().unwrap_or(false))
        };
        let ChainOrder {
            body_regions,
            shell_faces,
        } = std::mem::take(&mut last.chain_order);
        graph.chain_order.body_regions = body_regions
            .into_iter()
            .filter(|(slot, _)| held(slot))
            .collect();
        graph.chain_order.shell_faces = shell_faces
            .into_iter()
            .filter(|(slot, _)| held(slot))
            .collect();
        for (_, unit, _) in &mut decoded {
            let ChainOrder {
                body_regions,
                shell_faces,
            } = std::mem::take(&mut unit.chain_order);
            graph.chain_order.body_regions.extend(body_regions);
            graph.chain_order.shell_faces.extend(shell_faces);
        }

        // The units of the table.
        self.free = fresh;
        for (label, broken) in broken.iter().enumerate() {
            if *broken && self.units[label].take().is_some() {
                self.free.push(label);
            }
        }
        if self.units.len() < next_label {
            self.units.resize_with(next_label, || None);
        }
        for (label, unit) in units {
            self.units[label] = Some(unit);
        }
        for unit in self.units.iter().flatten() {
            graph.stats.merge(&unit.stats);
        }
        let mut last_records = std::mem::take(&mut self.records).into_iter().enumerate();
        self.records = records
            .iter()
            .map(AsRef::as_ref)
            .zip(&from)
            .map(|(record, &from)| {
                if from == NONE {
                    return Held::of(record);
                }
                last_records
                    .by_ref()
                    .find(|(at, _)| *at == from)
                    .map_or_else(|| Held::of(record), |(_, held)| held)
            })
            .collect();
        self.labels = labels;
        self.runs = runs;
        Ok(Decoded { graph, origins })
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
            units: self
                .units
                .iter()
                .map(|unit| {
                    unit.as_ref().map(|unit| Unit {
                        trace: Rc::clone(&unit.trace),
                        stats: unit.stats.clone(),
                        open: unit.open,
                    })
                })
                .collect(),
            free: self.free.clone(),
            graph: self.graph.as_ref().map(clone_graph),
            runs: self.runs.clone(),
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
