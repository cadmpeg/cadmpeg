// SPDX-License-Identifier: Apache-2.0
//! Zero-copy `Vectorworks` body record iteration and depth-first record tree.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u64, u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;

/// Sentinel index for an absent parent, child, or sibling link.
const NO_RECORD: u32 = u32::MAX;

/// Minimum byte length of the `u64` LE total record length prefix in versions 182+.
pub(crate) const RECORD_LEN_PREFIX_BYTES: u64 = 8;
const RECORD_LEN_PREFIX_U32_BYTES: u64 = 4;
const OFF_UUID: usize = 0x38;
const UUID_LEN: usize = 16;
const OFF_UUID_END: usize = OFF_UUID + UUID_LEN;

const BY_REF_ENTRY_BYTES: u64 = 16;

/// Known `Vectorworks` record type numbers.
pub(crate) mod kind {
    pub(crate) const END: u8 = 0;
    pub(crate) const LINE: u8 = 2;
    pub(crate) const RECTANGLE: u8 = 3;
    pub(crate) const OVAL: u8 = 4;
    pub(crate) const POLYGON: u8 = 5;
    pub(crate) const ARC: u8 = 6;
    pub(crate) const LOCUS_3D: u8 = 9;
    pub(crate) const TEXT: u8 = 10;
    pub(crate) const GROUP: u8 = 11;
    pub(crate) const ROUNDED_RECTANGLE: u8 = 13;
    pub(crate) const SYMBOL: u8 = 15;
    pub(crate) const SYMBOL_DEFINITION: u8 = 16;
    pub(crate) const LOCUS: u8 = 17;
    pub(crate) const WORKSHEET: u8 = 18;
    pub(crate) const POLYLINE: u8 = 21;
    pub(crate) const EXTRUDE: u8 = 24;
    pub(crate) const POLYGON_3D: u8 = 25;
    pub(crate) const LAYER: u8 = 31;
    pub(crate) const REF_TABLE: u8 = 33;
    pub(crate) const SWEEP: u8 = 34;
    pub(crate) const MULTIPLE_EXTRUDE: u8 = 38;
    pub(crate) const MESH: u8 = 40;
    pub(crate) const MESH_FACE: u8 = 41;
    pub(crate) const PROFILE_GRID: u8 = 42;
    pub(crate) const VIEW: u8 = 43;
    pub(crate) const RECORD_FORMAT: u8 = 47;
    pub(crate) const RECORD: u8 = 48;
    pub(crate) const SAVED_VIEW: u8 = 49;
    pub(crate) const NAME_LIST: u8 = 55;
    pub(crate) const CLASS_LIST: u8 = 57;
    pub(crate) const DIMENSION: u8 = 63;
    pub(crate) const HATCH: u8 = 66;
    pub(crate) const WALL: u8 = 68;
    pub(crate) const SLAB: u8 = 71;
    pub(crate) const USER_DATA: u8 = 76;
    pub(crate) const CSG_SOLID: u8 = 84;
    pub(crate) const POLY_MESH: u8 = 85;
    pub(crate) const PLUG_IN_OBJECT: u8 = 86;
    pub(crate) const CLASS: u8 = 94;
    pub(crate) const SOLID: u8 = 95;
    pub(crate) const LINE_TYPE: u8 = 96;
    pub(crate) const TEXTURE: u8 = 97;
    pub(crate) const NURBS_CURVE: u8 = 111;
    pub(crate) const NURBS_SURFACE: u8 = 113;
    pub(crate) const BODY: u8 = 114;
    pub(crate) const BITMAP_FILL: u8 = 119;
    pub(crate) const GRADIENT: u8 = 120;
    pub(crate) const VIEWPORT: u8 = 122;

