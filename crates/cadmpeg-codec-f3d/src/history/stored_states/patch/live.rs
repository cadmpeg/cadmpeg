// SPDX-License-Identifier: Apache-2.0
//! The records of a state built from the records of the state that the walk
//! decoded right before it.
//!
//! A kept row that is a kept row of the last graph has the record of that
//! row in the records of the last state, where the admission of the record
//! reads no record that changes. The records of the state take those
//! records from the records of the last state. Only the other rows are
//! qualified, transferred and admitted. The records of the last state that
//! the state does not take are those that its step compares.

use cadmpeg_asm::brep::units::{arena_index, DeltaDecoded, Source, StreamUnits};
use cadmpeg_core::decode::{id_from_index, index_from_u32, u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::UnknownRecord;

use crate::geometry_admission::{self, Note, Projection};
use crate::history::stored_states::{prefixed, StateRecords};

use super::{
    within, AllKept, AllMatches, Arena, Arenas, Candidates, DirtyArenas, FastMap, Kept, Qualify,
    ASM_ROW, NONE, NONE_U32,
};

/// The guards under which a [`Topology`] rewrites the ids of a row.
const TOPOLOGY_ROW: [&str; 2] = ["nested topology identities", "identity rewrite sequence"];

/// The guard under which a sequence rewrites the ids of a row.
const SEQUENCE_ROW: [&str; 1] = ["identity rewrite sequence"];

/// What the admission of the records of a state gave, record by record.
#[derive(Default)]
#[cfg_attr(test, derive(Clone, Debug, PartialEq))]
pub(super) struct Admitted {
    /// The projection of each edge.
    pub(super) edges: Vec<Projection>,
    /// The support notes of each procedural curve.
    pub(super) supports: Vec<Vec<Note>>,
}

/// Where the kept rows of one arena of a state take their records from.
struct Layout {
    /// Length of the leading clean identity prefix (`0..prefix` reuse `0..prefix`).
    prefix: usize,
    /// Of each kept row in `prefix..`, its position among the decoded rows;
    /// [`NONE`] where it takes the record of the last state at the position
    /// it reuses.
    tail_at: Vec<usize>,
    /// The positions of the records of the last state that no kept row
    /// takes, in order.
    there: Vec<usize>,
    /// Whether all reused tail entries follow strictly ascending `last` order.
    monotonic_reused: bool,
    /// Whether `tail_at` non-`NONE` entries appear in sequential `0..here.len()` order.
    ordered_here: bool,
    /// Number of decoded rows in `here`.
    here_len: usize,
    /// The number of records of the last state.
    last: usize,
}

impl Layout {
    /// The layout that decodes the kept rows at the positions `here`, in
    /// order, where the last state holds `last` records. None where a kept
    /// row outside `here` reuses no record of the last state, or one that
    /// another kept row reuses.
    fn new<T>(kept: &Kept, here: &[usize], last: &[T]) -> Option<Self> {
        let first_here = here.first().copied().unwrap_or(kept.count);
        let prefix = kept.identity_prefix.min(first_here).min(last.len());
        let tail_kept_len = kept.count - prefix;
        let mut tail_at = Vec::new();
        tail_at.resize(tail_kept_len, NONE);
        let mut ordered_here = true;
        let mut prev_pos = 0_usize;
        for (decoded, &position) in here.iter().enumerate() {
            if decoded > 0 && position <= prev_pos {
                ordered_here = false;
            }
            prev_pos = position;
            let rel = position.checked_sub(prefix)?;
            *tail_at.get_mut(rel)? = decoded;
        }
        let tail_last_len = last.len() - prefix;
        let mut taken = Vec::new();
        taken.resize(tail_last_len, false);
        let mut monotonic_reused = true;
        let mut prev_reused = None::<usize>;
        for (rel, &at) in tail_at.iter().enumerate() {
            if at == NONE {
                let reused = kept.reused(prefix + rel);
                let r_rel = reused.checked_sub(prefix)?;
                if std::mem::replace(taken.get_mut(r_rel)?, true) {
                    return None;
                }
                if prev_reused.is_some_and(|prev| reused <= prev) {
                    monotonic_reused = false;
                }
                prev_reused = Some(reused);
            }
        }
        let there = taken
            .into_iter()
            .enumerate()
            .filter(|(_, taken)| !taken)
            .map(|(r_rel, _)| prefix + r_rel)
            .collect();
        Some(Self {
            prefix,
            tail_at,
            there,
            monotonic_reused,
            ordered_here,
            here_len: here.len(),
            last: last.len(),
        })
    }

    #[inline]
    fn len(&self) -> usize {
        self.prefix + self.tail_at.len()
    }

    #[inline]
    fn at(&self, position: usize) -> usize {
        if position < self.prefix {
            NONE
        } else {
            self.tail_at[position - self.prefix]
        }
    }

    /// The positions of the kept rows that the layout decodes.
    fn here(&self) -> impl Iterator<Item = usize> + '_ {
        let prefix = self.prefix;
        self.tail_at
            .iter()
            .enumerate()
            .filter(|(_, at)| **at != NONE)
            .map(move |(rel, _)| prefix + rel)
    }

    fn candidates(&self) -> Candidates {
        Candidates {
            here: self.here().collect(),
            there: self.there.clone(),
        }
    }

    /// The kept row at `position`, of `decoded` and `last`.
    fn get<'a, T>(&self, decoded: &'a [T], last: &'a [T], kept: &Kept, position: usize) -> &'a T {
        match self.at(position) {
            NONE => &last[kept.reused(position)],
            at => &decoded[at],
        }
    }

    /// The kept rows, of `decoded` and of `last`, and the records of `last`
    /// that they do not take.
    fn assemble<T>(&self, kept: &Kept, decoded: Vec<T>, mut last: Vec<T>) -> (Vec<T>, Vec<T>) {
        if self.prefix == self.last && self.tail_at.is_empty() && self.there.is_empty() {
            return (last, Vec::new());
        }
        if self.monotonic_reused && self.ordered_here && self.there.len() <= 256 {
            let mut here_blocks: Vec<(usize, usize)> = Vec::new();
            let mut rel = 0_usize;
            while rel < self.tail_at.len() {
                if self.tail_at[rel] == NONE {
                    rel += 1;
                } else {
                    let start = self.prefix + rel;
                    let mut count = 1_usize;
                    while rel + count < self.tail_at.len() && self.tail_at[rel + count] != NONE {
                        count += 1;
                    }
                    here_blocks.push((start, count));
                    if here_blocks.len() > 8 {
                        break;
                    }
                    rel += count;
                }
            }
            if here_blocks.len() <= 8 {
                let mut removed = Vec::with_capacity(self.there.len());
                let mut idx = 0_usize;
                let mut shifted = 0_usize;
                while idx < self.there.len() {
                    let start = self.there[idx];
                    let mut end = start + 1;
                    while idx + 1 < self.there.len() && self.there[idx + 1] == end {
                        idx += 1;
                        end += 1;
                    }
                    removed.extend(last.drain(start - shifted..end - shifted));
                    shifted += end - start;
                    idx += 1;
                }
                if self.here_len > 0 {
                    let mut decoded_iter = decoded.into_iter();
                    for (ins_pos, count) in here_blocks {
                        if ins_pos == last.len() {
                            last.extend(decoded_iter.by_ref().take(count));
                        } else {
                            last.splice(ins_pos..ins_pos, decoded_iter.by_ref().take(count));
                        }
                    }
                }
                return (last, removed);
            }
        }
        let mut tail_last = last.drain(self.prefix..).map(Some).collect::<Vec<_>>();
        let mut decoded = decoded.into_iter();
        last.reserve(self.tail_at.len());
        for (rel, &at) in self.tail_at.iter().enumerate() {
            if at == NONE {
                let reused = kept.reused(self.prefix + rel);
                last.extend(tail_last[reused - self.prefix].take());
            } else {
                last.extend(decoded.next());
            }
        }
        let removed = self
            .there
            .iter()
            .filter_map(|&position| tail_last[position - self.prefix].take())
            .collect();
        (last, removed)
    }

    /// The records of the last state that [`Self::assemble`] took into
    /// `rows` and left in `removed`.
    fn restore<T>(&self, kept: &Kept, mut rows: Vec<T>, removed: Vec<T>) -> Option<Vec<T>> {
        if self.prefix == self.last && self.tail_at.is_empty() && removed.is_empty() {
            return Some(rows);
        }
        let tail_rows = rows.drain(self.prefix..);
        let mut tail_last: Vec<Option<T>> = Vec::new();
        tail_last.resize_with(self.last - self.prefix, || None);
        for (row, (rel, &at)) in tail_rows.zip(self.tail_at.iter().enumerate()) {
            if at == NONE {
                let reused = kept.reused(self.prefix + rel);
                let r_rel = reused.checked_sub(self.prefix)?;
                *tail_last.get_mut(r_rel)? = Some(row);
            }
        }
        for (row, &position) in removed.into_iter().zip(&self.there) {
            let r_rel = position.checked_sub(self.prefix)?;
            *tail_last.get_mut(r_rel)? = Some(row);
        }
        for item in tail_last {
            rows.push(item?);
        }
        Some(rows)
    }
}

