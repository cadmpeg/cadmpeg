// SPDX-License-Identifier: Apache-2.0
//! Dense record-table index, per-record flags, reachability bitsets,
//! generation-stamped cycle marks, and entity identity cache for `decode_graph`.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{AdmittedPrefix, Identity};

use super::geometry::is_stream_delimiter;
use crate::fast_hash::FastMap;
use crate::ids::IdFormat;
use crate::sab::{Record, TokenSlice};

pub(super) const NONE_POS: u32 = u32::MAX;

#[inline]
pub(super) fn u32_to_usize(value: u32) -> usize {
    match usize::try_from(value) {
        Ok(v) => v,
        Err(_) => usize::MAX,
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecordKind {
    Body,
    RegionOrLump,
    Shell,
    Subshell,
    Wire,
    Face,
    Loop,
    Coedge,
    TCoedge,
    Edge,
    TEdge,
    Vertex,
    TVertex,
    Point,
    Plane,
    Cone,
    Sphere,
    Torus,
    Straight,
    Ellipse,
    DegenerateCurve,
    Spline,
    Intcurve,
    Pcurve,
    MeshSurface,
    AsmHeader,
    Transform,
    Other,
}

impl RecordKind {
    #[inline]
    pub(super) fn from_head(head: &str) -> Self {
        match head {
            "body" => Self::Body,
            "region" | "lump" => Self::RegionOrLump,
            "shell" => Self::Shell,
            "subshell" => Self::Subshell,
            "wire" => Self::Wire,
            "face" => Self::Face,
            "loop" => Self::Loop,
            "coedge" => Self::Coedge,
            "tcoedge" => Self::TCoedge,
            "edge" => Self::Edge,
            "tedge" => Self::TEdge,
            "vertex" => Self::Vertex,
            "tvertex" => Self::TVertex,
            "point" => Self::Point,
            "plane" => Self::Plane,
            "cone" => Self::Cone,
            "sphere" => Self::Sphere,
            "torus" => Self::Torus,
            "straight" => Self::Straight,
            "ellipse" => Self::Ellipse,
            "degenerate_curve" => Self::DegenerateCurve,
            "spline" => Self::Spline,
            "intcurve" => Self::Intcurve,
            "pcurve" => Self::Pcurve,
            "mesh_surface" => Self::MeshSurface,
            "asmheader" => Self::AsmHeader,
            "transform" => Self::Transform,
            _ => Self::Other,
        }
    }

    #[inline]
    pub(super) fn is_edge(self) -> bool {
        matches!(self, Self::Edge | Self::TEdge)
    }

    #[inline]
    pub(super) fn is_coedge(self) -> bool {
        matches!(self, Self::Coedge | Self::TCoedge)
    }

    #[inline]
    pub(super) fn is_vertex(self) -> bool {
        matches!(self, Self::Vertex | Self::TVertex)
    }

    #[inline]
    pub(super) fn is_analytic_surface(self) -> bool {
        matches!(self, Self::Plane | Self::Cone | Self::Sphere | Self::Torus)
    }

    #[inline]
    pub(super) fn is_analytic_curve(self) -> bool {
        matches!(self, Self::Straight | Self::Ellipse | Self::DegenerateCurve)
    }
}

pub(super) const FLAG_HAS_SUBTYPE_OPEN: u8 = TokenSlice::FLAG_HAS_SUBTYPE_OPEN;
pub(super) const FLAG_HAS_BSPLINE_MARKER: u8 = TokenSlice::FLAG_HAS_BSPLINE_MARKER;
pub(super) const FLAG_HAS_PAYLOAD_IDENT: u8 = TokenSlice::FLAG_HAS_PAYLOAD_IDENT;
pub(super) const FLAG_ENDS_WITH_ATTRIB: u8 = 1 << 3;
pub(super) const FLAG_IS_DELIMITER: u8 = 1 << 4;
pub(super) const FLAG_EMPTY_HEAD: u8 = 1 << 5;

const TOKEN_MASK: u8 = FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER | FLAG_HAS_PAYLOAD_IDENT;
const SMALL_SORTED_LEN: usize = 32;

#[inline]
pub(super) fn record_flags(record: &Record) -> u8 {
    let mut flag = record.tokens.flags() & TOKEN_MASK;
    if record.is_attribute() {
        flag |= FLAG_ENDS_WITH_ATTRIB;
    }
    if is_stream_delimiter(&record.name) {
        flag |= FLAG_IS_DELIMITER;
    }
    if record.head().is_empty() {
        flag |= FLAG_EMPTY_HEAD;
    }
    flag
}

pub(super) enum RecordLookup {
    SmallSorted(Vec<(i64, u32)>),
    Dense(Vec<u32>),
    Sparse(FastMap<i64, u32>),
}

impl RecordLookup {
    #[inline]
    pub(super) fn pos_of(&self, index: i64) -> Option<usize> {
        let idx = usize::try_from(index).ok()?;
        match self {
            Self::SmallSorted(entries) => entries
                .binary_search_by_key(&index, |&(k, _)| k)
                .ok()
                .and_then(|pos| entries.get(pos).map(|entry| u32_to_usize(entry.1))),
            Self::Dense(table) => {
                let p = *table.get(idx)?;
                (p != NONE_POS).then(|| u32_to_usize(p))
            }
            Self::Sparse(map) => map.get(&index).map(|&p| u32_to_usize(p)),
        }
    }
}

pub(super) struct RecordTableView {
    pub(super) indices: Vec<i64>,
    pub(super) kinds: Vec<RecordKind>,
    pub(super) flags: Vec<u8>,
    pub(super) lookup: RecordLookup,
    pub(super) has_duplicates: bool,
    pub(super) duplicate_count: usize,
    pub(super) is_sorted_by_index: bool,
    pub(super) analytic_carriers: Vec<usize>,
    pub(super) faces: Vec<usize>,
    pub(super) shells: Vec<usize>,
    pub(super) subshells: Vec<usize>,
    pub(super) containers: Vec<usize>,
    pub(super) edges: Vec<usize>,
    pub(super) attribs: Vec<usize>,
}

impl RecordTableView {
    pub(super) fn new(
        ctx: Option<&DecodeContext<'_>>,
        records: &[impl AsRef<Record>],
    ) -> Result<Self, CodecError> {
        let len = records.len();
        let mut indices = Vec::new();
        let mut kinds = Vec::new();
        let mut flags = Vec::new();
        if indices.try_reserve_exact(len).is_err()
            || kinds.try_reserve_exact(len).is_err()
            || flags.try_reserve_exact(len).is_err()
        {
            return Err(CodecError::malformed(
                "ASM record table metadata allocation failed",
            ));
        }
        let mut analytic_carriers = Vec::new();
        let mut faces = Vec::new();
        let mut shells = Vec::new();
        let mut subshells = Vec::new();
        let mut containers = Vec::new();
        let mut edges = Vec::new();
        let mut attribs = Vec::new();

        let mut max_nonneg_index: Option<usize> = None;
        let mut prev_index: Option<i64> = None;
        let mut is_sorted_by_index = true;

        for (pos, raw) in records.iter().enumerate() {
            let record = raw.as_ref();
            let index = i64::try_from(record.index)
                .map_err(|_| CodecError::malformed("ASM record index exceeds the i64 range"))?;
            if let Some(prev) = prev_index {
                if index <= prev {
                    is_sorted_by_index = false;
                }
            }
            prev_index = Some(index);
            if let Ok(u) = usize::try_from(index) {
                max_nonneg_index = Some(match max_nonneg_index {
                    Some(cur) => cur.max(u),
                    None => u,
                });
            }

            let head = record.head();
            let kind = RecordKind::from_head(head);
            if record.is_attribute() {
                attribs.push(pos);
            }

            match kind {
                RecordKind::Plane
                | RecordKind::Cone
                | RecordKind::Sphere
                | RecordKind::Torus
                | RecordKind::Straight
                | RecordKind::Ellipse
                | RecordKind::DegenerateCurve => analytic_carriers.push(pos),
                RecordKind::Face => faces.push(pos),
                RecordKind::Shell => shells.push(pos),
                RecordKind::Subshell => subshells.push(pos),
                RecordKind::RegionOrLump | RecordKind::Body => containers.push(pos),
                RecordKind::Edge | RecordKind::TEdge => edges.push(pos),
                _ => {}
            }

            indices.push(index);
            kinds.push(kind);
            flags.push(record_flags(record));
        }

        let dense_limit = len.checked_mul(4).map(|scaled| scaled.max(1024));
        let mut has_duplicates = false;
        let mut duplicate_count = 0_usize;
        let lookup = if len <= SMALL_SORTED_LEN {
            let mut entries: Vec<(i64, u32)> = Vec::new();
            entries
                .try_reserve_exact(len)
                .map_err(|_| CodecError::malformed("ASM record lookup allocation failed"))?;
            for (pos, &idx) in indices.iter().enumerate() {
                let pos_u32 = u32::try_from(pos)
                    .map_err(|_| CodecError::malformed("ASM record count exceeds the u32 range"))?;
                entries.push((idx, pos_u32));
            }
            entries.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut write = 0_usize;
            for read in 0..entries.len() {
                let Some(&entry) = entries.get(read) else {
                    break;
                };
                let prev = write.checked_sub(1);
                if let Some(prev) = prev.filter(|&p| entries.get(p).is_some_and(|e| e.0 == entry.0))
                {
                    has_duplicates = true;
                    duplicate_count = duplicate_count.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("ASM duplicate record count overflows usize")
                    })?;
                    if let Some(slot) = entries.get_mut(prev) {
                        *slot = entry;
                    }
                } else {
                    if let Some(slot) = entries.get_mut(write) {
                        *slot = entry;
                    }
                    write = write.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("ASM record table length overflows usize")
                    })?;
                }
            }
            entries.truncate(write);
            RecordLookup::SmallSorted(entries)
        } else {
            match (max_nonneg_index, dense_limit) {
                (None, _) => RecordLookup::Dense(Vec::new()),
                (Some(max_idx), Some(limit)) if max_idx <= limit => {
                    let dense_len = max_idx.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("ASM record table length overflows usize")
                    })?;
                    let mut table = match ctx {
                        Some(ctx) => {
                            ctx.alloc_filled(dense_len, NONE_POS, "index ASM record table")?
                        }
                        None => {
                            let mut v = Vec::new();
                            v.try_reserve_exact(dense_len).map_err(|_| {
                                CodecError::malformed("ASM record table allocation failed")
                            })?;
                            v.extend(std::iter::repeat_with(|| NONE_POS).take(dense_len));
                            v
                        }
                    };
                    for (pos, &idx) in indices.iter().enumerate() {
                        if let Ok(slot_idx) = usize::try_from(idx) {
                            let pos_u32 = u32::try_from(pos).map_err(|_| {
                                CodecError::malformed("ASM record count exceeds the u32 range")
                            })?;
                            let Some(slot) = table.get_mut(slot_idx) else {
                                return Err(CodecError::malformed(
                                    "ASM record table slot out of bounds",
                                ));
                            };
                            if *slot != NONE_POS {
                                has_duplicates = true;
                                duplicate_count =
                                    duplicate_count.checked_add(1).ok_or_else(|| {
                                        CodecError::malformed(
                                            "ASM duplicate record count overflows usize",
                                        )
                                    })?;
                            }
                            *slot = pos_u32;
                        }
                    }
                    RecordLookup::Dense(table)
                }
                _ => {
                    let mut map = FastMap::with_capacity_and_hasher(
                        len,
                        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
                    );
                    for (pos, &idx) in indices.iter().enumerate() {
                        let pos_u32 = u32::try_from(pos).map_err(|_| {
                            CodecError::malformed("ASM record count exceeds the u32 range")
                        })?;
                        if map.insert(idx, pos_u32).is_some() {
                            has_duplicates = true;
                            duplicate_count = duplicate_count.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("ASM duplicate record count overflows usize")
                            })?;
                        }
                    }
                    RecordLookup::Sparse(map)
                }
            }
        };

        Ok(Self {
            indices,
            kinds,
            flags,
            lookup,
            has_duplicates,
            duplicate_count,
            is_sorted_by_index,
            analytic_carriers,
            faces,
            shells,
            subshells,
            containers,
            edges,
            attribs,
        })
    }

    #[inline]
    pub(super) fn canon_pos(&self, pos: usize) -> usize {
        if self.has_duplicates {
            match self
                .indices
                .get(pos)
                .and_then(|&index| self.lookup.pos_of(index))
            {
                Some(canon) => canon,
                None => pos,
            }
        } else {
            pos
        }
    }

    #[inline]
    pub(super) fn pos_of(&self, index: i64) -> Option<usize> {
        self.lookup.pos_of(index)
    }
}