    /// Returns a human-readable label for known record type numbers.
    pub(crate) const fn label(rec_type: u8) -> Option<&'static str> {
        match rec_type {
            END => Some("end"),
            LINE => Some("line"),
            RECTANGLE => Some("rectangle"),
            OVAL => Some("oval"),
            POLYGON => Some("polygon"),
            ARC => Some("arc"),
            LOCUS_3D => Some("locus_3d"),
            TEXT => Some("text"),
            GROUP => Some("group"),
            ROUNDED_RECTANGLE => Some("rounded_rectangle"),
            SYMBOL => Some("symbol"),
            SYMBOL_DEFINITION => Some("symbol_definition"),
            LOCUS => Some("locus"),
            WORKSHEET => Some("worksheet"),
            POLYLINE => Some("polyline"),
            EXTRUDE => Some("extrude"),
            POLYGON_3D => Some("polygon_3d"),
            LAYER => Some("layer"),
            REF_TABLE => Some("ref_table"),
            SWEEP => Some("sweep"),
            MULTIPLE_EXTRUDE => Some("multiple_extrude"),
            MESH => Some("mesh"),
            MESH_FACE => Some("mesh_face"),
            PROFILE_GRID => Some("profile_grid"),
            VIEW => Some("view"),
            RECORD_FORMAT => Some("record_format"),
            RECORD => Some("record"),
            SAVED_VIEW => Some("saved_view"),
            NAME_LIST => Some("name_list"),
            CLASS_LIST => Some("class_list"),
            DIMENSION => Some("dimension"),
            HATCH => Some("hatch"),
            WALL => Some("wall"),
            SLAB => Some("slab"),
            USER_DATA => Some("user_data"),
            CSG_SOLID => Some("csg_solid"),
            POLY_MESH => Some("poly_mesh"),
            PLUG_IN_OBJECT => Some("plug_in_object"),
            CLASS => Some("class"),
            SOLID => Some("solid"),
            LINE_TYPE => Some("line_type"),
            TEXTURE => Some("texture"),
            NURBS_CURVE => Some("nurbs_curve"),
            NURBS_SURFACE => Some("nurbs_surface"),
            BODY => Some("body"),
            BITMAP_FILL => Some("bitmap_fill"),
            GRADIENT => Some("gradient"),
            VIEWPORT => Some("viewport"),
            _ => None,
        }
    }
}

/// Verified record header length variant keyed by document `format_version`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecordHeaderLayout {
    /// 40-byte (`0x28`) header with `u32` LE length and 32-bit addresses (versions 146..=176).
    V146,
    /// 56-byte (`0x38`) header with `u64` LE length and no UUID (versions 182 and 186).
    V182,
    /// 72-byte (`0x48`) header used by format versions 195 and 199 (omits trailing 8 zero bytes).
    V195,
    /// 80-byte (`0x50`) header used by format versions 200 through 232.
    V200,
}

impl RecordHeaderLayout {
    /// Resolves the verified record header layout for `format_version`.
    pub(crate) const fn for_format_version(format_version: u32) -> Option<Self> {
        match format_version {
            146 | 153 | 162 | 176 => Some(Self::V146),
            182 | 186 => Some(Self::V182),
            195 | 199 => Some(Self::V195),
            200..=232 => Some(Self::V200),
            _ => None,
        }
    }

    pub(crate) const fn header_len(self) -> usize {
        match self {
            Self::V146 => 0x28,
            Self::V182 => 0x38,
            Self::V195 => 0x48,
            Self::V200 => 0x50,
        }
    }

    pub(crate) const fn is_u32_framed(self) -> bool {
        matches!(self, Self::V146)
    }

    pub(crate) const fn len_prefix_bytes(self) -> u64 {
        if self.is_u32_framed() {
            RECORD_LEN_PREFIX_U32_BYTES
        } else {
            RECORD_LEN_PREFIX_BYTES
        }
    }

    pub(crate) const fn has_uuid(self) -> bool {
        matches!(self, Self::V195 | Self::V200)
    }

    const fn off_field_08(self) -> usize {
        if self.is_u32_framed() {
            0x04
        } else {
            0x08
        }
    }

    const fn off_field_10(self) -> usize {
        if self.is_u32_framed() {
            0x08
        } else {
            0x10
        }
    }

    const fn off_type(self) -> usize {
        if self.is_u32_framed() {
            0x0d
        } else {
            0x19
        }
    }

    const fn off_ref_num(self) -> usize {
        if self.is_u32_framed() {
            0x0e
        } else {
            0x1a
        }
    }

    const fn off_flags(self) -> usize {
        if self.is_u32_framed() {
            0x13
        } else {
            0x1f
        }
    }

    const fn off_class_num(self) -> usize {
        if self.is_u32_framed() {
            0x14
        } else {
            0x20
        }
    }

    const fn off_class_attr_flags(self) -> usize {
        if self.is_u32_framed() {
            0x18
        } else {
            0x24
        }
    }

    const fn off_parent_addr(self) -> usize {
        if self.is_u32_framed() {
            0x1a
        } else {
            0x26
        }
    }

    const fn off_kind_2e(self) -> usize {
        if self.is_u32_framed() {
            0x1e
        } else {
            0x2e
        }
    }
}

/// Error stopping a sequential body record walk. All records before it remain valid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecordWalkError {
    TruncatedLengthPrefix {
        offset: usize,
        remaining: usize,
        prefix_bytes: u8,
    },
    LengthTooSmall {
        index: u32,
        offset: usize,
        declared_len: u64,
        prefix_bytes: u8,
    },
    LengthExceedsAddressSpace {
        index: u32,
        offset: usize,
        declared_len: u64,
    },
    TruncatedRecord {
        index: u32,
        offset: usize,
        declared_len: u64,
        available: usize,
    },
    ShortHeader {
        index: u32,
        offset: usize,
        declared_len: usize,
        header_len: usize,
    },
    RecordCountOverflow {
        offset: usize,
    },
}