/// The positions of the kept rows of one arena that reuse no kept row of
/// the last graph, that `forced` marks, or whose row `refresh` names.
fn fresh(
    arena: &Arena,
    kept: &Kept,
    forced: &[bool],
    refresh: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let mut out = Vec::new();
    for position in 0..kept.count {
        let reused = kept.reused(position);
        let row = kept.row(arena, position);
        if reused == NONE || forced.get(position).copied().unwrap_or(false) || refresh(row) {
            out.push(position);
        }
    }
    out
}

/// Of each node of a graph, the kept position of its row in one arena,
/// where the last fill kept it.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Positions {
    slots: Vec<u32>,
    initialized: bool,
}

impl Positions {
    fn invalidate(&mut self) {
        self.initialized = false;
    }

    fn fill(&mut self, nodes: usize, arena: &Arena, kept: &Kept) {
        if self.slots.len() < nodes {
            self.slots.resize(nodes, u32::MAX);
        }
        let start = if self.initialized {
            kept.identity_prefix
        } else {
            0
        };
        if start < kept.count {
            if let (Some(mut pos_u32), Some(_)) =
                (id_from_index(start), id_from_index(kept.count - 1))
            {
                for position in start..kept.count {
                    let row = kept.row(arena, position);
                    if let Some(&key) = arena.keys.get(row) {
                        if let Some(slot) = self.slots.get_mut(key) {
                            *slot = pos_u32;
                        }
                    }
                    pos_u32 += 1;
                }
            }
        }
        self.initialized = true;
    }

    /// The kept position of the row whose graph node id is `node`.
    #[inline]
    fn find_node(&self, arena: &Arena, kept: &Kept, node: u32) -> Option<usize> {
        if node == NONE_U32 {
            return None;
        }
        let node_idx = index_from_u32(node);
        let raw = *self.slots.get(node_idx)?;
        if raw == u32::MAX {
            return None;
        }
        let position = index_from_u32(raw);
        let row = kept.row_opt(arena, position)?;
        (arena.keys.get(row) == Some(&node_idx)).then_some(position)
    }
}