pub(super) const R_FACE: u32 = 1 << 0;
pub(super) const R_LOOP: u32 = 1 << 1;
pub(super) const R_COEDGE: u32 = 1 << 2;
pub(super) const R_EDGE: u32 = 1 << 3;
pub(super) const R_VERTEX: u32 = 1 << 4;
pub(super) const R_POINT: u32 = 1 << 5;
pub(super) const R_SURFACE: u32 = 1 << 6;
pub(super) const R_CURVE: u32 = 1 << 7;
pub(super) const R_PCURVE: u32 = 1 << 8;
pub(super) const R_UNKNOWN_SURFACE: u32 = 1 << 9;
pub(super) const R_UNDECODED_CARRIER: u32 = 1 << 10;
pub(super) const R_INWARD_NORMAL: u32 = 1 << 11;
pub(super) const R_CURVE_REVERSED_USE: u32 = 1 << 12;
pub(super) const R_CURVE_FORWARD_USE: u32 = 1 << 13;
pub(super) const R_EMITTED_ENTITY: u32 = 1 << 14;
pub(super) const R_EMITTED_SHELL: u32 = 1 << 15;
pub(super) const R_EMITTED_BODY: u32 = 1 << 16;
pub(super) const R_EMITTED_ATTR: u32 = 1 << 17;
pub(super) const R_EMITTED_UNKNOWN: u32 = 1 << 18;
pub(super) const R_EMITTED_PROC_SURF: u32 = 1 << 19;
pub(super) const R_EMITTED_PROC_CURVE: u32 = 1 << 20;
pub(super) const R_KEPT_TRANSFORM: u32 = 1 << 21;
pub(super) const R_PCURVE_INTCURVE: u32 = 1 << 22;
pub(super) const R_COMPUTED_EDGE_RANGE: u32 = 1 << 23;
pub(super) const R_COEDGE_OWNER_MISMATCH: u32 = 1 << 24;
pub(super) const R_CONSUMED_TOPOLOGY: u32 = 1 << 25;
pub(super) const R_EMITTED_PROC_CURVE_REVERSED: u32 = 1 << 26;