impl RecordWalkError {
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::TruncatedLengthPrefix {
                offset,
                remaining,
                prefix_bytes,
            } => format!(
                "truncated {prefix_bytes}-byte record length prefix at body offset {offset} ({remaining} byte(s) remaining)"
            ),
            Self::LengthTooSmall {
                index,
                offset,
                declared_len,
                prefix_bytes,
            } => format!(
                "invalid record length {declared_len} (< {prefix_bytes}) for record {index} at body offset {offset}"
            ),
            Self::LengthExceedsAddressSpace {
                index,
                offset,
                declared_len,
            } => format!(
                "record {index} at body offset {offset} declares length {declared_len} exceeding addressable memory"
            ),
            Self::TruncatedRecord {
                index,
                offset,
                declared_len,
                available,
            } => format!(
                "record {index} at body offset {offset} declares {declared_len} bytes with only {available} byte(s) remaining"
            ),
            Self::ShortHeader {
                index,
                offset,
                declared_len,
                header_len,
            } => format!(
                "record {index} at body offset {offset} is {declared_len} bytes, shorter than its {header_len}-byte header"
            ),
            Self::RecordCountOverflow { offset } => {
                format!("record count exceeds u32 capacity at body offset {offset}")
            }
        }
    }
}

/// Summary metrics and diagnostics produced while building a [`RecordTree`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct WalkReport {
    pub(crate) record_count: u64,
    pub(crate) error: Option<RecordWalkError>,
    pub(crate) work_capped: bool,
    pub(crate) tree_anomalies: u64,
    pub(crate) first_tree_anomaly: Option<String>,
    pub(crate) zero_parent_records: u64,
    pub(crate) uuid_records: u64,
    pub(crate) known_type_records: u64,
    pub(crate) flagged_records: u64,
    pub(crate) class_styled_records: u64,
    pub(crate) class_assigned_records: u64,
    pub(crate) nonzero_header_markers: u64,
}

/// Borrowed typed view over a single unpacked body record.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'a> {
    index: u32,
    offset: usize,
    layout: RecordHeaderLayout,
    bytes: &'a [u8],
}

impl<'a> Record<'a> {
    pub(crate) const fn index(self) -> u32 {
        self.index
    }

    pub(crate) const fn offset(self) -> usize {
        self.offset
    }

    pub(crate) const fn len(self) -> usize {
        self.bytes.len()
    }

    pub(crate) fn payload(self) -> &'a [u8] {
        self.bytes.get(self.layout.header_len()..).unwrap_or(&[])
    }

    pub(crate) fn payload_view(self) -> View<'a> {
        View::over_retained(self.payload())
    }

    pub(crate) const fn raw_bytes(self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn rec_type(self) -> u8 {
        self.bytes.get(self.layout.off_type()).copied().unwrap_or(0)
    }

    pub(crate) fn ref_num(self) -> u32 {
        View::u32_le_at(self.bytes, self.layout.off_ref_num()).unwrap_or(0)
    }

    pub(crate) fn flags(self) -> u8 {
        self.bytes
            .get(self.layout.off_flags())
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn class_num(self) -> u32 {
        View::u32_le_at(self.bytes, self.layout.off_class_num()).unwrap_or(0)
    }

    pub(crate) fn class_attr_flags(self) -> u16 {
        View::u16_le_at(self.bytes, self.layout.off_class_attr_flags()).unwrap_or(0)
    }

    pub(crate) fn parent_addr(self) -> u64 {
        let offset = self.layout.off_parent_addr();
        if self.layout.is_u32_framed() {
            u64::from(View::u32_le_at(self.bytes, offset).unwrap_or(0))
        } else {
            View::u64_le_at(self.bytes, offset).unwrap_or(0)
        }
    }

    pub(crate) fn kind_2e(self) -> u16 {
        View::u16_le_at(self.bytes, self.layout.off_kind_2e()).unwrap_or(0)
    }

    pub(crate) fn field_08(self) -> u64 {
        let offset = self.layout.off_field_08();
        if self.layout.is_u32_framed() {
            u64::from(View::u32_le_at(self.bytes, offset).unwrap_or(0))
        } else {
            View::u64_le_at(self.bytes, offset).unwrap_or(0)
        }
    }

    pub(crate) fn field_10(self) -> u64 {
        let offset = self.layout.off_field_10();
        if self.layout.is_u32_framed() {
            u64::from(View::u32_le_at(self.bytes, offset).unwrap_or(0))
        } else {
            View::u64_le_at(self.bytes, offset).unwrap_or(0)
        }
    }

    pub(crate) fn uuid(self) -> [u8; UUID_LEN] {
        let mut out = [0_u8; UUID_LEN];
        if self.layout.has_uuid() {
            if let Some(slice) = self.bytes.get(OFF_UUID..OFF_UUID_END) {
                out.copy_from_slice(slice);
            }
        }
        out
    }
}

/// Streaming zero-allocation iterator over contiguous body records.
#[derive(Debug, Clone)]
pub(crate) struct RecordIter<'a> {
    body: &'a [u8],
    offset: usize,
    next_index: u32,
    layout: RecordHeaderLayout,
    finished: bool,
}