/// The positions that the build of the records of a state looks up.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Lookup {
    curves: Positions,
    surfaces: Positions,
    vertices: Positions,
    points: Positions,
}

impl Lookup {
    pub(super) fn invalidate(&mut self) {
        self.curves.invalidate();
        self.surfaces.invalidate();
        self.vertices.invalidate();
        self.points.invalidate();
    }
}

#[derive(Clone)]
enum StatedNodes {
    One(usize),
    Many(Vec<usize>),
}

/// Incremental ref-count tracker for one procedural family (`Curve` or
/// `Surface`) replacing per-state full `HashMap`/`HashSet` rebuilds in `admits`.
#[derive(Default, Clone)]
struct CarrierTracker {
    stated: FastMap<Box<str>, StatedNodes>,
    proc_counts: FastMap<Box<str>, u32>,
    proc_dups: usize,
    proc_owners: FastMap<Box<str>, usize>,
}

impl CarrierTracker {
    fn clear(&mut self) {
        self.stated.clear();
        self.proc_counts.clear();
        self.proc_dups = 0;
        self.proc_owners.clear();
    }

    fn add_stated(&mut self, id: &str, carrier_node: usize) {
        if let Some(entry) = self.stated.get_mut(id) {
            match entry {
                StatedNodes::One(first) => {
                    let first = *first;
                    *entry = StatedNodes::Many(vec![first, carrier_node]);
                }
                StatedNodes::Many(list) => {
                    list.push(carrier_node);
                }
            }
        } else {
            self.stated
                .insert(id.into(), StatedNodes::One(carrier_node));
        }
    }

    fn remove_stated(&mut self, id: &str, carrier_node: usize) {
        let Some(entry) = self.stated.get_mut(id) else {
            return;
        };
        match entry {
            StatedNodes::One(first) => {
                if *first == carrier_node {
                    self.stated.remove(id);
                }
            }
            StatedNodes::Many(list) => {
                if let Some(pos) = list.iter().position(|&n| n == carrier_node) {
                    list.swap_remove(pos);
                }
                if list.len() == 1 {
                    let only = list[0];
                    *entry = StatedNodes::One(only);
                } else if list.is_empty() {
                    self.stated.remove(id);
                }
            }
        }
    }

    fn add_proc(&mut self, id: &str, owner_node: usize) {
        let count = self.proc_counts.entry(id.into()).or_default();
        *count += 1;
        if *count == 2 {
            self.proc_dups += 1;
        }
        self.proc_owners.insert(id.into(), owner_node);
    }

    fn remove_proc(&mut self, id: &str) {
        if let Some(count) = self.proc_counts.get_mut(id) {
            if *count == 2 {
                self.proc_dups -= 1;
            }
            *count -= 1;
            if *count == 0 {
                self.proc_counts.remove(id);
                self.proc_owners.remove(id);
            }
        }
    }

    fn stated_matches(&self, id: &str, expected_owner: usize) -> bool {
        match self.stated.get(id) {
            None => true,
            Some(StatedNodes::One(node)) => *node == expected_owner,
            Some(StatedNodes::Many(_)) => false,
        }
    }
}

/// Persistent incremental procedural attachment validator across consecutive
/// states.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct AdmitsTracker {
    valid: bool,
    curves: CarrierTracker,
    surfaces: CarrierTracker,
}

impl AdmitsTracker {
    pub(super) fn invalidate(&mut self) {
        self.valid = false;
    }

    fn seed_from_prior(&mut self, prior: &Topology, arenas: &Arenas) {
        self.curves.clear();
        for (pos, curve) in prior.curves.iter().enumerate() {
            if let Some(id) = curve.geometry.procedural_construction() {
                self.curves
                    .add_stated(id.as_str(), arenas.curves.kept_nodes[pos]);
            }
        }
        for (pos, proc_curve) in prior.procedural_curves.iter().enumerate() {
            self.curves.add_proc(
                proc_curve.id.as_str(),
                arenas.procedural_curves.kept_nodes[pos],
            );
        }

        self.surfaces.clear();
        for (pos, surface) in prior.surfaces.iter().enumerate() {
            if let Some(id) = surface.geometry.procedural_construction() {
                self.surfaces
                    .add_stated(id.as_str(), arenas.surfaces.kept_nodes[pos]);
            }
        }
        for (pos, proc_surface) in prior.procedural_surfaces.iter().enumerate() {
            self.surfaces.add_proc(
                proc_surface.id.as_str(),
                arenas.procedural_surfaces.kept_nodes[pos],
            );
        }
    }
}