#[derive(Default)]
pub(super) struct ReachCounts {
    pub(super) faces: usize,
    pub(super) loops: usize,
    pub(super) coedges: usize,
    pub(super) edges: usize,
    pub(super) vertices: usize,
    pub(super) points: usize,
    pub(super) surfaces: usize,
    pub(super) curves: usize,
    pub(super) pcurves: usize,
}

pub(super) struct ReachableBits {
    pub(super) neutral: bool,
    pub(super) unit: bool,
    bits: Vec<u32>,
    pub(super) counts: ReachCounts,
    pub(super) cached_unknown_procedural_surfaces: FastMap<i64, Option<f64>>,
    pub(super) approximated_procedural_curves: FastMap<i64, f64>,
    #[cfg(test)]
    pub(super) extra_reach: Option<super::Reachable>,
}

impl ReachableBits {
    pub(super) fn new(view: &RecordTableView, neutral: bool) -> Self {
        Self {
            neutral,
            unit: false,
            bits: std::iter::repeat_with(|| 0_u32)
                .take(view.indices.len())
                .collect(),
            counts: ReachCounts::default(),
            cached_unknown_procedural_surfaces: FastMap::default(),
            approximated_procedural_curves: FastMap::default(),
            #[cfg(test)]
            extra_reach: None,
        }
    }

