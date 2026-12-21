// SPDX-License-Identifier: Apache-2.0
//! Dense record-table index, per-record flags, reachability bitsets,
//! generation-stamped cycle marks, and entity identity cache for `decode_graph`.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, IdentityNamespace};
use cadmpeg_ir::topology::Sense;

use super::geometry::is_asm_stream_delimiter;
use super::FastMap;
use crate::ids::IdFormat;
use crate::sab::{Record, Token, TokenSlice};

pub(super) const NONE_POS: u32 = u32::MAX;

#[inline]
pub(super) fn u32_to_usize(value: u32) -> usize {
    match usize::try_from(value) {
        Ok(v) => v,
        Err(_) => usize::MAX,
    }
}

/// Compact record-head classification assigned during the single pre-scan.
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

    #[inline]
    pub(super) fn is_known_head(self) -> bool {
        !matches!(self, Self::MeshSurface | Self::Transform | Self::Other)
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

/// O(1) / O(log n) adaptive record-index lookup table.
pub(super) enum RecordLookup {
    /// Sorted small vector `(index, pos)` for short slices (`len <= 32`).
    SmallSorted(Vec<(i64, u32)>),
    /// Direct slot array indexed by non-negative `record.index`.
    Dense(Vec<u32>),
    /// Fallback hash map for sparse high-index slices.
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
                .map(|pos| u32_to_usize(entries[pos].1)),
            Self::Dense(table) => {
                let p = *table.get(idx)?;
                (p != NONE_POS).then(|| u32_to_usize(p))
            }
            Self::Sparse(map) => map.get(&index).map(|&p| u32_to_usize(p)),
        }
    }
}