macro_rules! arenas {
    (
        entities { $($entity:ident: $entity_type:ty,)* }
        procedurals { $($procedural:ident: $procedural_type:ty,)* }
    ) => {
        /// The layout of each arena of a state.
        struct Layouts {
            $($entity: Layout,)*
            $($procedural: Layout,)*
            unknowns: Layout,
        }

        /// The rows of a state that it decodes, arena by arena.
        struct Rows {
            $($entity: Vec<$entity_type>,)*
            $($procedural: Vec<$procedural_type>,)*
            unknowns: Vec<UnknownRecord>,
        }

        /// The records of the last state that a state does not take.
        pub(super) struct Removed {
            pub(super) records: Topology,
            unknowns: Vec<UnknownRecord>,
        }

        impl Layouts {
            /// The layouts that decode the candidates `dirty` and the
            /// unknowns `unknowns`, where `last` holds the records of the
            /// last state.
            fn new(
                kept: &AllKept,
                dirty: &DirtyArenas,
                unknowns: &[usize],
                last: &StateRecords,
            ) -> Option<Self> {
                Some(Self {
                    $($entity: Layout::new(&kept.$entity, &dirty.$entity.here, &last.records.$entity)?,)*
                    $($procedural: Layout::new(&kept.$procedural, &dirty.$procedural.here, &last.records.$procedural)?,)*
                    unknowns: Layout::new(&kept.unknowns, unknowns, &last.unknowns)?,
                })
            }

            fn candidates(&self, dirty: &mut DirtyArenas) {
                $(dirty.$entity = self.$entity.candidates();)*
                $(dirty.$procedural = self.$procedural.candidates();)*
            }

            /// The number of kept records of each arena of a [`Topology`].
            fn counts(&self) -> impl Iterator<Item = usize> + '_ {
                [$(self.$entity.len(),)* $(self.$procedural.len(),)*].into_iter()
            }

            /// The records of the last state that `records`, `unknowns` and
            /// `removed` took.
            fn restore(
                &self,
                kept: &AllKept,
                mut records: Topology,
                unknowns: Vec<UnknownRecord>,
                mut removed: Removed,
            ) -> Option<(Topology, Vec<UnknownRecord>)> {
                let mut last = Topology::default();
                $(last.$entity = self.$entity.restore(
                    &kept.$entity,
                    std::mem::take(&mut records.$entity),
                    std::mem::take(&mut removed.records.$entity),
                )?;)*
                $(last.$procedural = self.$procedural.restore(
                    &kept.$procedural,
                    std::mem::take(&mut records.$procedural),
                    std::mem::take(&mut removed.records.$procedural),
                )?;)*
                let unknowns = self.unknowns.restore(&kept.unknowns, unknowns, removed.unknowns)?;
                Some((last, unknowns))
            }
        }

        impl Rows {
            /// The rows that `layouts` decodes, read directly from
            /// `delta.new_rows` when `origin == NEW` and materializing rare
            /// newly-selected clean units on demand.
            fn decode(
                ctx: &DecodeContext<'_>,
                qualify: &mut Qualify<'_>,
                src: (
                    &StreamUnits,
                    &DeltaDecoded,
                    &AllMatches,
                    &[&cadmpeg_asm::sab::Record],
                    Source<'_, '_>,
                ),
                arenas: &Arenas,
                kept: &AllKept,
                layouts: &Layouts,
            ) -> Result<Self, CodecError> {
                let (units, delta, matches, table, source) = src;
                let mut needed_units = Vec::<u32>::new();
                let mut collect_clean = |arena_idx: usize, row: usize| -> Result<(), CodecError> {
                    let (unit, _) = units.unit_for_row(arena_idx, row).ok_or_else(|| {
                        CodecError::malformed("a clean ASM row maps to no live unit")
                    })?;
                    needed_units.push(unit);
                    Ok(())
                };
                $(
                    for position in layouts.$entity.here() {
                        let row = kept.$entity.row(&arenas.$entity, position);
                        if matches.$entity.sparse_index(row).is_none() {
                            let idx = const { arena_index(stringify!($entity)).unwrap() };
                            collect_clean(idx, row)?;
                        }
                    }
                )*
                $(
                    for position in layouts.$procedural.here() {
                        let row = kept.$procedural.row(&arenas.$procedural, position);
                        if matches.$procedural.sparse_index(row).is_none() {
                            let idx = const { arena_index(stringify!($procedural)).unwrap() };
                            collect_clean(idx, row)?;
                        }
                    }
                )*
                for position in layouts.unknowns.here() {
                    let row = kept.unknowns.row(&arenas.unknowns, position);
                    if matches.unknowns.sparse_index(row).is_none() {
                        let idx = const { arena_index("unknowns").unwrap() };
                        collect_clean(idx, row)?;
                    }
                }
                needed_units.sort_unstable();
                needed_units.dedup();
                let materialized = if needed_units.is_empty() {
                    None
                } else {
                    Some(units.materialize_units(ctx, &needed_units, table, source)?)
                };
                within(ctx, &ASM_ROW, || {
                    Ok(Self {
                        $($entity: layouts.$entity.here()
                            .map(|position| {
                                let row = kept.$entity.row(&arenas.$entity, position);
                                let value = match matches.$entity.sparse_index(row) {
                                    Some(sparse) => delta.new_rows.$entity[sparse].clone(),
                                    None => {
                                        let idx = const { arena_index(stringify!($entity)).unwrap() };
                                        let (unit, local) = units
                                            .unit_for_row(idx, row)
                                            .ok_or_else(|| CodecError::malformed("a clean ASM row maps to no live unit"))?;
                                        let mat = materialized
                                            .as_ref()
                                            .and_then(|m| m.get(unit))
                                            .ok_or_else(|| CodecError::malformed("missing materialized ASM unit"))?;
                                        mat.$entity[local].clone()
                                    }
                                };
                                qualify.row(ctx, value)
                            })
                            .collect::<Result<_, _>>()?,)*
                        $($procedural: layouts.$procedural.here()
                            .map(|position| {
                                let row = kept.$procedural.row(&arenas.$procedural, position);
                                let value = match matches.$procedural.sparse_index(row) {
                                    Some(sparse) => delta.new_rows.$procedural[sparse].clone(),
                                    None => {
                                        let idx = const { arena_index(stringify!($procedural)).unwrap() };
                                        let (unit, local) = units
                                            .unit_for_row(idx, row)
                                            .ok_or_else(|| CodecError::malformed("a clean ASM row maps to no live unit"))?;
                                        let mat = materialized
                                            .as_ref()
                                            .and_then(|m| m.get(unit))
                                            .ok_or_else(|| CodecError::malformed("missing materialized ASM unit"))?;
                                        mat.$procedural[local].clone()
                                    }
                                };
                                qualify.row(ctx, value).map(|(_, procedural)| procedural)
                            })
                            .collect::<Result<_, _>>()?,)*
                        unknowns: layouts.unknowns.here()
                            .map(|position| {
                                let row = kept.unknowns.row(&arenas.unknowns, position);
                                let value = match matches.unknowns.sparse_index(row) {
                                    Some(sparse) => delta.new_rows.unknowns[sparse].clone(),
                                    None => {
                                        let idx = const { arena_index("unknowns").unwrap() };
                                        let (unit, local) = units
                                            .unit_for_row(idx, row)
                                            .ok_or_else(|| CodecError::malformed("a clean ASM row maps to no live unit"))?;
                                        let mat = materialized
                                            .as_ref()
                                            .and_then(|m| m.get(unit))
                                            .ok_or_else(|| CodecError::malformed("missing materialized ASM unit"))?;
                                        mat.unknowns[local].clone()
                                    }
                                };
                                qualify.row(ctx, value)
                            })
                            .collect::<Result<_, _>>()?,
                    })
                })
            }

            /// Rewrites the ids of the rows with `map`, as a [`Topology`]
            /// and a sequence rewrite them.
            fn prefix(
                self,
                ctx: &DecodeContext<'_>,
                map: &mut IdentityMap<'_>,
            ) -> Result<Self, CodecError> {
                Ok(Self {
                    $($entity: self.$entity.into_iter()
                        .map(|row| within(ctx, &TOPOLOGY_ROW, || row.rewrite_identities(ctx, map)))
                        .collect::<Result<_, _>>()?,)*
                    $($procedural: self.$procedural.into_iter()
                        .map(|row| within(ctx, &TOPOLOGY_ROW, || row.rewrite_identities(ctx, map)))
                        .collect::<Result<_, _>>()?,)*
                    unknowns: self.unknowns.into_iter()
                        .map(|row| within(ctx, &SEQUENCE_ROW, || row.rewrite_identities(ctx, map)))
                        .collect::<Result<_, _>>()?,
                })
            }

            /// The kept records of the state, taking the records of `last`
            /// that they reuse, and the records of `last` that they do not
            /// take.
            fn assemble(
                self,
                layouts: &Layouts,
                kept: &AllKept,
                last: &mut StateRecords,
            ) -> (Topology, Vec<UnknownRecord>, Removed) {
                let mut records = Topology::default();
                let mut removed = Topology::default();
                $(
                    (records.$entity, removed.$entity) = layouts.$entity.assemble(
                        &kept.$entity,
                        self.$entity,
                        std::mem::take(&mut last.records.$entity),
                    );
                )*
                $(
                    (records.$procedural, removed.$procedural) = layouts.$procedural.assemble(
                        &kept.$procedural,
                        self.$procedural,
                        std::mem::take(&mut last.records.$procedural),
                    );
                )*
                let (unknowns, removed_unknowns) = layouts.unknowns.assemble(
                    &kept.unknowns,
                    self.unknowns,
                    std::mem::take(&mut last.unknowns),
                );
                (records, unknowns, Removed { records: removed, unknowns: removed_unknowns })
            }
        }
    };
}
arenas!(
    entities {
        bodies: Body, regions: Region, shells: Shell, faces: Face, loops: Loop,
        coedges: Coedge, edges: Edge, vertices: Vertex, points: Point, surfaces: Surface,
        curves: Curve, pcurves: Pcurve,
    }
    procedurals {
        procedural_surfaces: ProceduralSurface,
        procedural_curves: ProceduralCurve,
    }
);