    #[cfg(test)]
    pub(super) fn from_reachable(view: &RecordTableView, reach: &super::Reachable) -> Self {
        let mut out = Self::new(view, reach.neutral);
        let mark_set = |out: &mut Self, set: &crate::fast_hash::FastSet<i64>, flag: u32| {
            for &idx in set {
                if let Some(pos) = view.pos_of(idx) {
                    out.insert(pos, flag);
                }
            }
        };
        mark_set(&mut out, &reach.faces, R_FACE);
        mark_set(&mut out, &reach.loops, R_LOOP);
        mark_set(&mut out, &reach.coedges, R_COEDGE);
        mark_set(&mut out, &reach.edges, R_EDGE);
        mark_set(&mut out, &reach.vertices, R_VERTEX);
        mark_set(&mut out, &reach.points, R_POINT);
        mark_set(&mut out, &reach.surfaces, R_SURFACE);
        mark_set(&mut out, &reach.curves, R_CURVE);
        mark_set(&mut out, &reach.pcurves, R_PCURVE);
        mark_set(&mut out, &reach.unknown_surface_records, R_UNKNOWN_SURFACE);
        mark_set(&mut out, &reach.undecoded_carriers, R_UNDECODED_CARRIER);
        out.cached_unknown_procedural_surfaces
            .clone_from(&reach.cached_unknown_procedural_surfaces);
        out.approximated_procedural_curves
            .clone_from(&reach.approximated_procedural_curves);
        out.extra_reach = Some(super::Reachable {
            neutral: reach.neutral,
            faces: reach.faces.clone(),
            loops: reach.loops.clone(),
            coedges: reach.coedges.clone(),
            edges: reach.edges.clone(),
            vertices: reach.vertices.clone(),
            points: reach.points.clone(),
            surfaces: reach.surfaces.clone(),
            curves: reach.curves.clone(),
            pcurves: reach.pcurves.clone(),
            unknown_surface_records: reach.unknown_surface_records.clone(),
            cached_unknown_procedural_surfaces: reach.cached_unknown_procedural_surfaces.clone(),
            undecoded_carriers: reach.undecoded_carriers.clone(),
            approximated_procedural_curves: reach.approximated_procedural_curves.clone(),
        });
        out
    }