impl<'a> RecordIter<'a> {
    pub(crate) fn new(body: View<'a>, layout: RecordHeaderLayout) -> Self {
        Self {
            body: body.window(),
            offset: 0,
            next_index: 0,
            layout,
            finished: false,
        }
    }
}

impl<'a> Iterator for RecordIter<'a> {
    type Item = Result<Record<'a>, RecordWalkError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished || self.offset >= self.body.len() {
            return None;
        }
        let Some(tail) = self.body.get(self.offset..) else {
            self.finished = true;
            return None;
        };
        let declared_len_opt = if self.layout.is_u32_framed() {
            View::u32_le_at(tail, 0).map(u64::from)
        } else {
            View::u64_le_at(tail, 0)
        };
        let prefix_bytes = if self.layout.is_u32_framed() { 4 } else { 8 };
        let Some(declared_len) = declared_len_opt else {
            self.finished = true;
            return Some(Err(RecordWalkError::TruncatedLengthPrefix {
                offset: self.offset,
                remaining: tail.len(),
                prefix_bytes,
            }));
        };
        if self.next_index == NO_RECORD {
            self.finished = true;
            return Some(Err(RecordWalkError::RecordCountOverflow {
                offset: self.offset,
            }));
        }
        let index = self.next_index;
        if declared_len < self.layout.len_prefix_bytes() {
            self.finished = true;
            return Some(Err(RecordWalkError::LengthTooSmall {
                index,
                offset: self.offset,
                declared_len,
                prefix_bytes,
            }));
        }
        let Some(rec_len) = index_from_u64(declared_len) else {
            self.finished = true;
            return Some(Err(RecordWalkError::LengthExceedsAddressSpace {
                index,
                offset: self.offset,
                declared_len,
            }));
        };
        let Some(bytes) = tail.get(..rec_len) else {
            self.finished = true;
            return Some(Err(RecordWalkError::TruncatedRecord {
                index,
                offset: self.offset,
                declared_len,
                available: tail.len(),
            }));
        };
        let header_len = self.layout.header_len();
        if rec_len < header_len {
            self.finished = true;
            return Some(Err(RecordWalkError::ShortHeader {
                index,
                offset: self.offset,
                declared_len: rec_len,
                header_len,
            }));
        }

        let offset = self.offset;
        let Some(next_offset) = self.offset.checked_add(rec_len) else {
            self.finished = true;
            return Some(Err(RecordWalkError::LengthExceedsAddressSpace {
                index,
                offset,
                declared_len,
            }));
        };
        let Some(next_index) = index.checked_add(1) else {
            self.finished = true;
            return Some(Err(RecordWalkError::RecordCountOverflow { offset }));
        };
        self.offset = next_offset;
        self.next_index = next_index;
        Some(Ok(Record {
            index,
            offset,
            layout: self.layout,
            bytes,
        }))
    }
}

/// Compact per-record topology node stored contiguously with zero per-record heap allocation.
#[derive(Debug, Clone, Copy)]
struct RecordNode {
    offset: usize,
    len: usize,
    parent: u32,
    first_child: u32,
    next_sibling: u32,
}

/// Depth-first record tree built over a borrowed unpacked body slice.
#[derive(Debug)]
pub(crate) struct RecordTree<'a> {
    body: &'a [u8],
    layout: RecordHeaderLayout,
    nodes: Vec<RecordNode>,
    first_root: u32,
    by_ref: HashMap<u32, u32>,
    report: WalkReport,
}

/// Iterator over child (or document-root) record indices in file order.
#[derive(Debug, Clone)]
pub(crate) struct ChildIter<'t, 'a> {
    tree: &'t RecordTree<'a>,
    next: u32,
}

impl Iterator for ChildIter<'_, '_> {
    type Item = u32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == NO_RECORD {
            return None;
        }
        let idx = self.next;
        let node = self.tree.nodes.get(usize::try_from(idx).ok()?)?;
        self.next = node.next_sibling;
        Some(idx)
    }
}

struct OpenFrame {
    addr: u64,
    parent: u32,
    last_child: u32,
}

fn checked_inc(value: u64, label: &'static str) -> Result<u64, CodecError> {
    value
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))
}