/// What the records of a state are built from.
pub(super) struct Inputs<'i, 'q> {
    pub(super) ctx: &'i DecodeContext<'i>,
    pub(super) qualify: &'i mut Qualify<'q>,
    /// The identity prefix of the document that the scope reads.
    pub(super) prefix: &'i str,
    pub(super) tolerances: &'i Tolerances,
    pub(super) graph: &'i super::Graph,
    pub(super) arenas: &'i Arenas,
    pub(super) lookup: &'i mut Lookup,
    pub(super) admits_tracker: &'i mut AdmitsTracker,
    pub(super) units: &'i StreamUnits,
    pub(super) delta: &'i DeltaDecoded,
    pub(super) matches: &'i AllMatches,
    pub(super) table: &'i [&'i cadmpeg_asm::sab::Record],
    pub(super) source: Source<'i, 'i>,
    pub(super) kept: &'i AllKept,
    /// The candidates of the state against the last state, which the build
    /// sets to the records it decodes.
    pub(super) dirty: &'i mut DirtyArenas,
    /// The number of kept attributes.
    pub(super) attributes: usize,
}

/// The records of a state built from the records of the last state, and
/// what restores the records of the last state from them.
pub(super) struct Built {
    pub(super) records: Topology,
    pub(super) unknowns: Vec<UnknownRecord>,
    pub(super) notes: Vec<Note>,
    pub(super) projected_ends: usize,
    pub(super) admitted: Admitted,
    pub(super) undo: Undo,
}

/// What restores the records of the last state from the records of a state
/// built from them.
pub(super) struct Undo {
    layouts: Layouts,
    /// The records of the last state without its records and unknowns.
    shell: StateRecords,
    pub(super) removed: Removed,
}