    #[cfg(test)]
    pub(super) fn sync_to_reachable(&self, view: &RecordTableView, reach: &mut super::Reachable) {
        reach.neutral = self.neutral;
        for (pos, &bits) in self.bits.iter().enumerate() {
            let idx = view.indices[pos];
            if bits & R_FACE != 0 {
                reach.faces.insert(idx);
            }
            if bits & R_LOOP != 0 {
                reach.loops.insert(idx);
            }
            if bits & R_COEDGE != 0 {
                reach.coedges.insert(idx);
            }
            if bits & R_EDGE != 0 {
                reach.edges.insert(idx);
            }
            if bits & R_VERTEX != 0 {
                reach.vertices.insert(idx);
            }
            if bits & R_POINT != 0 {
                reach.points.insert(idx);
            }
            if bits & R_SURFACE != 0 {
                reach.surfaces.insert(idx);
            }
            if bits & R_CURVE != 0 {
                reach.curves.insert(idx);
            }
            if bits & R_PCURVE != 0 {
                reach.pcurves.insert(idx);
            }
            if bits & R_UNKNOWN_SURFACE != 0 {
                reach.unknown_surface_records.insert(idx);
            }
            if bits & R_UNDECODED_CARRIER != 0 {
                reach.undecoded_carriers.insert(idx);
            }
        }
        for (&k, v) in &self.cached_unknown_procedural_surfaces {
            reach.cached_unknown_procedural_surfaces.insert(k, *v);
        }
        for (&k, &v) in &self.approximated_procedural_curves {
            reach.approximated_procedural_curves.insert(k, v);
        }
    }