impl<'a> RecordTree<'a> {
    /// Streams records from `body`, builds the depth-first parent/child tree,
    /// indexes non-zero reference numbers, and enforces `ctx` and `work` bounds.
    ///
    /// Malformed or truncated records stop the walk with the precise error in
    /// [`WalkReport::error`] while preserving every valid record before them.
    pub(crate) fn parse(
        ctx: &DecodeContext<'_>,
        body: View<'a>,
        layout: RecordHeaderLayout,
        work: &WorkBudget,
    ) -> Result<Self, CodecError> {
        let mut nodes: Vec<RecordNode> = Vec::new();
        let mut first_root = NO_RECORD;
        let mut last_root = NO_RECORD;
        let mut by_ref: HashMap<u32, u32> = HashMap::new();
        let mut chain: Vec<OpenFrame> = Vec::new();
        let mut addr_pos: HashMap<u64, usize> = HashMap::new();
        let mut closed_addrs: HashSet<u64> = HashSet::new();
        let mut report = WalkReport::default();

        let mut iter = RecordIter::new(body, layout);
        let mut prev_type: Option<u8> = None;
        let mut prev_end_has_aux = false;
        let mut nodes_charged: usize = 0;

        for item in iter.by_ref() {
            if !work.charge() {
                report.work_capped = true;
                break;
            }
            let rec = match item {
                Ok(rec) => rec,
                Err(err) => {
                    report.error = Some(err);
                    break;
                }
            };

            ctx.charge_entities(1, "vwx.record")?;
            if nodes.len() == nodes_charged {
                let batch = nodes_charged.clamp(64, 4096);
                let bytes = u64_from_index(batch)
                    .checked_mul(u64_from_index(size_of::<RecordNode>()))
                    .ok_or_else(|| {
                        CodecError::Malformed("record node retention charge overflow".into())
                    })?;
                ctx.retain_bytes(bytes, "vwx.record-nodes")?;
                nodes.try_reserve(batch).map_err(|_| {
                    CodecError::Malformed("out of memory while growing record node table".into())
                })?;
                nodes_charged = nodes_charged
                    .checked_add(batch)
                    .ok_or_else(|| CodecError::Malformed("record node count overflow".into()))?;
            }

            let idx = rec.index();
            let rec_type = rec.rec_type();
            let parent_addr = rec.parent_addr();
            if parent_addr == 0 {
                report.zero_parent_records =
                    checked_inc(report.zero_parent_records, "zero_parent_records")?;
            }
            if rec.uuid() != [0_u8; UUID_LEN] {
                report.uuid_records = checked_inc(report.uuid_records, "uuid_records")?;
            }
            if kind::label(rec_type).is_some() {
                report.known_type_records =
                    checked_inc(report.known_type_records, "known_type_records")?;
            }
            if rec.flags() != 0 {
                report.flagged_records = checked_inc(report.flagged_records, "flagged_records")?;
            }
            if rec.class_attr_flags() != 0 {
                report.class_styled_records =
                    checked_inc(report.class_styled_records, "class_styled_records")?;
            }
            if rec.class_num() != 0 {
                report.class_assigned_records =
                    checked_inc(report.class_assigned_records, "class_assigned_records")?;
            }
            if rec.field_08() != 0 || rec.field_10() != 0 || rec.kind_2e() != 0 {
                report.nonzero_header_markers =
                    checked_inc(report.nonzero_header_markers, "nonzero_header_markers")?;
            }

            let parent = if idx == 0 {
                if parent_addr != 0 {
                    addr_pos.insert(parent_addr, 0);
                    chain.push(OpenFrame {
                        addr: parent_addr,
                        parent: NO_RECORD,
                        last_child: NO_RECORD,
                    });
                }
                NO_RECORD
            } else if let Some(&pos) = addr_pos.get(&parent_addr) {
                let keep_len = pos
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("record nesting depth overflow".into()))?;
                while chain.len() > keep_len {
                    if let Some(popped) = chain.pop() {
                        addr_pos.remove(&popped.addr);
                        closed_addrs.insert(popped.addr);
                    }
                }
                chain.get(pos).map_or(NO_RECORD, |frame| frame.parent)
            } else if parent_addr == 0 {
                chain.last().map_or(NO_RECORD, |frame| frame.parent)
            } else if closed_addrs.contains(&parent_addr) {
                record_anomaly(
                    &mut report,
                    format!(
                        "record {idx} references closed parent address 0x{parent_addr:x}; attached to active container"
                    ),
                )?;
                chain.last().map_or(NO_RECORD, |frame| frame.parent)
            } else if prev_type == Some(kind::END) {
                if !(prev_end_has_aux
                    && rec_type == kind::USER_DATA
                    && active_group_aux_tail(body.window(), layout, &nodes, chain.last())
                        == Some(parent_addr))
                {
                    record_anomaly(
                        &mut report,
                        format!(
                            "record {idx} follows container end marker with unseen parent address 0x{parent_addr:x}; attached to active container"
                        ),
                    )?;
                }
                chain.last().map_or(NO_RECORD, |frame| frame.parent)
            } else {
                let prev_idx = idx
                    .checked_sub(1)
                    .ok_or_else(|| CodecError::Malformed("record index underflow".into()))?;
                let depth = chain.len();
                addr_pos.insert(parent_addr, depth);
                chain.push(OpenFrame {
                    addr: parent_addr,
                    parent: prev_idx,
                    last_child: NO_RECORD,
                });
                prev_idx
            };

            nodes.push(RecordNode {
                offset: rec.offset(),
                len: rec.len(),
                parent,
                first_child: NO_RECORD,
                next_sibling: NO_RECORD,
            });

            if parent == NO_RECORD {
                if last_root == NO_RECORD {
                    first_root = idx;
                } else if let Some(prev_root) = usize::try_from(last_root)
                    .ok()
                    .and_then(|i| nodes.get_mut(i))
                {
                    prev_root.next_sibling = idx;
                }
                last_root = idx;
            } else {
                let prev_child = chain.last_mut().and_then(|frame| {
                    if frame.parent == parent {
                        let prev = frame.last_child;
                        frame.last_child = idx;
                        Some(prev)
                    } else {
                        None
                    }
                });
                let prev_child = prev_child.unwrap_or(NO_RECORD);
                if prev_child == NO_RECORD {
                    if let Some(pnode) = usize::try_from(parent).ok().and_then(|i| nodes.get_mut(i))
                    {
                        pnode.first_child = idx;
                    }
                } else if let Some(snode) = usize::try_from(prev_child)
                    .ok()
                    .and_then(|i| nodes.get_mut(i))
                {
                    snode.next_sibling = idx;
                }
            }

            let ref_num = rec.ref_num();
            if rec_type != kind::END && ref_num != 0 && !by_ref.contains_key(&ref_num) {
                if by_ref.capacity() == by_ref.len() {
                    let grow = by_ref.len().clamp(32, 2048);
                    let bytes = u64_from_index(grow)
                        .checked_mul(BY_REF_ENTRY_BYTES)
                        .ok_or_else(|| {
                            CodecError::Malformed("ref index retention charge overflow".into())
                        })?;
                    ctx.retain_bytes(bytes, "vwx.record-ref-index")?;
                    by_ref.try_reserve(grow).map_err(|_| {
                        CodecError::Malformed("out of memory while growing ref index".into())
                    })?;
                }
                by_ref.insert(ref_num, idx);
            }

            prev_type = Some(rec_type);
            prev_end_has_aux = rec_type == kind::END && rec.field_10() != 0;
            report.record_count = checked_inc(report.record_count, "record_count")?;
        }