impl Undo {
    /// The records of the last state, from `records` and `unknowns`, the
    /// records of the state built from them.
    pub(super) fn restore(
        self,
        kept: &AllKept,
        records: Topology,
        unknowns: Vec<UnknownRecord>,
    ) -> Option<StateRecords> {
        let Self {
            layouts,
            mut shell,
            removed,
        } = self;
        (shell.records, shell.unknowns) = layouts.restore(kept, records, unknowns, removed)?;
        Some(shell)
    }
}

/// Of each kept procedural record of one arena, the kept position of its
/// owner, where `owner_nodes` maps arena row index to graph node id. None where
/// an owner is not kept or owns two procedural records.
fn owners(
    lookup: &Positions,
    arena: &Arena,
    kept: &Kept,
    procedurals: &Kept,
    proc_arena: &Arena,
    owner_nodes: &[u32],
) -> Option<Vec<usize>> {
    if procedurals.count == 0 {
        return Some(Vec::new());
    }
    let mut owned = Vec::new();
    owned.resize(kept.count, false);
    let mut out = Vec::with_capacity(procedurals.count);
    for row in procedurals.iter_rows(proc_arena) {
        let position = lookup.find_node(arena, kept, owner_nodes[row])?;
        if std::mem::replace(owned.get_mut(position)?, true) {
            return None;
        }
        out.push(position);
    }
    Some(out)
}

/// Of each kept row of an arena, the value of `decoded`, in order, where
/// `layout` decodes it, and otherwise the value of `last` at the record it
/// reuses.
fn carry<T: Clone>(layout: &Layout, kept: &Kept, decoded: Vec<T>, last: &[T]) -> Vec<T> {
    let mut out = Vec::with_capacity(layout.len());
    out.extend_from_slice(&last[..layout.prefix]);
    let mut decoded = decoded.into_iter();
    let mut copy_span: Option<(usize, usize)> = None;
    for (rel, &at) in layout.tail_at.iter().enumerate() {
        if at == NONE {
            let reused = kept.reused(layout.prefix + rel);
            match &mut copy_span {
                Some((_, end)) if *end == reused => {
                    *end += 1;
                }
                _ => {
                    if let Some((start, end)) = copy_span.take() {
                        if let Some(slice) = last.get(start..end) {
                            out.extend_from_slice(slice);
                        }
                    }
                    copy_span = Some((reused, reused + 1));
                }
            }
        } else {
            if let Some((start, end)) = copy_span.take() {
                if let Some(slice) = last.get(start..end) {
                    out.extend_from_slice(slice);
                }
            }
            if let Some(item) = decoded.next() {
                out.push(item);
            }
        }
    }
    if let Some((start, end)) = copy_span {
        if let Some(slice) = last.get(start..end) {
            out.extend_from_slice(slice);
        }
    }
    out
}