    #[inline]
    pub(super) fn has_index(&self, view: &RecordTableView, index: i64, flag: u32) -> bool {
        if view.pos_of(index).is_some_and(|p| self.has(p, flag)) {
            return true;
        }
        #[cfg(test)]
        if let Some(extra) = &self.extra_reach {
            return match flag {
                R_FACE => extra.faces.contains(&index),
                R_LOOP => extra.loops.contains(&index),
                R_COEDGE => extra.coedges.contains(&index),
                R_EDGE => extra.edges.contains(&index),
                R_VERTEX => extra.vertices.contains(&index),
                R_POINT => extra.points.contains(&index),
                R_SURFACE => extra.surfaces.contains(&index),
                R_CURVE => extra.curves.contains(&index),
                R_PCURVE => extra.pcurves.contains(&index),
                R_UNKNOWN_SURFACE => extra.unknown_surface_records.contains(&index),
                R_UNDECODED_CARRIER => extra.undecoded_carriers.contains(&index),
                _ => false,
            };
        }
        false
    }

    #[inline]
    pub(super) fn has(&self, canon_pos: usize, flag: u32) -> bool {
        self.bits
            .get(canon_pos)
            .is_some_and(|&bits| (bits & flag) != 0)
    }

    #[inline]
    pub(super) fn bits(&self, canon_pos: usize) -> u32 {
        self.bits.get(canon_pos).copied().unwrap_or(0)
    }

    #[inline]
    pub(super) fn insert(&mut self, canon_pos: usize, flag: u32) -> bool {
        let Some(slot) = self.bits.get_mut(canon_pos) else {
            return false;
        };
        let fresh = (*slot & flag) == 0;
        *slot |= flag;
        fresh
    }

    #[inline]
    fn inc_count_if(count: &mut usize, fresh: bool) {
        if fresh {
            if let Some(next) = count.checked_add(1) {
                *count = next;
            }
        }
    }