        Ok(Self {
            body: body.window(),
            layout,
            nodes,
            first_root,
            by_ref,
            report,
        })
    }

    pub(crate) const fn layout(&self) -> RecordHeaderLayout {
        self.layout
    }

    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn walk_report(&self) -> &WalkReport {
        &self.report
    }

    pub(crate) fn get(&self, index: u32) -> Option<Record<'a>> {
        let node = self.nodes.get(usize::try_from(index).ok()?)?;
        let end = node.offset.checked_add(node.len)?;
        let bytes = self.body.get(node.offset..end)?;
        Some(Record {
            index,
            offset: node.offset,
            layout: self.layout,
            bytes,
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Record<'a>> + '_ {
        self.nodes.iter().enumerate().filter_map(|(i, node)| {
            let index = u32::try_from(i).ok()?;
            let end = node.offset.checked_add(node.len)?;
            let bytes = self.body.get(node.offset..end)?;
            Some(Record {
                index,
                offset: node.offset,
                layout: self.layout,
                bytes,
            })
        })
    }

    pub(crate) fn roots(&self) -> ChildIter<'_, 'a> {
        ChildIter {
            tree: self,
            next: self.first_root,
        }
    }

    pub(crate) fn parent(&self, index: u32) -> Option<u32> {
        let node = self.nodes.get(usize::try_from(index).ok()?)?;
        if node.parent == NO_RECORD {
            None
        } else {
            Some(node.parent)
        }
    }

    pub(crate) fn children(&self, index: u32) -> ChildIter<'_, 'a> {
        let next = usize::try_from(index)
            .ok()
            .and_then(|i| self.nodes.get(i))
            .map_or(NO_RECORD, |node| node.first_child);
        ChildIter { tree: self, next }
    }

    pub(crate) fn by_ref(&self, ref_num: u32) -> Option<u32> {
        self.by_ref.get(&ref_num).copied()
    }

    pub(crate) fn record_by_ref(&self, ref_num: u32) -> Option<Record<'a>> {
        self.get(self.by_ref(ref_num)?)
    }

    /// Nearest ancestor record of type [`kind::LAYER`].
    pub(crate) fn layer_of(&self, mut index: u32) -> Option<u32> {
        loop {
            let rec = self.get(index)?;
            if rec.rec_type() == kind::LAYER {
                return Some(index);
            }
            index = self.parent(index)?;
        }
    }
}