/// The records of a state built from `last`, the records of the state that
/// the walk decoded right before it, whose admission gave `admitted`. None,
/// with `last` left as it is, where the records of the state do not follow
/// record by record from those of the last state: the graph holds a subset
/// curve, a procedural record that reuses no kept row attaches to a carrier
/// that the last state holds, or the kept rows do not match the records of
/// the last state. An error leaves `last` as it is.
pub(super) fn build(
    inputs: Inputs<'_, '_>,
    last: &mut Option<StateRecords>,
    admitted: &Admitted,
) -> Result<Option<Built>, CodecError> {
    let Inputs {
        ctx,
        qualify,
        prefix,
        tolerances,
        graph,
        arenas,
        lookup,
        admits_tracker,
        units,
        delta,
        matches,
        table,
        source,
        kept,
        dirty,
        attributes,
    } = inputs;
    let Some(state) = last.as_ref() else {
        return Ok(None);
    };
    let prior = &state.records;
    let subsets = kept
        .procedural_curves
        .iter_rows(&arenas.procedural_curves)
        .any(|row| arenas.procedural_curves.subsets[row]);
    if subsets
        || admitted.edges.len() != prior.edges.len()
        || admitted.supports.len() != prior.procedural_curves.len()
        || !prior.subds.is_empty()
    {
        return Ok(None);
    }

    // A procedural record changes only with its row, except a cache-first
    // spring, whose support check reads other records.
    let candidates = [
        std::mem::replace(
            &mut dirty.procedural_surfaces.here,
            fresh(
                &arenas.procedural_surfaces,
                &kept.procedural_surfaces,
                &[],
                |_| false,
            ),
        ),
        std::mem::replace(
            &mut dirty.procedural_curves.here,
            fresh(
                &arenas.procedural_curves,
                &kept.procedural_curves,
                &[],
                |row| arenas.procedural_curves_cache_first[row],
            ),
        ),
    ];
    let unknowns = fresh(&arenas.unknowns, &kept.unknowns, &[], |_| false);
    let layouts = Layouts::new(kept, dirty, &unknowns, state);
    [dirty.procedural_surfaces.here, dirty.procedural_curves.here] = candidates;
    let Some(layouts) = layouts else {
        return Ok(None);
    };

    let mut rows = Rows::decode(
        ctx,
        qualify,
        (units, delta, matches, table, source),
        arenas,
        kept,
        &layouts,
    )?;
    if !prefix.is_empty() {
        let owned = prefix.to_owned();
        let mut map =
            IdentityMap::bijective_prefix("f3d:", prefix, move |id: &str| Ok(prefixed(&owned, id)))
                .unwrap_or_else(|| IdentityMap::new(|id: &str| Ok(prefixed(prefix, id))));
        rows = rows.prefix(ctx, &mut map)?;
        map.finish()?;
    }

    let nodes = graph.out.len();
    lookup.curves.fill(nodes, &arenas.curves, &kept.curves);
    lookup
        .surfaces
        .fill(nodes, &arenas.surfaces, &kept.surfaces);
    lookup
        .vertices
        .fill(nodes, &arenas.vertices, &kept.vertices);
    lookup.points.fill(nodes, &arenas.points, &kept.points);

    // Each procedural record attaches to its owner as the transfer attaches
    // it. A decoded owner takes it again; a record of the last state holds
    // it already.
    let unowned = || CodecError::malformed("an F3D procedural record has no unique owner");
    let curve_owners = owners(
        &lookup.curves,
        &arenas.curves,
        &kept.curves,
        &kept.procedural_curves,
        &arenas.procedural_curves,
        &arenas.procedural_curves_owner_node,
    )
    .ok_or_else(unowned)?;
    let surface_owners = owners(
        &lookup.surfaces,
        &arenas.surfaces,
        &kept.surfaces,
        &kept.procedural_surfaces,
        &arenas.procedural_surfaces,
        &arenas.procedural_surfaces_owner_node,
    )
    .ok_or_else(unowned)?;
    let attach_error = |error: cadmpeg_ir::document::ProceduralCarrierError| {
        CodecError::malformed(error.to_string())
    };
    for (position, &owner) in curve_owners.iter().enumerate() {
        let at = layouts.curves.at(owner);
        if at == NONE {
            if kept.procedural_curves.reused(position) == NONE {
                return Ok(None);
            }
            continue;
        }
        let procedural = layouts
            .procedural_curves
            .get(
                &rows.procedural_curves,
                &prior.procedural_curves,
                &kept.procedural_curves,
                position,
            )
            .clone();
        let mut alone = Topology::default();
        alone.curves.push(rows.curves[at].clone());
        let owner = rows.curves[at].id.clone();
        alone
            .add_procedural_curve(&owner, procedural)
            .map_err(attach_error)?;
        rows.curves[at] = alone.curves.swap_remove(0);
    }
    for (position, &owner) in surface_owners.iter().enumerate() {
        let at = layouts.surfaces.at(owner);
        if at == NONE {
            if kept.procedural_surfaces.reused(position) == NONE {
                return Ok(None);
            }
            continue;
        }
        let procedural = layouts
            .procedural_surfaces
            .get(
                &rows.procedural_surfaces,
                &prior.procedural_surfaces,
                &kept.procedural_surfaces,
                position,
            )
            .clone();
        let mut alone = Topology::default();
        alone.surfaces.push(rows.surfaces[at].clone());
        let owner = rows.surfaces[at].id.clone();
        alone
            .add_procedural_surface(&owner, procedural)
            .map_err(attach_error)?;
        rows.surfaces[at] = alone.surfaces.swap_remove(0);
    }

    if !admits_tracker.valid {
        admits_tracker.seed_from_prior(prior, arenas);
    }
    admits_tracker.valid = false;

    for &pos in &layouts.curves.there {
        if let Some(id) = prior.curves[pos].geometry.procedural_construction() {
            admits_tracker
                .curves
                .remove_stated(id.as_str(), arenas.curves.kept_nodes[pos]);
        }
    }
    for pos in layouts.curves.here() {
        let curve = &rows.curves[layouts.curves.at(pos)];
        if let Some(id) = curve.geometry.procedural_construction() {
            let carrier_node = arenas.curves.keys[kept.curves.row(&arenas.curves, pos)];
            admits_tracker.curves.add_stated(id.as_str(), carrier_node);
        }
    }
    for &pos in &layouts.procedural_curves.there {
        admits_tracker
            .curves
            .remove_proc(prior.procedural_curves[pos].id.as_str());
    }
    for pos in layouts.procedural_curves.here() {
        let proc_curve = &rows.procedural_curves[layouts.procedural_curves.at(pos)];
        let owner_node = arenas.curves.keys[kept.curves.row(&arenas.curves, curve_owners[pos])];
        admits_tracker
            .curves
            .add_proc(proc_curve.id.as_str(), owner_node);
    }

    for &pos in &layouts.surfaces.there {
        if let Some(id) = prior.surfaces[pos].geometry.procedural_construction() {
            admits_tracker
                .surfaces
                .remove_stated(id.as_str(), arenas.surfaces.kept_nodes[pos]);
        }
    }
    for pos in layouts.surfaces.here() {
        let surface = &rows.surfaces[layouts.surfaces.at(pos)];
        if let Some(id) = surface.geometry.procedural_construction() {
            let carrier_node = arenas.surfaces.keys[kept.surfaces.row(&arenas.surfaces, pos)];
            admits_tracker
                .surfaces
                .add_stated(id.as_str(), carrier_node);
        }
    }
    for &pos in &layouts.procedural_surfaces.there {
        admits_tracker
            .surfaces
            .remove_proc(prior.procedural_surfaces[pos].id.as_str());
    }
    for pos in layouts.procedural_surfaces.here() {
        let proc_surface = &rows.procedural_surfaces[layouts.procedural_surfaces.at(pos)];
        let owner_node =
            arenas.surfaces.keys[kept.surfaces.row(&arenas.surfaces, surface_owners[pos])];
        admits_tracker
            .surfaces
            .add_proc(proc_surface.id.as_str(), owner_node);
    }

    let curves_attach = admits_tracker.curves.proc_dups == 0
        && layouts.procedural_curves.here().all(|pos| {
            let id = rows.procedural_curves[layouts.procedural_curves.at(pos)]
                .id
                .as_str();
            let owner_node = arenas.curves.keys[kept.curves.row(&arenas.curves, curve_owners[pos])];
            admits_tracker.curves.stated_matches(id, owner_node)
        })
        && layouts.curves.here().all(|pos| {
            let Some(id) = rows.curves[layouts.curves.at(pos)]
                .geometry
                .procedural_construction()
            else {
                return true;
            };
            admits_tracker
                .curves
                .proc_owners
                .get(id.as_str())
                .is_none_or(|&expected_owner| {
                    admits_tracker
                        .curves
                        .stated_matches(id.as_str(), expected_owner)
                })
        });
    let surfaces_attach = admits_tracker.surfaces.proc_dups == 0
        && layouts.procedural_surfaces.here().all(|pos| {
            let id = rows.procedural_surfaces[layouts.procedural_surfaces.at(pos)]
                .id
                .as_str();
            let owner_node =
                arenas.surfaces.keys[kept.surfaces.row(&arenas.surfaces, surface_owners[pos])];
            admits_tracker.surfaces.stated_matches(id, owner_node)
        })
        && layouts.surfaces.here().all(|pos| {
            let Some(id) = rows.surfaces[layouts.surfaces.at(pos)]
                .geometry
                .procedural_construction()
            else {
                return true;
            };
            admits_tracker
                .surfaces
                .proc_owners
                .get(id.as_str())
                .is_none_or(|&expected_owner| {
                    admits_tracker
                        .surfaces
                        .stated_matches(id.as_str(), expected_owner)
                })
        });
    if !(curves_attach && surfaces_attach) {
        return Err(CodecError::malformed(
            "an F3D procedural construction is stated by another carrier",
        ));
    }
    admits_tracker.valid = true;

    // Each decoded edge projects its endpoints onto its line.
    let linear = tolerances.linear.get();
    let mut projections = Vec::with_capacity(rows.edges.len());
    let mut edges = std::mem::take(&mut rows.edges);
    for position in layouts.edges.here() {
        let refs = arenas.edge_refs[kept.edges.row(&arenas.edges, position)];
        let line = lookup
            .curves
            .find_node(&arenas.curves, &kept.curves, refs.curve)
            .and_then(|at| {
                geometry_admission::line(layouts.curves.get(
                    &rows.curves,
                    &prior.curves,
                    &kept.curves,
                    at,
                ))
            });
        let end = |node: u32| {
            let at = lookup
                .vertices
                .find_node(&arenas.vertices, &kept.vertices, node)?;
            let vertex = layouts
                .vertices
                .get(&rows.vertices, &prior.vertices, &kept.vertices, at);
            let point_node = arenas.vertex_points[kept.vertices.row(&arenas.vertices, at)];
            let point = lookup
                .points
                .find_node(&arenas.points, &kept.points, point_node)
                .map(|at| {
                    layouts
                        .points
                        .get(&rows.points, &prior.points, &kept.points, at)
                });
            Some((vertex, point))
        };
        let ends = if refs.start != NONE_U32 || refs.end != NONE_U32 {
            [end(refs.start), end(refs.end)]
        } else {
            [None, None]
        };
        let edge = &mut edges[layouts.edges.at(position)];
        projections.push(geometry_admission::project_edge(edge, linear, line, ends)?);
    }
    rows.edges = edges;
    let supports = rows
        .procedural_curves
        .iter()
        .map(|curve| {
            let mut notes = Vec::new();
            geometry_admission::support_notes(curve, &mut notes);
            notes
        })
        .collect::<Vec<_>>();

    let count = layouts
        .counts()
        .chain([attributes])
        .try_fold(0_u64, |total, count| {
            total
                .checked_add(u64_from_index(count))
                .ok_or_else(|| CodecError::malformed("ASM entity count overflows u64"))
        })?;
    ctx.charge_entities(count, "admit ASM entities")?;

    let admission = Admitted {
        edges: carry(&layouts.edges, &kept.edges, projections, &admitted.edges),
        supports: carry(
            &layouts.procedural_curves,
            &kept.procedural_curves,
            supports,
            &admitted.supports,
        ),
    };
    let Some(mut shell) = last.take() else {
        return Ok(None);
    };
    let (mut records, unknowns, removed) = rows.assemble(&layouts, kept, &mut shell);
    layouts.candidates(dirty);
    let undo = Undo {
        layouts,
        shell,
        removed,
    };

    // The support checks of the cache-first springs read the records as the
    // model admission reads them.
    let mut replaced = Vec::new();
    if records
        .procedural_curves
        .iter()
        .any(geometry_admission::cache_first)
    {
        let mut ir = CadIr::empty();
        ir.tolerances = *tolerances;
        ir.geometry = records;
        let checked = geometry_admission::spring_supports(ctx, &ir);
        records = std::mem::take(&mut ir.geometry);
        match checked {
            Ok(replacements) => {
                for (slot, replacement) in replacements {
                    records.procedural_curves[slot]
                        .replace_definition(ProceduralCurveDefinition::Spring(replacement));
                    replaced.push(slot);
                }
            }
            Err(error) => {
                *last = undo.restore(kept, records, unknowns);
                return Err(error);
            }
        }
    }

    let mut notes = Vec::new();
    let mut projected_ends = 0;
    for projection in &admission.edges {
        projected_ends += projection.projected;
        notes.extend(projection.notes.iter().cloned());
    }
    notes.extend(admission.supports.iter().flatten().cloned());
    notes.extend(replaced.into_iter().map(|slot| Note::SpringPcurve {
        curve: records.procedural_curves[slot].id.as_str().to_owned(),
    }));
    Ok(Some(Built {
        records,
        unknowns,
        notes,
        projected_ends,
        admitted: admission,
        undo,
    }))
}