/// Pre-scanned per-record classification, flags, index lookup, and kind buckets.
pub(super) struct RecordTableView {
    pub(super) indices: Vec<i64>,
    pub(super) kinds: Vec<RecordKind>,
    pub(super) flags: Vec<u8>,
    pub(super) lookup: RecordLookup,
    pub(super) has_duplicates: bool,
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
    /// Scan `records` once to populate classifications, flags, buckets, and the
    /// adaptive index lookup table.
    pub(super) fn new(
        ctx: Option<&DecodeContext<'_>>,
        records: &[impl AsRef<Record>],
    ) -> Result<Self, CodecError> {
        let len = records.len();
        let mut indices = Vec::with_capacity(len);
        let mut kinds = Vec::with_capacity(len);
        let mut flags = Vec::with_capacity(len);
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
            let mut flag = record.tokens.flags() & TOKEN_MASK;
            if record.name.ends_with("-attrib") {
                flag |= FLAG_ENDS_WITH_ATTRIB;
                attribs.push(pos);
            }
            if is_asm_stream_delimiter(&record.name) {
                flag |= FLAG_IS_DELIMITER;
            }
            if head.is_empty() {
                flag |= FLAG_EMPTY_HEAD;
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
            flags.push(flag);
        }

        let dense_limit = len.checked_mul(4).map(|scaled| scaled.max(1024));
        let mut has_duplicates = false;
        let lookup = if len <= SMALL_SORTED_LEN {
            let mut entries: Vec<(i64, u32)> = Vec::with_capacity(len);
            for (pos, &idx) in indices.iter().enumerate() {
                let pos_u32 = u32::try_from(pos)
                    .map_err(|_| CodecError::malformed("ASM record count exceeds the u32 range"))?;
                entries.push((idx, pos_u32));
            }
            entries.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let mut write = 0_usize;
            for read in 0..entries.len() {
                let entry = entries[read];
                if write > 0 && entries[write - 1].0 == entry.0 {
                    has_duplicates = true;
                    entries[write - 1] = entry;
                } else {
                    entries[write] = entry;
                    write += 1;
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
                            v.resize(dense_len, NONE_POS);
                            v
                        }
                    };
                    for (pos, &idx) in indices.iter().enumerate() {
                        if let Ok(slot_idx) = usize::try_from(idx) {
                            let pos_u32 = u32::try_from(pos).map_err(|_| {
                                CodecError::malformed("ASM record count exceeds the u32 range")
                            })?;
                            let slot = &mut table[slot_idx];
                            if *slot != NONE_POS {
                                has_duplicates = true;
                            }
                            *slot = pos_u32;
                        }
                    }
                    RecordLookup::Dense(table)
                }
                _ => {
                    let mut map = FastMap::with_capacity_and_hasher(
                        len,
                        cadmpeg_ir::index::FastBuildHasher::default(),
                    );
                    for (pos, &idx) in indices.iter().enumerate() {
                        let pos_u32 = u32::try_from(pos).map_err(|_| {
                            CodecError::malformed("ASM record count exceeds the u32 range")
                        })?;
                        if map.insert(idx, pos_u32).is_some() {
                            has_duplicates = true;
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
            match self.lookup.pos_of(self.indices[pos]) {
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

    #[inline]
    pub(super) fn chunk<'r>(
        &self,
        pos: usize,
        record: &'r Record,
        slot: usize,
    ) -> Option<&'r Token> {
        if self.flags[pos] & FLAG_HAS_PAYLOAD_IDENT == 0 {
            record.tokens.get(slot)
        } else {
            record.chunk(slot)
        }
    }

    #[inline]
    pub(super) fn ref_at(&self, pos: usize, record: &Record, slot: usize) -> Option<i64> {
        match self.chunk(pos, record, slot) {
            Some(Token::Ref(v)) if *v >= 0 => Some(*v),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn double_at(&self, pos: usize, record: &Record, slot: usize) -> Option<f64> {
        match self.chunk(pos, record, slot) {
            Some(Token::Double(v)) => Some(*v),
            _ => None,
        }
    }

    #[inline]
    pub(super) fn sense_at(&self, pos: usize, record: &Record, slot: usize) -> Sense {
        match self.chunk(pos, record, slot) {
            Some(Token::True) => Sense::Reversed,
            _ => Sense::Forward,
        }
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
pub(super) const R_RANGED_EDGE: u32 = 1 << 23;

/// Exact per-arena entity counts tracked on `0 -> 1` reachability transitions.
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

/// Dense per-record bitset replacing per-arena `FastSet<i64>` tables inside `decode_graph`.
pub(super) struct ReachableBits {
    pub(super) neutral: bool,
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
            bits: vec![0_u32; view.indices.len()],
            counts: ReachCounts::default(),
            cached_unknown_procedural_surfaces: FastMap::default(),
            approximated_procedural_curves: FastMap::default(),
            #[cfg(test)]
            extra_reach: None,
        }
    }

    pub(super) fn from_reachable(view: &RecordTableView, reach: &super::Reachable) -> Self {
        let mut out = Self::new(view, reach.neutral);
        let mark_set = |out: &mut Self, set: &super::FastSet<i64>, flag: u32| {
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
        #[cfg(test)]
        {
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
                cached_unknown_procedural_surfaces: reach
                    .cached_unknown_procedural_surfaces
                    .clone(),
                undecoded_carriers: reach.undecoded_carriers.clone(),
                approximated_procedural_curves: reach.approximated_procedural_curves.clone(),
            });
        }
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
        (self.bits[canon_pos] & flag) != 0
    }

    #[inline]
    pub(super) fn bits(&self, canon_pos: usize) -> u32 {
        self.bits[canon_pos]
    }

    #[inline]
    pub(super) fn insert(&mut self, canon_pos: usize, flag: u32) -> bool {
        let slot = &mut self.bits[canon_pos];
        let fresh = (*slot & flag) == 0;
        *slot |= flag;
        fresh
    }

    #[inline]
    pub(super) fn mark_face(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_FACE);
        self.counts.faces += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_loop(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_LOOP);
        self.counts.loops += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_coedge(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_COEDGE);
        self.counts.coedges += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_edge(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_EDGE);
        self.counts.edges += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_vertex(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_VERTEX);
        self.counts.vertices += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_point(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_POINT);
        self.counts.points += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_surface(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_SURFACE);
        self.counts.surfaces += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_unknown_surface(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_UNKNOWN_SURFACE);
        self.counts.surfaces += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_curve(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_CURVE);
        self.counts.curves += usize::from(fresh);
        fresh
    }

    #[inline]
    pub(super) fn mark_pcurve(&mut self, canon_pos: usize) -> bool {
        let fresh = self.insert(canon_pos, R_PCURVE);
        self.counts.pcurves += usize::from(fresh);
        fresh
    }
}

/// Generation-stamped O(1) cycle-detection table shared across chain walks.
pub(super) struct VisitedMarks {
    marks: Vec<u32>,
    gen: u32,
}

impl VisitedMarks {
    pub(super) fn new(view: &RecordTableView) -> Self {
        Self {
            marks: vec![0_u32; view.indices.len()],
            gen: 0,
        }
    }

    #[inline]
    pub(super) fn next_epoch(&mut self) {
        if let Some(next) = self.gen.checked_add(1) {
            self.gen = next;
        } else {
            self.marks.fill(0);
            self.gen = 1;
        }
    }

    #[inline]
    pub(super) fn insert(&mut self, pos: usize) -> bool {
        let slot = &mut self.marks[pos];
        if *slot == self.gen {
            false
        } else {
            *slot = self.gen;
            true
        }
    }
}

/// Per-`decode_graph` identity cache sharing a single `Arc<str>` per entity.
pub(super) struct IdCache {
    namespace: IdentityNamespace,
    prefix: String,
    by_pos: Vec<Option<Identity>>,
    overflow: FastMap<i64, Identity>,
}

impl IdCache {
    pub(super) fn new(format: IdFormat, view: &RecordTableView) -> Self {
        let namespace = format.brep_namespace(&cadmpeg_ir::identity_component!("entity"));
        let prefix = format!(
            "{}:{}:{}#",
            namespace.format(),
            namespace.scope(),
            namespace.kind()
        );
        Self {
            namespace,
            prefix,
            by_pos: vec![None; view.indices.len()],
            overflow: FastMap::default(),
        }
    }

    #[inline]
    fn mint(&self, index: i64) -> Identity {
        let mut buf = [0_u8; 128];
        let prefix_bytes = self.prefix.as_bytes();
        let mut digits = [0_u8; 20];
        let mut d_pos = digits.len();
        let neg = index < 0;
        let mut abs = index.unsigned_abs();
        loop {
            d_pos -= 1;
            let rem = u8::try_from(abs % 10).unwrap_or(0);
            digits[d_pos] = b'0' + rem;
            abs /= 10;
            if abs == 0 {
                break;
            }
        }
        if neg {
            d_pos -= 1;
            digits[d_pos] = b'-';
        }
        let digit_bytes = &digits[d_pos..];
        let total = prefix_bytes.len() + digit_bytes.len();
        if total <= buf.len() {
            buf[..prefix_bytes.len()].copy_from_slice(prefix_bytes);
            buf[prefix_bytes.len()..total].copy_from_slice(digit_bytes);
            if let Ok(text) = std::str::from_utf8(&buf[..total]) {
                if let Ok(id) = Identity::from_shared(std::sync::Arc::from(text)) {
                    return id;
                }
            }
        }
        Identity::compose(&self.namespace, index)
    }

    #[inline]
    pub(super) fn for_pos(&mut self, canon_pos: usize, index: i64) -> Identity {
        if let Some(existing) = &self.by_pos[canon_pos] {
            return existing.clone();
        }
        let minted = self.mint(index);
        self.by_pos[canon_pos] = Some(minted.clone());
        minted
    }

    /// Pre-populate cached identities for every record marked with any bit in
    /// `reach` so parallel emission can share `Arc<str>` handles with `&self`.
    pub(super) fn prefill_reachable(&mut self, view: &RecordTableView, reach: &ReachableBits) {
        for (pos, &index) in view.indices.iter().enumerate() {
            let canon = view.canon_pos(pos);
            if reach.bits(canon) != 0 && self.by_pos[canon].is_none() {
                self.by_pos[canon] = Some(self.mint(index));
            }
        }
    }

    #[inline]
    pub(super) fn for_pos_ro(&self, canon_pos: usize, index: i64) -> Identity {
        if let Some(existing) = &self.by_pos[canon_pos] {
            return existing.clone();
        }
        self.mint(index)
    }

    #[inline]
    pub(super) fn for_index_ro(&self, lookup: &RecordLookup, index: i64) -> Identity {
        if let Some(pos) = lookup.pos_of(index) {
            return self.for_pos_ro(pos, index);
        }
        if let Some(existing) = self.overflow.get(&index) {
            return existing.clone();
        }
        self.mint(index)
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

    fn mk_rec(index: usize, name: &str, tokens: Vec<Token>) -> Record {
        Record {
            index,
            name: name.to_owned(),
            tokens: tokens.into(),
            offset: 0,
            len: 0,
        }
    }

    #[test]
    fn record_lookup_dense_sparse_and_duplicate_indices_match_fastmap() {
        // SmallSorted + duplicate index + payload-ident slow path vs O(1) fast path.
        let small_records = vec![
            mk_rec(2, "face", vec![Token::Ref(1), Token::Long(7)]),
            mk_rec(
                1,
                "edge",
                vec![Token::Ident("marker".into()), Token::Ref(2), Token::Long(9)],
            ),
            mk_rec(2, "face", vec![Token::Ref(1), Token::Long(99)]),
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

        // Dense (> 32 records) + duplicate index + payload-ident slow path vs O(1) fast path.
        let mut dense_records = vec![
            mk_rec(2, "face", vec![Token::Ref(1), Token::Long(7)]),
            mk_rec(
                1,
                "edge",
                vec![Token::Ident("marker".into()), Token::Ref(2), Token::Long(9)],
            ),
            mk_rec(2, "face", vec![Token::Ref(1), Token::Long(99)]),
        ];
        for idx in 3..40_usize {
            dense_records.push(mk_rec(idx, "point", vec![Token::Position([0.0, 0.0, 0.0])]));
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
            assert_eq!(view.chunk(exp_pos, exp_rec, 0), exp_rec.chunk(0));
            assert_eq!(view.ref_at(exp_pos, exp_rec, 0), exp_rec.ref_at(0));
            assert_eq!(view.chunk(exp_pos, exp_rec, 1), exp_rec.chunk(1));
        }

        // Fast-path vs slow-path equivalence on a non-ident record.
        assert_eq!(view.flags[0] & FLAG_HAS_PAYLOAD_IDENT, 0);
        assert_ne!(view.flags[1] & FLAG_HAS_PAYLOAD_IDENT, 0);
        assert_eq!(view.ref_at(0, &dense_records[0], 0), Some(1));
        assert_eq!(view.ref_at(1, &dense_records[1], 0), Some(2));
        assert_eq!(view.ref_at(1, &dense_records[1], 1), None);

        // Sparse index space (> 32 records, index > 4 * len and > 1024).
        let mut sparse_records: Vec<Record> = (0..35_usize)
            .map(|i| mk_rec(i * 1000, "body", vec![Token::Ref(100_000)]))
            .collect();
        sparse_records.push(mk_rec(100_000, "lump", vec![Token::Ref(0)]));
        let sparse_view = RecordTableView::new(None, &sparse_records).expect("sparse view builds");
        assert!(matches!(sparse_view.lookup, RecordLookup::Sparse(_)));
        assert!(!sparse_view.has_duplicates);
        assert!(sparse_view.is_sorted_by_index);
        assert_eq!(sparse_view.pos_of(0), Some(0));
        assert_eq!(sparse_view.pos_of(100_000), Some(35));
        assert_eq!(sparse_view.pos_of(999), None);
    }

    #[test]
    fn small_sorted_lookup_and_zero_scan_flags_preserve_last_duplicate() {
        let records = vec![
            mk_rec(
                40,
                "edge",
                vec![
                    Token::SubtypeOpen,
                    Token::Ident("nurbs".into()),
                    Token::SubtypeClose,
                ],
            ),
            mk_rec(10, "face", vec![Token::Ref(5)]),
            mk_rec(40, "edge", vec![Token::Ref(7)]),
        ];
        let view = RecordTableView::new(None, &records).expect("small sorted view builds");
        assert!(matches!(view.lookup, RecordLookup::SmallSorted(_)));
        assert!(view.has_duplicates);
        assert_eq!(view.pos_of(10), Some(1));
        assert_eq!(view.pos_of(40), Some(2));
        assert_eq!(view.pos_of(-1), None);
        assert_ne!(view.flags[0] & FLAG_HAS_SUBTYPE_OPEN, 0);
        assert_ne!(view.flags[0] & FLAG_HAS_BSPLINE_MARKER, 0);
        assert_ne!(view.flags[0] & FLAG_HAS_PAYLOAD_IDENT, 0);
        assert_eq!(view.flags[1] & TOKEN_MASK, 0);
    }

    #[test]
    fn id_cache_shares_arc_ptr_and_matches_brep_id() {
        let format = crate::asm_format!("f3d");
        let records = vec![mk_rec(10, "face", vec![]), mk_rec(20, "edge", vec![])];
        let view = RecordTableView::new(None, &records).expect("view builds");
        let mut cache = IdCache::new(format, &view);

        let a = cache.for_pos(0, 10);
        let b = cache.for_index(&view.lookup, 10);
        let c = cache.for_raw_index(999);
        let d = cache.for_index(&view.lookup, 999);

        let expected_10 = crate::ids::brep_id!(format, cadmpeg_ir::ids::FaceId, "entity", 10);
        let expected_999 = crate::ids::brep_id!(format, cadmpeg_ir::ids::FaceId, "entity", 999);
        assert_eq!(a.as_str(), expected_10.as_str());
        assert_eq!(a.as_str().as_ptr(), b.as_str().as_ptr());
        assert_eq!(c.as_str(), expected_999.as_str());
        assert_eq!(c.as_str().as_ptr(), d.as_str().as_ptr());
    }
}