fn active_group_aux_tail(
    body: &[u8],
    layout: RecordHeaderLayout,
    nodes: &[RecordNode],
    frame: Option<&OpenFrame>,
) -> Option<u64> {
    const NEG_DBL_MAX_BITS: u64 = 0xffef_ffff_ffff_ffff;
    let frame = frame?;
    if frame.parent == NO_RECORD {
        return None;
    }
    let pnode = nodes.get(usize::try_from(frame.parent).ok()?)?;
    let end = pnode.offset.checked_add(pnode.len)?;
    let rec_bytes = body.get(pnode.offset..end)?;
    if rec_bytes.get(layout.off_type()).copied()? != kind::GROUP {
        return None;
    }
    let payload = rec_bytes.get(layout.header_len()..)?;
    // Group payloads store (aux_first, aux_last) directly before the unset
    // 3D bounding-box sentinel (-f64::MAX).
    let (tail_off, sentinel_off) = match layout {
        RecordHeaderLayout::V195 => (0x40, 0x48),
        RecordHeaderLayout::V200 => {
            if View::u64_le_at(payload, 0x48) == Some(NEG_DBL_MAX_BITS) {
                (0x40, 0x48)
            } else {
                (0x44, 0x4c)
            }
        }
        RecordHeaderLayout::V146 | RecordHeaderLayout::V182 => return None,
    };
    if View::u64_le_at(payload, sentinel_off) != Some(NEG_DBL_MAX_BITS) {
        return None;
    }
    View::u64_le_at(payload, tail_off).filter(|&addr| addr != 0)
}

fn record_anomaly(report: &mut WalkReport, detail: String) -> Result<(), CodecError> {
    report.tree_anomalies = checked_inc(report.tree_anomalies, "tree_anomalies")?;
    if report.first_tree_anomaly.is_none() {
        report.first_tree_anomaly = Some(detail);
    }
    Ok(())
}