    #[inline]
    pub(super) fn mark_face(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_FACE);
        Self::inc_count_if(&mut self.counts.faces, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_loop(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_LOOP);
        Self::inc_count_if(&mut self.counts.loops, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_coedge(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_COEDGE);
        Self::inc_count_if(&mut self.counts.coedges, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_edge(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_EDGE);
        Self::inc_count_if(&mut self.counts.edges, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_vertex(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_VERTEX);
        Self::inc_count_if(&mut self.counts.vertices, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_point(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_POINT);
        Self::inc_count_if(&mut self.counts.points, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_surface(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_SURFACE);
        Self::inc_count_if(&mut self.counts.surfaces, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_unknown_surface(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_UNKNOWN_SURFACE);
        Self::inc_count_if(&mut self.counts.surfaces, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_curve(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_CURVE);
        Self::inc_count_if(&mut self.counts.curves, fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_pcurve(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_PCURVE);
        Self::inc_count_if(&mut self.counts.pcurves, fresh);
        fresh
    }
}

pub(super) struct VisitedMarks {
    marks: Vec<u32>,
    gen: u32,
}

impl VisitedMarks {
    pub(super) fn new(view: &RecordTableView) -> Self {
        Self {
            marks: std::iter::repeat_with(|| 0_u32)
                .take(view.indices.len())
                .collect(),
            gen: 0,
        }
    }

    #[inline]
    pub(super) fn next_epoch(&mut self) {
        cadmpeg_core::collections::next_epoch(&mut self.gen, &mut self.marks);
    }

    #[inline]
    pub(super) fn insert(&mut self, pos: usize) -> bool {
        let Some(slot) = self.marks.get_mut(pos) else {
            return false;
        };
        if *slot == self.gen {
            false
        } else {
            *slot = self.gen;
            true
        }
    }
}

pub(super) struct IdCache {
    prefix: AdmittedPrefix,
    by_pos: Vec<Option<Identity>>,
    overflow: FastMap<i64, Identity>,
}

impl IdCache {
    pub(super) fn new(format: IdFormat, view: &RecordTableView) -> Self {
        Self::new_qualified(format, None, view)
    }

    pub(super) fn new_qualified(
        format: IdFormat,
        namespace: Option<&str>,
        view: &RecordTableView,
    ) -> Self {
        let ns =
            format.qualified_brep_namespace(namespace, &cadmpeg_ir::identity_component!("entity"));
        let prefix = AdmittedPrefix::from_namespace(&ns);
        Self {
            prefix,
            by_pos: std::iter::repeat_with(|| None)
                .take(view.indices.len())
                .collect(),
            overflow: FastMap::default(),
        }
    }

    #[inline]
    fn mint(&self, index: i64) -> Identity {
        Identity::compose_admitted_i64(&self.prefix, index)
    }

    #[inline]
    pub(super) fn for_pos(&mut self, canon_pos: usize, index: i64) -> Identity {
        if canon_pos >= self.by_pos.len() {
            return self.for_raw_index(index);
        }
        if let Some(Some(existing)) = self.by_pos.get(canon_pos) {
            return existing.clone();
        }
        let minted = self.mint(index);
        if let Some(slot) = self.by_pos.get_mut(canon_pos) {
            *slot = Some(minted.clone());
        }
        minted
    }

    #[inline]
    pub(super) fn for_index(&mut self, lookup: &RecordLookup, index: i64) -> Identity {
        if let Some(pos) = lookup.pos_of(index) {
            return self.for_pos(pos, index);
        }
        self.for_raw_index(index)
    }

    #[inline]
    pub(super) fn for_raw_index(&mut self, index: i64) -> Identity {
        if let Some(existing) = self.overflow.get(&index) {
            return existing.clone();
        }
        let minted = self.mint(index);
        self.overflow.insert(index, minted.clone());
        minted
    }
}

pub(super) struct DenseEmit<'a> {
    pub(super) view: &'a RecordTableView,
    pub(super) reach: &'a mut ReachableBits,
    pub(super) visited: &'a mut VisitedMarks,
    pub(super) id_cache: &'a mut IdCache,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sab::Token;
    use crate::test_support::sab::record;

    #[test]
    fn record_lookup_dense_sparse_and_duplicate_indices_match_fastmap() {
        let small_records = vec![
            record(2, "face", vec![Token::Ref(1), Token::Long(7)]),
            record(
                1,
                "edge",
                vec![Token::Ident("marker".into()), Token::Ref(2), Token::Long(9)],
            ),
            record(2, "face", vec![Token::Ref(1), Token::Long(99)]),
        ];
        let small_view = RecordTableView::new(None, &small_records).expect("small view builds");
        assert!(matches!(small_view.lookup, RecordLookup::SmallSorted(_)));
        assert!(small_view.has_duplicates);
        assert!(!small_view.is_sorted_by_index);
        assert_eq!(small_view.canon_pos(0), 2);
        assert_eq!(small_view.canon_pos(1), 1);
        assert_eq!(small_view.canon_pos(2), 2);
        assert_eq!(small_view.pos_of(1), Some(1));
        assert_eq!(small_view.pos_of(2), Some(2));
        assert_eq!(small_view.pos_of(99), None);

        let mut dense_records = vec![
            record(2, "face", vec![Token::Ref(1), Token::Long(7)]),
            record(
                1,
                "edge",
                vec![Token::Ident("marker".into()), Token::Ref(2), Token::Long(9)],
            ),
            record(2, "face", vec![Token::Ref(1), Token::Long(99)]),
        ];
        for idx in 3..40_usize {
            dense_records.push(record(idx, "point", vec![Token::Position([0.0, 0.0, 0.0])]));
        }
        let view = RecordTableView::new(None, &dense_records).expect("dense view builds");
        assert!(matches!(view.lookup, RecordLookup::Dense(_)));
        assert!(view.has_duplicates);
        assert!(!view.is_sorted_by_index);

        let mut expected = FastMap::default();
        for (pos, rec) in dense_records.iter().enumerate() {
            expected.insert(
                i64::try_from(rec.index).expect("index fits i64"),
                (pos, rec),
            );
        }
        assert_eq!(view.canon_pos(0), 2);
        assert_eq!(view.canon_pos(1), 1);
        assert_eq!(view.canon_pos(2), 2);
        for (&idx, &(exp_pos, exp_rec)) in &expected {
            assert_eq!(view.pos_of(idx), Some(exp_pos));
            assert_eq!(view.canon_pos(exp_pos), exp_pos);
            assert_eq!(exp_rec.chunk(0), exp_rec.chunk(0));
            assert_eq!(exp_rec.ref_at(0), exp_rec.ref_at(0));
            assert_eq!(exp_rec.chunk(1), exp_rec.chunk(1));
        }

        assert_eq!(view.flags[0] & FLAG_HAS_PAYLOAD_IDENT, 0);
        assert_ne!(view.flags[1] & FLAG_HAS_PAYLOAD_IDENT, 0);
        assert_eq!(dense_records[0].ref_at(0), Some(1));
        assert_eq!(dense_records[1].ref_at(0), Some(2));
        assert_eq!(dense_records[1].ref_at(1), None);

        let mut sparse_records: Vec<Record> = (0..35_usize)
            .map(|i| record(i * 1000, "body", vec![Token::Ref(100_000)]))
            .collect();
        sparse_records.push(record(100_000, "lump", vec![Token::Ref(0)]));
        let sparse_view = RecordTableView::new(None, &sparse_records).expect("sparse view builds");
        assert!(matches!(sparse_view.lookup, RecordLookup::Sparse(_)));
        assert!(!sparse_view.has_duplicates);
        assert!(sparse_view.is_sorted_by_index);
        assert_eq!(sparse_view.pos_of(0), Some(0));
        assert_eq!(sparse_view.pos_of(100_000), Some(35));
        assert_eq!(sparse_view.pos_of(999), None);
    }

    #[test]
    fn id_cache_new_qualified_matches_qualifier() {
        let format = crate::asm_format!("f3d");
        let records = vec![record(10, "face", vec![]), record(20, "edge", vec![])];
        let view = RecordTableView::new(None, &records).expect("view builds");
        let mut cache = IdCache::new_qualified(format, Some("blob-7"), &view);
        assert_eq!(
            cache.for_pos(0, 10).as_str(),
            "f3d:brep/blob-7/brep:entity#10"
        );
        assert_eq!(
            cache.for_raw_index(99).as_str(),
            "f3d:brep/blob-7/brep:entity#99"
        );
        crate::ids::with_brep_namespace(Some("blob-7"), || {
            let scoped = crate::ids::brep_id!(format, cadmpeg_ir::ids::FaceId, "entity", 10);
            assert_eq!(scoped.as_str(), "f3d:brep/blob-7/brep:entity#10");
        });
    }

    #[test]
    fn duplicate_record_number_reports_a_loss() {
        let records = vec![
            record(5, "point", vec![Token::Position([0.0, 0.0, 0.0])]),
            record(5, "point", vec![Token::Position([1.0, 0.0, 0.0])]),
        ];
        let brep = crate::test_support::with_service_context(&[], |ctx| {
            super::super::decode_with_header(
                ctx,
                &records,
                &[],
                None,
                "stream",
                crate::asm_format!("f3d"),
                super::super::DecodePurpose::Model,
            )
            .expect("decode succeeds")
        })
        .expect("service context");
        let losses = brep.losses();
        assert!(
            !losses.is_empty(),
            "duplicate record index 5 was silently overwritten with no loss"
        );
    }
}