/// Trim trailing pad bytes after a known PNG `IEND` chunk or JPEG `EOI` marker
/// when present at the very tail of an embedded image slice (within 16 bytes).
pub(crate) fn trim_image_tail<'a>(bytes: &'a [u8], media_type: &str) -> &'a [u8] {
    if media_type == "image/png" {
        const IEND: &[u8] = b"IEND\xae\x42\x60\x82";
        if let Some(trimmed) = memchr::memmem::rfind(bytes, IEND)
            .and_then(|pos| pos.checked_add(IEND.len()))
            .filter(|&end| bytes.len().checked_sub(end).is_some_and(|tail| tail <= 16))
            .and_then(|end| bytes.get(..end))
        {
            return trimmed;
        }
    } else if media_type == "image/jpeg" {
        let back_limit = if bytes.len() > 16 {
            bytes.len().abs_diff(16)
        } else {
            0
        };
        if let Some(trimmed) = bytes
            .get(back_limit..)
            .and_then(|tail| tail.windows(2).rposition(|pair| pair == [0xff, 0xd9]))
            .and_then(|rel| back_limit.checked_add(rel))
            .and_then(|pos| pos.checked_add(2))
            .and_then(|end| bytes.get(..end))
        {
            return trimmed;
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};

    use super::{kind, RecordHeaderLayout, RecordTree};
    use crate::test_support::build_record;

    #[test]
    fn builds_nested_tree_and_ref_lookup_across_layouts() {
        for layout in [
            RecordHeaderLayout::V146,
            RecordHeaderLayout::V182,
            RecordHeaderLayout::V195,
            RecordHeaderLayout::V200,
        ] {
            let mut body = Vec::new();
            body.extend_from_slice(&build_record(
                layout,
                kind::USER_DATA,
                0,
                0,
                0x1000,
                [1; 16],
                b"NCSW",
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::LAYER,
                1,
                0,
                0x1000,
                [2; 16],
                b"layer-body",
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::GROUP,
                5,
                2,
                0x2000,
                [3; 16],
                b"grp",
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::LINE,
                9,
                2,
                0x3000,
                [4; 16],
                b"line",
            ));
            body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x3000, [0; 16], &[]));
            body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));
            body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

            let arena = DecodeArena::new();
            let (ctx, view) =
                DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
            let work = WorkBudget::new(1024);
            let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
            assert_eq!(tree.len(), 7);
            assert!(tree.walk_report().error.is_none());
            assert_eq!(tree.walk_report().tree_anomalies, 0);
            assert_eq!(tree.roots().collect::<Vec<_>>(), vec![0, 1, 6]);
            assert_eq!(tree.children(1).collect::<Vec<_>>(), vec![2, 5]);
            assert_eq!(tree.children(2).collect::<Vec<_>>(), vec![3, 4]);
            assert_eq!(tree.parent(3), Some(2));
            assert_eq!(tree.layer_of(3), Some(1));
            assert_eq!(tree.by_ref(9), Some(3));
            let line = tree.record_by_ref(9).unwrap();
            assert_eq!(line.payload(), b"line");
            assert_eq!(line.len(), layout.header_len() + 4);
            assert_eq!(line.payload_view().remaining(), 4);
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn preserves_prefix_records_when_record_is_truncated() {
        let layout = RecordHeaderLayout::V200;
        let mut body = Vec::new();
        body.extend_from_slice(&build_record(
            layout,
            kind::USER_DATA,
            10,
            0,
            0x1000,
            [0; 16],
            b"ok",
        ));
        let mut bad = build_record(layout, kind::LINE, 11, 2, 0x1000, [0; 16], b"12345678");
        bad.truncate(bad.len() - 3);
        body.extend_from_slice(&bad);

        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        assert_eq!(tree.len(), 1);
        assert_eq!(tree.by_ref(10), Some(0));
        assert!(tree.walk_report().error.is_some());
        ctx.finish_session().unwrap();

        let (ctx, view) =
            DecodeContext::from_root_bytes(&[2, 0, 0, 0], &arena, &DecodePolicy::default())
                .unwrap();
        let tree_u32 = RecordTree::parse(&ctx, view, RecordHeaderLayout::V146, &work).unwrap();
        let desc = tree_u32.walk_report().error.as_ref().unwrap().describe();
        assert!(desc.contains("(< 4)"), "{desc}");
        ctx.finish_session().unwrap();
    }

    #[test]
    fn detects_closed_parent_address_and_post_end_push() {
        let layout = RecordHeaderLayout::V200;
        let mut body = Vec::new();
        body.extend_from_slice(&build_record(
            layout,
            kind::LAYER,
            1,
            0,
            0x1000,
            [0; 16],
            b"L1",
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::LINE,
            2,
            0,
            0x2000,
            [0; 16],
            b"child",
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));
        body.extend_from_slice(&build_record(
            layout,
            kind::LAYER,
            3,
            0,
            0x1000,
            [0; 16],
            b"L2",
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::LINE,
            4,
            0,
            0x2000,
            [0; 16],
            b"bad",
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        assert_eq!(tree.len(), 6);
        assert_eq!(tree.walk_report().tree_anomalies, 1);
        assert_eq!(tree.parent(4), None);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn attaches_post_end_user_data_matching_group_aux_tail() {
        const NEG_DBL_MAX_BITS: u64 = 0xffef_ffff_ffff_ffff;
        let layout = RecordHeaderLayout::V195;
        let mut group_payload = vec![0_u8; 0x78];
        group_payload[0x40..0x48].copy_from_slice(&0x9000_u64.to_le_bytes());
        group_payload[0x48..0x50].copy_from_slice(&NEG_DBL_MAX_BITS.to_le_bytes());

        let build_case = |end_f10: u64, ud_parent: u64| {
            let mut body = Vec::new();
            body.extend_from_slice(&build_record(
                layout,
                kind::GROUP,
                1,
                0,
                0x1000,
                [0; 16],
                &group_payload,
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::LINE,
                2,
                0,
                0x2000,
                [0; 16],
                b"line",
            ));
            let mut end_rec = build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[0; 8]);
            end_rec[0x10..0x18].copy_from_slice(&end_f10.to_le_bytes());
            body.extend_from_slice(&end_rec);
            body.extend_from_slice(&build_record(
                layout,
                kind::USER_DATA,
                0,
                0,
                ud_parent,
                [0; 16],
                b"TDMD\x05\x00ndst\x00\x00\x00\x00\x00\x00",
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::END,
                0,
                0,
                0x1000,
                [0; 16],
                &[0; 8],
            ));
            body
        };

        let arena = DecodeArena::new();
        let work = WorkBudget::new(1024);

        let valid = build_case(0x7000, 0x9000);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&valid, &arena, &DecodePolicy::default()).unwrap();
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        assert_eq!(tree.walk_report().tree_anomalies, 0);
        assert_eq!(tree.parent(3), Some(0));
        ctx.finish_session().unwrap();

        for (end_f10, ud_parent) in [(0, 0x9000), (0x7000, 0x9999)] {
            let bad = build_case(end_f10, ud_parent);
            let (ctx, view) =
                DecodeContext::from_root_bytes(&bad, &arena, &DecodePolicy::default()).unwrap();
            let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
            assert_eq!(tree.walk_report().tree_anomalies, 1);
            ctx.finish_session().unwrap();
        }
    }
}
