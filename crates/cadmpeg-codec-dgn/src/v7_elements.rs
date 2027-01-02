// SPDX-License-Identifier: Apache-2.0
//! Bentley `MicroStation` DGN V7 (ISFF) graphic element and color-table parser.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::DgnLossCode;
use crate::v7::{
    element_byte_len, is_graphic_element, read_me_i32, read_me_u32, vax_d_float_to_f64, V7Tcb,
    ELEMENT_TYPE_COLOR_TABLE, EOF_SENTINEL, MAX_V7_ELEMENTS, MAX_V7_SCAN_WORK, TCB_STANDARD_LEN,
};
use crate::v7_surface::{
    decode_quaternion_frame, parse_bspline_surface_header, parse_parametric_curve_vertices,
    parse_point_string_points, parse_raw_bspline_knot_chunk, parse_raw_bspline_weight_chunk,
    parse_surface_or_solid_header, parse_truncated_cone, reshape_poles_uv, split_surface_knots,
    V7BSplineSurface, V7TruncatedCone, ELEMENT_TYPE_BSPLINE_BOUNDARY,
    ELEMENT_TYPE_BSPLINE_SURFACE_HEADER, ELEMENT_TYPE_CURVE, ELEMENT_TYPE_POINT_STRING,
    ELEMENT_TYPE_SOLID_HEADER, ELEMENT_TYPE_SURFACE_HEADER, ELEMENT_TYPE_TRUNCATED_CONE,
    MAX_V7_BSPLINE_SURF_AXIS_KNOTS, MAX_V7_BSPLINE_SURF_TOTAL_POLES,
};

/// Byte length of the common ISFF graphic display header (18 words).
pub(crate) const GRAPHIC_HEADER_LEN: usize = 36;
/// Element type codes for supported V7 ISFF records.
pub(crate) const ELEMENT_TYPE_CELL_HEADER: u8 = 2;
pub(crate) const ELEMENT_TYPE_LINE: u8 = 3;
pub(crate) const ELEMENT_TYPE_LINE_STRING: u8 = 4;
pub(crate) const ELEMENT_TYPE_SHAPE: u8 = 6;
pub(crate) const ELEMENT_TYPE_TEXT_NODE: u8 = 7;
pub(crate) const ELEMENT_TYPE_COMPLEX_CHAIN: u8 = 12;
pub(crate) const ELEMENT_TYPE_COMPLEX_SHAPE: u8 = 14;
pub(crate) const ELEMENT_TYPE_ELLIPSE: u8 = 15;
pub(crate) const ELEMENT_TYPE_ARC: u8 = 16;
pub(crate) const ELEMENT_TYPE_TEXT: u8 = 17;
pub(crate) const ELEMENT_TYPE_BSPLINE_POLE: u8 = 21;
pub(crate) const ELEMENT_TYPE_BSPLINE_KNOT: u8 = 26;
pub(crate) const ELEMENT_TYPE_BSPLINE_CURVE_HEADER: u8 = 27;
pub(crate) const ELEMENT_TYPE_BSPLINE_WEIGHT: u8 = 28;

/// Upper bound on vertices decoded from one `LineString`, Shape, or point list.
// resource-cap: MAX_V7_VERTICES = 2
const MAX_V7_VERTICES: usize = 65_535;
/// Upper bound on child elements decoded inside one Cell, `ComplexChain`, `ComplexShape`, or `TextNode`.
// resource-cap: MAX_V7_COMPLEX_CHILDREN = 2
const MAX_V7_COMPLEX_CHILDREN: usize = 65_535;
/// Upper bound on poles decoded from one B-spline curve.
// resource-cap: MAX_V7_BSPLINE_POLES = 2
const MAX_V7_BSPLINE_POLES: usize = 4_096;
/// Upper bound on knots decoded from one B-spline curve.
// resource-cap: MAX_V7_BSPLINE_KNOTS = 2
const MAX_V7_BSPLINE_KNOTS: usize = 4_128;
/// Upper bound on nesting depth for cells and complex headers.
// resource-cap: MAX_V7_NESTING_DEPTH = 2
const MAX_V7_NESTING_DEPTH: usize = 32;

/// Minimum byte length of an ISFF Type 5 Color Table (36 header + 2 screen flag + 256*3 RGB).
const COLOR_TABLE_LEN_STANDARD: usize = 806;
/// Byte length of a Type 5 Color Table carrying an extra separate background RGB triple.
const COLOR_TABLE_LEN_WITH_BG: usize = 809;

/// ISFF angular scale: integer units per degree.
const ANGLE_UNITS_PER_DEG: f64 = 360_000.0;
/// Maximum angular sweep magnitude in ISFF units (360 degrees).
// resource-cap: MAX_SWEEP_UNITS = 1
const MAX_SWEEP_UNITS: u32 = 129_600_000;
/// Minimum non-degenerate quaternion norm accepted for 3D orientation frames.
/// Scale factor for Cell Header 2D/3D transformation matrix entries (`2^31`).
const CELL_MATRIX_SCALE: f64 = 2_147_483_648.0;
/// Scale factor for B-spline rational weights and normalized knots (`2^31 - 1`).
const BSPLINE_NORM_SCALE: f64 = 2_147_483_647.0;

/// DEC RADIX-50 character table (40 entries).
const RAD50_CHARS: &[u8; 40] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ$.?0123456789";

/// Common 36-byte ISFF graphic display header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct V7GraphicHeader {
    pub(crate) etype: u8,
    pub(crate) level: u8,
    pub(crate) complex: bool,
    pub(crate) range_low: [i32; 3],
    pub(crate) range_high: [i32; 3],
    pub(crate) graphic_group: u16,
    pub(crate) index_to_attrib: u16,
    pub(crate) properties: u16,
    pub(crate) color_index: u8,
    pub(crate) weight: u8,
    pub(crate) style: u8,
}

/// Resolved 256-entry V7 color table with background color.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct V7ColorTable {
    pub(crate) colors: [[u8; 3]; 256],
    pub(crate) background: [u8; 3],
    pub(crate) from_element: bool,
}

impl V7ColorTable {
    /// Standard default `MicroStation` V7 color palette used when no Type 5 color table is present.
    pub(crate) fn default_palette() -> Self {
        let mut colors = [[255_u8, 255_u8, 255_u8]; 256];
        let base: [[u8; 3]; 16] = [
            [255, 255, 255],
            [0, 0, 255],
            [0, 255, 0],
            [255, 0, 0],
            [255, 255, 0],
            [255, 0, 255],
            [255, 127, 0],
            [0, 255, 255],
            [160, 160, 160],
            [128, 128, 255],
            [128, 255, 128],
            [255, 128, 128],
            [255, 255, 128],
            [255, 128, 255],
            [255, 192, 128],
            [128, 255, 255],
        ];
        colors[..16].copy_from_slice(&base);
        for (idx, slot) in colors.iter_mut().enumerate().skip(16) {
            let r = u8::try_from(idx % 256).unwrap_or(0);
            let g = u8::try_from((idx.checked_mul(3).unwrap_or(0)) % 256).unwrap_or(0);
            let b = u8::try_from((idx.checked_mul(7).unwrap_or(0)) % 256).unwrap_or(0);
            *slot = [r, g, b];
        }
        colors[255] = [0, 0, 0];
        Self {
            colors,
            background: [0, 0, 0],
            from_element: false,
        }
    }

    pub(crate) fn rgb(&self, index: u8) -> [u8; 3] {
        self.colors[usize::from(index)]
    }
}

/// Decoded V7 ISFF graphic element payload (coordinates and lengths remain in raw UORs).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum V7Element {
    Line {
        header: V7GraphicHeader,
        p0_uor: [f64; 3],
        p1_uor: [f64; 3],
    },
    LineString {
        header: V7GraphicHeader,
        vertices_uor: Vec<[f64; 3]>,
    },
    Shape {
        header: V7GraphicHeader,
        vertices_uor: Vec<[f64; 3]>,
    },
    Ellipse {
        header: V7GraphicHeader,
        primary_uor: f64,
        secondary_uor: f64,
        frame: [[f64; 3]; 3],
        origin_uor: [f64; 3],
    },
    Arc {
        header: V7GraphicHeader,
        start_rad: f64,
        sweep_rad: f64,
        primary_uor: f64,
        secondary_uor: f64,
        frame: [[f64; 3]; 3],
        origin_uor: [f64; 3],
    },
    Text {
        header: V7GraphicHeader,
        font: u8,
        justification: u8,
        length_mult: i32,
        height_mult: i32,
        frame: [[f64; 3]; 3],
        origin_uor: [f64; 3],
        text: String,
    },
    TextNode {
        header: V7GraphicHeader,
        node_number: u16,
        font: u8,
        justification: u8,
        line_spacing: i32,
        length_mult: i32,
        height_mult: i32,
        frame: [[f64; 3]; 3],
        origin_uor: [f64; 3],
        children: Vec<V7Element>,
    },
    ComplexChain {
        header: V7GraphicHeader,
        children: Vec<V7Element>,
    },
    ComplexShape {
        header: V7GraphicHeader,
        children: Vec<V7Element>,
    },
    Cell {
        header: V7GraphicHeader,
        name: String,
        class: u16,
        matrix: [[f64; 3]; 3],
        origin_uor: [f64; 3],
        children: Vec<V7Element>,
    },
    BSplineCurve {
        header: V7GraphicHeader,
        order: u8,
        closed: bool,
        rational: bool,
        poles_uor: Vec<[f64; 3]>,
        knots: Option<Vec<f64>>,
        weights: Option<Vec<f64>>,
    },
    ParametricCurve {
        header: V7GraphicHeader,
        vertices_uor: Vec<[f64; 3]>,
    },
    PointString {
        header: V7GraphicHeader,
        points_uor: Vec<[f64; 3]>,
    },
    TruncatedCone {
        header: V7GraphicHeader,
        data: V7TruncatedCone,
    },
    BSplineSurface {
        header: V7GraphicHeader,
        data: V7BSplineSurface,
    },
    SurfaceOrSolid {
        header: V7GraphicHeader,
        is_solid: bool,
        subtype: u8,
        bound_elems: u8,
        sweep_rad: Option<f64>,
        children: Vec<V7Element>,
    },
}

/// Termination reason for scanning a V7 ISFF element stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanStatus {
    Complete,
    EofSentinel,
    TruncatedTail,
    Capped,
}

/// Complete bounded parse result of a V7 ISFF element stream.
#[derive(Debug, Clone)]
pub(crate) struct V7ParseResult {
    pub(crate) color_table: V7ColorTable,
    pub(crate) elements: Vec<V7Element>,
    pub(crate) unsupported_types: BTreeSet<u8>,
    pub(crate) unsupported_count: usize,
    pub(crate) malformed_count: usize,
    pub(crate) element_count: usize,
    pub(crate) graphic_count: usize,
    pub(crate) deleted_count: usize,
    pub(crate) color_table_present: bool,
    pub(crate) has_eof_sentinel: bool,
    pub(crate) element_types: BTreeSet<u8>,
}

struct Parser<'a> {
    bytes: &'a [u8],
    is_3d: bool,
    work: WorkBudget,
    color_table: V7ColorTable,
    unsupported_types: BTreeSet<u8>,
    unsupported_count: usize,
    malformed_count: usize,
    element_count: usize,
    graphic_count: usize,
    deleted_count: usize,
    color_table_present: bool,
    element_types: BTreeSet<u8>,
    status: ScanStatus,
}

#[derive(Debug, Clone, Copy)]
struct RawHeader {
    start: usize,
    end: usize,
    deleted: bool,
    complex: bool,
    etype: u8,
    level: u8,
}

/// Parses the full V7 ISFF element stream with explicit bounds and work budget.
pub(crate) fn parse_elements(
    root: View<'_>,
    tcb: &V7Tcb,
    losses: &mut Vec<LossNote>,
) -> V7ParseResult {
    let mut parser = Parser {
        bytes: root.window(),
        is_3d: tcb.dimension == 3,
        work: WorkBudget::new(MAX_V7_SCAN_WORK),
        color_table: V7ColorTable::default_palette(),
        unsupported_types: BTreeSet::new(),
        unsupported_count: 0,
        malformed_count: 0,
        element_count: 0,
        graphic_count: 0,
        deleted_count: 0,
        color_table_present: false,
        element_types: BTreeSet::new(),
        status: ScanStatus::Complete,
    };

    if tcb.element_len != TCB_STANDARD_LEN {
        losses.push(DgnLossCode::ContainerNoncanonical.note(format!(
            "initial V7 TCB element spans {} bytes instead of the standard {TCB_STANDARD_LEN} bytes",
            tcb.element_len
        )));
    }

    let mut elements = Vec::new();
    let mut offset = 0usize;
    while offset < parser.bytes.len() {
        let Some(raw) = parser.next_raw_header(offset) else {
            break;
        };
        if raw.deleted {
            parser.bump_deleted();
            offset = raw.end;
            continue;
        }
        if raw.etype == ELEMENT_TYPE_COLOR_TABLE {
            parser.color_table_present = true;
            if let Some(elem) = parser.bytes.get(raw.start..raw.end) {
                if let Some(table) = parse_color_table(elem) {
                    parser.color_table = table;
                } else {
                    losses.push(DgnLossCode::MetadataUnreadable.note(format!(
                        "V7 Type 5 color table at byte offset {} spans {} bytes (expected at least {COLOR_TABLE_LEN_STANDARD}); falling back to default palette",
                        raw.start,
                        elem.len()
                    )));
                }
            }
            offset = raw.end;
            continue;
        }
        if !is_graphic_element(raw.etype) {
            offset = raw.end;
            continue;
        }
        parser.bump_graphic();
        let (parsed, next_offset) = parser.parse_graphic(raw, 0);
        if let Some(elem) = parsed {
            elements.push(elem);
        }
        offset = next_offset;
        if parser.status == ScanStatus::Capped {
            break;
        }
    }

    match parser.status {
        ScanStatus::Capped => {
            losses.push(DgnLossCode::BodyScanCapped.note(format!(
                "V7 element stream scan stopped at offset {offset} after {} elements",
                parser.element_count
            )));
        }
        ScanStatus::TruncatedTail => {
            losses.push(DgnLossCode::ContainerNoncanonical.note(format!(
                "V7 element stream ends with a truncated element at byte offset {offset}"
            )));
        }
        ScanStatus::Complete => {
            losses.push(
                DgnLossCode::ContainerNoncanonical
                    .note("V7 element stream omits the trailing 0xFFFF EOF sentinel"),
            );
        }
        ScanStatus::EofSentinel => {}
    }

    V7ParseResult {
        color_table: parser.color_table,
        elements,
        unsupported_types: parser.unsupported_types,
        unsupported_count: parser.unsupported_count,
        malformed_count: parser.malformed_count,
        element_count: parser.element_count,
        graphic_count: parser.graphic_count,
        deleted_count: parser.deleted_count,
        color_table_present: parser.color_table_present,
        has_eof_sentinel: parser.status == ScanStatus::EofSentinel,
        element_types: parser.element_types,
    }
}

impl Parser<'_> {
    fn peek_raw_header(&self, offset: usize) -> Option<RawHeader> {
        let w0 = View::u16_le_at(self.bytes, offset)?;
        if w0 == EOF_SENTINEL {
            return None;
        }
        let wtf = offset
            .checked_add(2)
            .and_then(|off| View::u16_le_at(self.bytes, off))?;
        let byte_len = element_byte_len(wtf)?;
        let end = offset.checked_add(byte_len)?;
        if end > self.bytes.len() {
            return None;
        }
        let deleted = (w0 >> 15) & 1 != 0;
        let complex = (w0 >> 7) & 1 != 0;
        let etype = w0.to_le_bytes()[1] & 0x7F;
        let level = w0.to_le_bytes()[0] & 0x3F;
        Some(RawHeader {
            start: offset,
            end,
            deleted,
            complex,
            etype,
            level,
        })
    }

    fn next_raw_header(&mut self, offset: usize) -> Option<RawHeader> {
        if self.element_count >= MAX_V7_ELEMENTS || !self.work.charge() {
            self.status = ScanStatus::Capped;
            return None;
        }
        let Some(w0) = View::u16_le_at(self.bytes, offset) else {
            self.status = ScanStatus::TruncatedTail;
            return None;
        };
        if w0 == EOF_SENTINEL {
            self.status = ScanStatus::EofSentinel;
            return None;
        }
        let Some(wtf) = offset
            .checked_add(2)
            .and_then(|off| View::u16_le_at(self.bytes, off))
        else {
            self.status = ScanStatus::TruncatedTail;
            return None;
        };
        let Some(byte_len) = element_byte_len(wtf) else {
            self.status = ScanStatus::TruncatedTail;
            return None;
        };
        let Some(end) = offset.checked_add(byte_len) else {
            self.status = ScanStatus::TruncatedTail;
            return None;
        };
        if end > self.bytes.len() {
            self.status = ScanStatus::TruncatedTail;
            return None;
        }
        let Some(next_count) = self.element_count.checked_add(1) else {
            self.status = ScanStatus::Capped;
            return None;
        };
        self.element_count = next_count;
        let deleted = (w0 >> 15) & 1 != 0;
        let complex = (w0 >> 7) & 1 != 0;
        let etype = w0.to_le_bytes()[1] & 0x7F;
        let level = w0.to_le_bytes()[0] & 0x3F;
        self.element_types.insert(etype);
        Some(RawHeader {
            start: offset,
            end,
            deleted,
            complex,
            etype,
            level,
        })
    }

    fn bump_deleted(&mut self) {
        if let Some(next) = self.deleted_count.checked_add(1) {
            self.deleted_count = next;
        } else {
            self.status = ScanStatus::Capped;
        }
    }

    fn bump_graphic(&mut self) {
        if let Some(next) = self.graphic_count.checked_add(1) {
            self.graphic_count = next;
        } else {
            self.status = ScanStatus::Capped;
        }
    }

    fn bump_malformed(&mut self) {
        if let Some(next) = self.malformed_count.checked_add(1) {
            self.malformed_count = next;
        }
    }

    fn bump_unsupported(&mut self, etype: u8) {
        self.unsupported_types.insert(etype);
        if let Some(next) = self.unsupported_count.checked_add(1) {
            self.unsupported_count = next;
        }
    }

    fn parse_graphic(&mut self, raw: RawHeader, depth: usize) -> (Option<V7Element>, usize) {
        if depth >= MAX_V7_NESTING_DEPTH {
            self.bump_malformed();
            return (None, raw.end);
        }
        let Some(elem) = self.bytes.get(raw.start..raw.end) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let Some(header) = parse_graphic_header(elem, raw) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        match raw.etype {
            ELEMENT_TYPE_LINE => {
                let parsed = parse_line(elem, header, self.is_3d);
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_LINE_STRING => {
                let parsed = parse_vertex_list(elem, header, self.is_3d, false);
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_SHAPE => {
                let parsed = parse_vertex_list(elem, header, self.is_3d, true);
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_ELLIPSE => {
                let parsed = parse_ellipse(elem, header, self.is_3d);
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_ARC => {
                let parsed = parse_arc(elem, header, self.is_3d);
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_TEXT => {
                let parsed = parse_text(elem, header, self.is_3d);
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_TEXT_NODE => self.parse_text_node(raw, elem, header, depth),
            ELEMENT_TYPE_COMPLEX_CHAIN => self.parse_complex_group(raw, elem, header, false, depth),
            ELEMENT_TYPE_COMPLEX_SHAPE => self.parse_complex_group(raw, elem, header, true, depth),
            ELEMENT_TYPE_CELL_HEADER => self.parse_cell(raw, elem, header, depth),
            ELEMENT_TYPE_CURVE => {
                let parsed =
                    parse_parametric_curve_vertices(elem, self.is_3d).map(|vertices_uor| {
                        V7Element::ParametricCurve {
                            header,
                            vertices_uor,
                        }
                    });
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_POINT_STRING => {
                let parsed = parse_point_string_points(elem, self.is_3d)
                    .map(|points_uor| V7Element::PointString { header, points_uor });
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_TRUNCATED_CONE => {
                let parsed = parse_truncated_cone(elem)
                    .map(|data| V7Element::TruncatedCone { header, data });
                if parsed.is_none() {
                    self.bump_malformed();
                }
                (parsed, raw.end)
            }
            ELEMENT_TYPE_BSPLINE_SURFACE_HEADER => self.parse_bspline_surface(raw, elem, header),
            ELEMENT_TYPE_SURFACE_HEADER => {
                self.parse_surface_or_solid(raw, elem, header, false, depth)
            }
            ELEMENT_TYPE_SOLID_HEADER => {
                self.parse_surface_or_solid(raw, elem, header, true, depth)
            }
            ELEMENT_TYPE_BSPLINE_CURVE_HEADER => self.parse_bspline_curve(raw, elem, header),
            other => {
                self.bump_unsupported(other);
                (None, raw.end)
            }
        }
    }

    fn parse_complex_group(
        &mut self,
        raw: RawHeader,
        elem: &[u8],
        header: V7GraphicHeader,
        is_shape: bool,
        depth: usize,
    ) -> (Option<V7Element>, usize) {
        let Some(totlength) = View::u16_le_at(elem, GRAPHIC_HEADER_LEN) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let Some(numelems) = View::u16_le_at(elem, 38) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let expected_children = usize::from(numelems);
        if expected_children > MAX_V7_COMPLEX_CHILDREN {
            self.bump_malformed();
            return (None, raw.end);
        }
        let group_end = totlength_end(raw.start, 38, totlength, self.bytes.len());
        let mut children = Vec::new();
        let mut offset = raw.end;
        let mut consumed = 0usize;
        let Some(next_depth) = depth.checked_add(1) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        while consumed < expected_children && offset < self.bytes.len() {
            if let Some(limit) = group_end {
                if offset >= limit {
                    break;
                }
            }
            let Some(peek) = self.peek_raw_header(offset) else {
                break;
            };
            if !peek.complex && consumed > 0 {
                break;
            }
            let Some(child_raw) = self.next_raw_header(offset) else {
                break;
            };
            let Some(next_consumed) = consumed.checked_add(1) else {
                break;
            };
            consumed = next_consumed;
            if child_raw.deleted {
                self.bump_deleted();
                offset = child_raw.end;
                continue;
            }
            if is_graphic_element(child_raw.etype) {
                self.bump_graphic();
                let (child, next_off) = self.parse_graphic(child_raw, next_depth);
                if let Some(elem) = child {
                    children.push(elem);
                }
                offset = next_off;
            } else {
                offset = child_raw.end;
            }
            if self.status == ScanStatus::Capped {
                break;
            }
        }
        if consumed < expected_children {
            self.bump_malformed();
        }
        let node = if is_shape {
            V7Element::ComplexShape { header, children }
        } else {
            V7Element::ComplexChain { header, children }
        };
        (Some(node), offset)
    }

    fn parse_text_node(
        &mut self,
        raw: RawHeader,
        elem: &[u8],
        header: V7GraphicHeader,
        depth: usize,
    ) -> (Option<V7Element>, usize) {
        let min_len = if self.is_3d { 86 } else { 70 };
        if elem.len() < min_len {
            self.bump_malformed();
            return (None, raw.end);
        }
        let (
            Some(totlength),
            Some(numelems),
            Some(node_number),
            Some(&font),
            Some(&justification),
            Some(line_spacing),
            Some(length_mult),
            Some(height_mult),
        ) = (
            View::u16_le_at(elem, 36),
            View::u16_le_at(elem, 38),
            View::u16_le_at(elem, 40),
            elem.get(44),
            elem.get(45),
            read_me_i32(elem, 46),
            read_me_i32(elem, 50),
            read_me_i32(elem, 54),
        )
        else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let Some((frame, origin_uor)) = parse_orientation_and_me_origin(elem, 58, self.is_3d)
        else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let expected_children = usize::from(numelems);
        if expected_children > MAX_V7_COMPLEX_CHILDREN {
            self.bump_malformed();
            return (None, raw.end);
        }
        let group_end = totlength_end(raw.start, 38, totlength, self.bytes.len());
        let mut children = Vec::new();
        let mut offset = raw.end;
        let mut consumed = 0usize;
        let Some(next_depth) = depth.checked_add(1) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        while consumed < expected_children && offset < self.bytes.len() {
            if let Some(limit) = group_end {
                if offset >= limit {
                    break;
                }
            }
            let Some(peek) = self.peek_raw_header(offset) else {
                break;
            };
            if !peek.complex && peek.etype != ELEMENT_TYPE_TEXT {
                break;
            }
            let Some(child_raw) = self.next_raw_header(offset) else {
                break;
            };
            let Some(next_consumed) = consumed.checked_add(1) else {
                break;
            };
            consumed = next_consumed;
            if child_raw.deleted {
                self.bump_deleted();
                offset = child_raw.end;
                continue;
            }
            if is_graphic_element(child_raw.etype) {
                self.bump_graphic();
                let (child, next_off) = self.parse_graphic(child_raw, next_depth);
                if let Some(elem) = child {
                    children.push(elem);
                }
                offset = next_off;
            } else {
                offset = child_raw.end;
            }
            if self.status == ScanStatus::Capped {
                break;
            }
        }
        (
            Some(V7Element::TextNode {
                header,
                node_number,
                font,
                justification,
                line_spacing,
                length_mult,
                height_mult,
                frame,
                origin_uor,
                children,
            }),
            offset,
        )
    }

    fn parse_cell(
        &mut self,
        raw: RawHeader,
        elem: &[u8],
        header: V7GraphicHeader,
        depth: usize,
    ) -> (Option<V7Element>, usize) {
        let min_len = if self.is_3d { 124 } else { 92 };
        if elem.len() < min_len {
            self.bump_malformed();
            return (None, raw.end);
        }
        let (Some(totlength), Some(name_w0), Some(name_w1), Some(class)) = (
            View::u16_le_at(elem, 36),
            View::u16_le_at(elem, 38),
            View::u16_le_at(elem, 40),
            View::u16_le_at(elem, 42),
        ) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let name = decode_rad50_name(name_w0, name_w1);
        let (matrix, origin_uor) = if self.is_3d {
            let Some(m) = read_cell_matrix_3d(elem, 76) else {
                self.bump_malformed();
                return (None, raw.end);
            };
            let Some(origin) = read_me_point(elem, 112, true) else {
                self.bump_malformed();
                return (None, raw.end);
            };
            (m, origin)
        } else {
            let Some(m) = read_cell_matrix_2d(elem, 68) else {
                self.bump_malformed();
                return (None, raw.end);
            };
            let Some(origin) = read_me_point(elem, 84, false) else {
                self.bump_malformed();
                return (None, raw.end);
            };
            (m, origin)
        };
        let group_end = totlength_end(raw.start, 38, totlength, self.bytes.len());
        let mut children = Vec::new();
        let mut offset = raw.end;
        let mut consumed = 0usize;
        let Some(next_depth) = depth.checked_add(1) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        while consumed < MAX_V7_COMPLEX_CHILDREN && offset < self.bytes.len() {
            if let Some(limit) = group_end {
                if offset >= limit {
                    break;
                }
            }
            let Some(peek) = self.peek_raw_header(offset) else {
                break;
            };
            if !peek.complex && group_end.is_none() {
                break;
            }
            if !peek.complex && peek.etype != ELEMENT_TYPE_CELL_HEADER && group_end.is_some() {
                // Stop if a non-complex top-level element is encountered unexpectedly.
                break;
            }
            if !peek.complex {
                break;
            }
            let Some(child_raw) = self.next_raw_header(offset) else {
                break;
            };
            let Some(next_consumed) = consumed.checked_add(1) else {
                break;
            };
            consumed = next_consumed;
            if child_raw.deleted {
                self.bump_deleted();
                offset = child_raw.end;
                continue;
            }
            if is_graphic_element(child_raw.etype) {
                self.bump_graphic();
                let (child, next_off) = self.parse_graphic(child_raw, next_depth);
                if let Some(elem) = child {
                    children.push(elem);
                }
                offset = next_off;
            } else {
                offset = child_raw.end;
            }
            if self.status == ScanStatus::Capped {
                break;
            }
        }
        (
            Some(V7Element::Cell {
                header,
                name,
                class,
                matrix,
                origin_uor,
                children,
            }),
            offset,
        )
    }

    fn parse_bspline_curve(
        &mut self,
        raw: RawHeader,
        elem: &[u8],
        header: V7GraphicHeader,
    ) -> (Option<V7Element>, usize) {
        if elem.len() < 46 {
            self.bump_malformed();
            return (None, raw.end);
        }
        let (Some(desc_words), Some(&flags), Some(num_poles_u16), Some(num_knots_u16)) = (
            read_me_u32(elem, 36),
            elem.get(40),
            View::u16_le_at(elem, 42),
            View::u16_le_at(elem, 44),
        ) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let order_offset = flags & 0x0F;
        let Some(order) = order_offset.checked_add(2) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let rational = (flags & 0x40) != 0;
        let closed = (flags & 0x80) != 0;
        let num_poles = usize::from(num_poles_u16);
        let num_knots = usize::from(num_knots_u16);
        if num_poles < usize::from(order)
            || num_poles > MAX_V7_BSPLINE_POLES
            || num_knots > MAX_V7_BSPLINE_KNOTS
        {
            self.bump_malformed();
            return (None, raw.end);
        }

        let group_end = if desc_words > 0 {
            usize::try_from(desc_words)
                .ok()
                .and_then(|w| w.checked_mul(2))
                .and_then(|b| {
                    raw.start
                        .checked_add(40)
                        .and_then(|base| base.checked_add(b))
                })
                .map(|limit| limit.min(self.bytes.len()))
        } else {
            None
        };

        let mut poles_uor: Option<Vec<[f64; 3]>> = None;
        let mut knots: Option<Vec<f64>> = None;
        let mut weights: Option<Vec<f64>> = None;
        let mut offset = raw.end;
        let mut child_malformed = false;

        while offset < self.bytes.len() {
            if let Some(limit) = group_end {
                if offset >= limit {
                    break;
                }
            }
            let Some(peek) = self.peek_raw_header(offset) else {
                break;
            };
            let is_bspline_child = matches!(
                peek.etype,
                ELEMENT_TYPE_BSPLINE_POLE | ELEMENT_TYPE_BSPLINE_KNOT | ELEMENT_TYPE_BSPLINE_WEIGHT
            );
            if !is_bspline_child {
                break;
            }
            if !peek.complex && group_end.is_none() {
                break;
            }
            let Some(child_raw) = self.next_raw_header(offset) else {
                break;
            };
            offset = child_raw.end;
            if child_raw.deleted {
                self.bump_deleted();
                continue;
            }
            self.bump_graphic();
            let Some(child_bytes) = self.bytes.get(child_raw.start..child_raw.end) else {
                child_malformed = true;
                continue;
            };
            match child_raw.etype {
                ELEMENT_TYPE_BSPLINE_POLE => {
                    if let Some(parsed) = parse_bspline_poles(child_bytes, self.is_3d) {
                        poles_uor = Some(parsed);
                    } else {
                        child_malformed = true;
                    }
                }
                ELEMENT_TYPE_BSPLINE_KNOT => {
                    if let Some(parsed) = parse_bspline_knots(child_bytes, num_knots) {
                        knots = Some(parsed);
                    } else {
                        child_malformed = true;
                    }
                }
                ELEMENT_TYPE_BSPLINE_WEIGHT => {
                    if let Some(parsed) = parse_bspline_weights(child_bytes, num_poles) {
                        weights = Some(parsed);
                    } else {
                        child_malformed = true;
                    }
                }
                _ => {}
            }
        }

        let Some(poles_uor) = poles_uor else {
            self.bump_malformed();
            return (None, offset);
        };
        if poles_uor.len() != num_poles || child_malformed {
            self.bump_malformed();
            return (None, offset);
        }
        if rational && weights.as_ref().is_none_or(|w| w.len() != num_poles) {
            self.bump_malformed();
            return (None, offset);
        }

        (
            Some(V7Element::BSplineCurve {
                header,
                order,
                closed,
                rational,
                poles_uor,
                knots,
                weights,
            }),
            offset,
        )
    }

    fn parse_bspline_surface(
        &mut self,
        raw: RawHeader,
        elem: &[u8],
        header: V7GraphicHeader,
    ) -> (Option<V7Element>, usize) {
        let Some(surf_hdr) = parse_bspline_surface_header(elem) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let group_end = if surf_hdr.desc_words > 0 {
            usize::try_from(surf_hdr.desc_words)
                .ok()
                .and_then(|w| w.checked_mul(2))
                .and_then(|b| {
                    raw.start
                        .checked_add(40)
                        .and_then(|base| base.checked_add(b))
                })
                .map(|limit| limit.min(self.bytes.len()))
        } else {
            None
        };
        let expected_poles = surf_hdr
            .num_poles_u
            .checked_mul(surf_hdr.num_poles_v)
            .unwrap_or(0);
        let mut flat_poles: Vec<[f64; 3]> = Vec::new();
        let mut flat_weights: Vec<f64> = Vec::new();
        let mut knot_chunks: Vec<Vec<f64>> = Vec::new();
        let mut saw_bound_child = false;
        let mut child_malformed = false;
        let mut offset = raw.end;

        while offset < self.bytes.len() {
            if let Some(limit) = group_end {
                if offset >= limit {
                    break;
                }
            }
            let Some(peek) = self.peek_raw_header(offset) else {
                break;
            };
            let is_surf_child = matches!(
                peek.etype,
                ELEMENT_TYPE_BSPLINE_POLE
                    | ELEMENT_TYPE_BSPLINE_KNOT
                    | ELEMENT_TYPE_BSPLINE_WEIGHT
                    | ELEMENT_TYPE_BSPLINE_BOUNDARY
            );
            if !is_surf_child {
                break;
            }
            if !peek.complex && group_end.is_none() {
                break;
            }
            let Some(child_raw) = self.next_raw_header(offset) else {
                break;
            };
            offset = child_raw.end;
            if child_raw.deleted {
                self.bump_deleted();
                continue;
            }
            self.bump_graphic();
            let Some(child_bytes) = self.bytes.get(child_raw.start..child_raw.end) else {
                child_malformed = true;
                continue;
            };
            match child_raw.etype {
                ELEMENT_TYPE_BSPLINE_POLE => {
                    if let Some(parsed) = parse_bspline_poles_bounded(
                        child_bytes,
                        self.is_3d,
                        MAX_V7_BSPLINE_SURF_TOTAL_POLES,
                    ) {
                        if flat_poles
                            .len()
                            .checked_add(parsed.len())
                            .is_some_and(|n| n <= MAX_V7_BSPLINE_SURF_TOTAL_POLES)
                        {
                            flat_poles.extend(parsed);
                        } else {
                            child_malformed = true;
                        }
                    } else {
                        child_malformed = true;
                    }
                }
                ELEMENT_TYPE_BSPLINE_KNOT => {
                    let max_k = MAX_V7_BSPLINE_SURF_AXIS_KNOTS
                        .checked_mul(2)
                        .unwrap_or(MAX_V7_BSPLINE_SURF_AXIS_KNOTS);
                    if let Some(parsed) =
                        parse_raw_bspline_knot_chunk(child_bytes, max_k, BSPLINE_NORM_SCALE)
                    {
                        knot_chunks.push(parsed);
                    } else {
                        child_malformed = true;
                    }
                }
                ELEMENT_TYPE_BSPLINE_WEIGHT => {
                    if let Some(parsed) = parse_raw_bspline_weight_chunk(
                        child_bytes,
                        MAX_V7_BSPLINE_SURF_TOTAL_POLES,
                        BSPLINE_NORM_SCALE,
                    ) {
                        if flat_weights
                            .len()
                            .checked_add(parsed.len())
                            .is_some_and(|n| n <= MAX_V7_BSPLINE_SURF_TOTAL_POLES)
                        {
                            flat_weights.extend(parsed);
                        } else {
                            child_malformed = true;
                        }
                    } else {
                        child_malformed = true;
                    }
                }
                ELEMENT_TYPE_BSPLINE_BOUNDARY => {
                    saw_bound_child = true;
                }
                _ => {}
            }
            if self.status == ScanStatus::Capped {
                break;
            }
        }

        if child_malformed || expected_poles == 0 || flat_poles.len() != expected_poles {
            self.bump_malformed();
            return (None, offset);
        }
        let Some(poles_uor) =
            reshape_poles_uv(&flat_poles, surf_hdr.num_poles_u, surf_hdr.num_poles_v)
        else {
            self.bump_malformed();
            return (None, offset);
        };
        let weights = if surf_hdr.rational {
            if flat_weights.len() != expected_poles {
                self.bump_malformed();
                return (None, offset);
            }
            let Some(grid) =
                reshape_poles_uv(&flat_weights, surf_hdr.num_poles_u, surf_hdr.num_poles_v)
            else {
                self.bump_malformed();
                return (None, offset);
            };
            Some(grid)
        } else {
            None
        };
        let (u_knots, v_knots) =
            split_surface_knots(&knot_chunks, surf_hdr.num_knots_u, surf_hdr.num_knots_v);
        (
            Some(V7Element::BSplineSurface {
                header,
                data: V7BSplineSurface {
                    u_order: surf_hdr.u_order,
                    v_order: surf_hdr.v_order,
                    u_closed: surf_hdr.u_closed,
                    v_closed: surf_hdr.v_closed,
                    rational: surf_hdr.rational,
                    num_poles_u: surf_hdr.num_poles_u,
                    num_poles_v: surf_hdr.num_poles_v,
                    poles_uor,
                    u_knots,
                    v_knots,
                    weights,
                    trim_boundaries: (surf_hdr.num_bounds > 0 || saw_bound_child)
                        .then_some(surf_hdr.num_bounds),
                },
            }),
            offset,
        )
    }

    fn parse_surface_or_solid(
        &mut self,
        raw: RawHeader,
        elem: &[u8],
        header: V7GraphicHeader,
        is_solid: bool,
        depth: usize,
    ) -> (Option<V7Element>, usize) {
        let Some(surf_hdr) = parse_surface_or_solid_header(elem) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let expected_children = usize::from(surf_hdr.numelems);
        let group_end = totlength_end(raw.start, 38, surf_hdr.totlength, self.bytes.len());
        let Some(next_depth) = depth.checked_add(1) else {
            self.bump_malformed();
            return (None, raw.end);
        };
        let mut children = Vec::new();
        let mut offset = raw.end;
        let mut consumed = 0usize;
        while consumed < expected_children && offset < self.bytes.len() {
            if let Some(limit) = group_end {
                if offset >= limit {
                    break;
                }
            }
            let Some(peek) = self.peek_raw_header(offset) else {
                break;
            };
            if !peek.complex && consumed > 0 {
                break;
            }
            let Some(child_raw) = self.next_raw_header(offset) else {
                break;
            };
            let Some(next_consumed) = consumed.checked_add(1) else {
                break;
            };
            consumed = next_consumed;
            if child_raw.deleted {
                self.bump_deleted();
                offset = child_raw.end;
                continue;
            }
            if is_graphic_element(child_raw.etype) {
                self.bump_graphic();
                let (child, next_off) = self.parse_graphic(child_raw, next_depth);
                if let Some(elem) = child {
                    children.push(elem);
                }
                offset = next_off;
            } else {
                offset = child_raw.end;
            }
            if self.status == ScanStatus::Capped {
                break;
            }
        }
        (
            Some(V7Element::SurfaceOrSolid {
                header,
                is_solid,
                subtype: surf_hdr.subtype,
                bound_elems: surf_hdr.bound_elems,
                sweep_rad: surf_hdr.sweep_rad,
                children,
            }),
            offset,
        )
    }
}

fn totlength_end(start: usize, base_off: usize, totlength: u16, file_len: usize) -> Option<usize> {
    if totlength == 0 {
        return None;
    }
    let span = usize::from(totlength).checked_mul(2)?;
    let end = start.checked_add(base_off)?.checked_add(span)?;
    Some(end.min(file_len))
}

fn parse_graphic_header(elem: &[u8], raw: RawHeader) -> Option<V7GraphicHeader> {
    if elem.len() < GRAPHIC_HEADER_LEN {
        return None;
    }
    let range_low = [
        read_me_i32(elem, 4)?,
        read_me_i32(elem, 8)?,
        read_me_i32(elem, 12)?,
    ];
    let range_high = [
        read_me_i32(elem, 16)?,
        read_me_i32(elem, 20)?,
        read_me_i32(elem, 24)?,
    ];
    let graphic_group = View::u16_le_at(elem, 28)?;
    let index_to_attrib = View::u16_le_at(elem, 30)?;
    let properties = View::u16_le_at(elem, 32)?;
    let symbology = View::u16_le_at(elem, 34)?;
    let style = u8::try_from(symbology & 0x07).ok()?;
    let weight = u8::try_from((symbology >> 3) & 0x1F).ok()?;
    let color_index = u8::try_from((symbology >> 8) & 0xFF).ok()?;
    Some(V7GraphicHeader {
        etype: raw.etype,
        level: raw.level,
        complex: raw.complex,
        range_low,
        range_high,
        graphic_group,
        index_to_attrib,
        properties,
        color_index,
        weight,
        style,
    })
}

fn parse_color_table(elem: &[u8]) -> Option<V7ColorTable> {
    if elem.len() < COLOR_TABLE_LEN_STANDARD {
        return None;
    }
    let mut colors = [[0_u8; 3]; 256];
    if elem.len() >= COLOR_TABLE_LEN_WITH_BG {
        let bg = elem.get(38..41)?;
        let background = [bg[0], bg[1], bg[2]];
        let table = elem.get(41..COLOR_TABLE_LEN_WITH_BG)?;
        for (idx, chunk) in table.chunks_exact(3).enumerate() {
            colors[idx] = [chunk[0], chunk[1], chunk[2]];
        }
        return Some(V7ColorTable {
            colors,
            background,
            from_element: true,
        });
    }
    // Standard 806-byte ISFF Type 5: entry 0 (bytes 38..41) is background (index 255),
    // and entries 1..=255 (bytes 41..806) are color indices 0..=254.
    let bg = elem.get(38..41)?;
    let background = [bg[0], bg[1], bg[2]];
    let table = elem.get(41..COLOR_TABLE_LEN_STANDARD)?;
    for (idx, chunk) in table.chunks_exact(3).enumerate() {
        colors[idx] = [chunk[0], chunk[1], chunk[2]];
    }
    colors[255] = background;
    Some(V7ColorTable {
        colors,
        background,
        from_element: true,
    })
}

fn read_me_point(elem: &[u8], offset: usize, is_3d: bool) -> Option<[f64; 3]> {
    let x = f64::from(read_me_i32(elem, offset)?);
    let y = f64::from(read_me_i32(elem, offset.checked_add(4)?)?);
    let z = if is_3d {
        f64::from(read_me_i32(elem, offset.checked_add(8)?)?)
    } else {
        0.0
    };
    Some([x, y, z])
}

fn read_vax_point(elem: &[u8], offset: usize, is_3d: bool) -> Option<[f64; 3]> {
    let x = vax_d_float_to_f64(elem, offset)?;
    let y = vax_d_float_to_f64(elem, offset.checked_add(8)?)?;
    let z = if is_3d {
        vax_d_float_to_f64(elem, offset.checked_add(16)?)?
    } else {
        0.0
    };
    Some([x, y, z])
}

fn parse_line(elem: &[u8], header: V7GraphicHeader, is_3d: bool) -> Option<V7Element> {
    let stride = if is_3d { 12 } else { 8 };
    let p0_uor = read_me_point(elem, GRAPHIC_HEADER_LEN, is_3d)?;
    let p1_uor = read_me_point(elem, GRAPHIC_HEADER_LEN.checked_add(stride)?, is_3d)?;
    Some(V7Element::Line {
        header,
        p0_uor,
        p1_uor,
    })
}

fn parse_vertex_list(
    elem: &[u8],
    header: V7GraphicHeader,
    is_3d: bool,
    is_shape: bool,
) -> Option<V7Element> {
    let num_verts = usize::from(View::u16_le_at(elem, GRAPHIC_HEADER_LEN)?);
    let min_verts = if is_shape { 3 } else { 2 };
    if num_verts < min_verts || num_verts > MAX_V7_VERTICES {
        return None;
    }
    let stride = if is_3d { 12 } else { 8 };
    let data_start = GRAPHIC_HEADER_LEN.checked_add(2)?;
    let needed = data_start.checked_add(num_verts.checked_mul(stride)?)?;
    if elem.len() < needed {
        return None;
    }
    let mut vertices_uor = Vec::new();
    if vertices_uor.try_reserve_exact(num_verts).is_err() {
        return None;
    }
    let mut off = data_start;
    for _ in 0..num_verts {
        vertices_uor.push(read_me_point(elem, off, is_3d)?);
        off = off.checked_add(stride)?;
    }
    Some(if is_shape {
        V7Element::Shape {
            header,
            vertices_uor,
        }
    } else {
        V7Element::LineString {
            header,
            vertices_uor,
        }
    })
}

fn parse_orientation_and_vax_origin(
    elem: &[u8],
    orient_off: usize,
    is_3d: bool,
) -> Option<([[f64; 3]; 3], [f64; 3])> {
    if is_3d {
        let q = [
            read_me_i32(elem, orient_off)?,
            read_me_i32(elem, orient_off.checked_add(4)?)?,
            read_me_i32(elem, orient_off.checked_add(8)?)?,
            read_me_i32(elem, orient_off.checked_add(12)?)?,
        ];
        let frame = decode_quaternion(q)?;
        let origin_uor = read_vax_point(elem, orient_off.checked_add(16)?, true)?;
        Some((frame, origin_uor))
    } else {
        let angle_raw = read_me_i32(elem, orient_off)?;
        let frame = frame_from_2d_angle(angle_raw);
        let origin_uor = read_vax_point(elem, orient_off.checked_add(4)?, false)?;
        Some((frame, origin_uor))
    }
}

fn parse_orientation_and_me_origin(
    elem: &[u8],
    orient_off: usize,
    is_3d: bool,
) -> Option<([[f64; 3]; 3], [f64; 3])> {
    if is_3d {
        let q = [
            read_me_i32(elem, orient_off)?,
            read_me_i32(elem, orient_off.checked_add(4)?)?,
            read_me_i32(elem, orient_off.checked_add(8)?)?,
            read_me_i32(elem, orient_off.checked_add(12)?)?,
        ];
        let frame = decode_quaternion(q)?;
        let origin_uor = read_me_point(elem, orient_off.checked_add(16)?, true)?;
        Some((frame, origin_uor))
    } else {
        let angle_raw = read_me_i32(elem, orient_off)?;
        let frame = frame_from_2d_angle(angle_raw);
        let origin_uor = read_me_point(elem, orient_off.checked_add(4)?, false)?;
        Some((frame, origin_uor))
    }
}

fn parse_ellipse(elem: &[u8], header: V7GraphicHeader, is_3d: bool) -> Option<V7Element> {
    let primary_uor = vax_d_float_to_f64(elem, GRAPHIC_HEADER_LEN)?;
    let secondary_uor = vax_d_float_to_f64(elem, 44)?;
    let (frame, origin_uor) = parse_orientation_and_vax_origin(elem, 52, is_3d)?;
    if !primary_uor.is_finite()
        || !secondary_uor.is_finite()
        || primary_uor <= 0.0
        || secondary_uor <= 0.0
    {
        return None;
    }
    Some(V7Element::Ellipse {
        header,
        primary_uor,
        secondary_uor,
        frame,
        origin_uor,
    })
}

fn parse_arc(elem: &[u8], header: V7GraphicHeader, is_3d: bool) -> Option<V7Element> {
    let start_raw = read_me_i32(elem, GRAPHIC_HEADER_LEN)?;
    let sweep_raw = read_me_i32(elem, 40)?;
    let primary_uor = vax_d_float_to_f64(elem, 44)?;
    let secondary_uor = vax_d_float_to_f64(elem, 52)?;
    let (frame, origin_uor) = parse_orientation_and_vax_origin(elem, 60, is_3d)?;
    if !primary_uor.is_finite()
        || !secondary_uor.is_finite()
        || primary_uor <= 0.0
        || secondary_uor <= 0.0
    {
        return None;
    }
    let (start_rad, sweep_rad) = decode_arc_angles(start_raw, sweep_raw)?;
    Some(V7Element::Arc {
        header,
        start_rad,
        sweep_rad,
        primary_uor,
        secondary_uor,
        frame,
        origin_uor,
    })
}

fn parse_text(elem: &[u8], header: V7GraphicHeader, is_3d: bool) -> Option<V7Element> {
    let font = *elem.get(36)?;
    let justification = *elem.get(37)?;
    let length_mult = read_me_i32(elem, 38)?;
    let height_mult = read_me_i32(elem, 42)?;
    let (frame, origin_uor) = parse_orientation_and_me_origin(elem, 46, is_3d)?;
    let count_off = if is_3d { 74 } else { 58 };
    let num_chars = usize::from(*elem.get(count_off)?);
    let text_start = count_off.checked_add(2)?;
    let text_end = text_start.checked_add(num_chars)?;
    let text_bytes = elem.get(text_start..text_end)?;
    let text: String = text_bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| {
            if (0x20..=0x7E).contains(&b) {
                char::from(b)
            } else {
                '?'
            }
        })
        .collect();
    Some(V7Element::Text {
        header,
        font,
        justification,
        length_mult,
        height_mult,
        frame,
        origin_uor,
        text,
    })
}

fn parse_bspline_poles(elem: &[u8], is_3d: bool) -> Option<Vec<[f64; 3]>> {
    parse_bspline_poles_bounded(elem, is_3d, MAX_V7_BSPLINE_POLES)
}

fn parse_bspline_poles_bounded(
    elem: &[u8],
    is_3d: bool,
    max_poles: usize,
) -> Option<Vec<[f64; 3]>> {
    let count = usize::from(View::u16_le_at(elem, GRAPHIC_HEADER_LEN)?);
    if count == 0 || count > max_poles {
        return None;
    }
    let stride = if is_3d { 12 } else { 8 };
    let start = GRAPHIC_HEADER_LEN.checked_add(2)?;
    let end = start.checked_add(count.checked_mul(stride)?)?;
    if elem.len() < end {
        return None;
    }
    let mut poles = Vec::new();
    if poles.try_reserve_exact(count).is_err() {
        return None;
    }
    let mut off = start;
    for _ in 0..count {
        poles.push(read_me_point(elem, off, is_3d)?);
        off = off.checked_add(stride)?;
    }
    Some(poles)
}

fn parse_bspline_knots(elem: &[u8], expected: usize) -> Option<Vec<f64>> {
    if expected == 0 || expected > MAX_V7_BSPLINE_KNOTS {
        return None;
    }
    let start = GRAPHIC_HEADER_LEN;
    let end = start.checked_add(expected.checked_mul(4)?)?;
    if elem.len() < end {
        return None;
    }
    let mut knots = Vec::new();
    if knots.try_reserve_exact(expected).is_err() {
        return None;
    }
    let mut off = start;
    for _ in 0..expected {
        let raw = read_me_i32(elem, off)?;
        let k = f64::from(raw) / BSPLINE_NORM_SCALE;
        if !k.is_finite() {
            return None;
        }
        knots.push(k);
        off = off.checked_add(4)?;
    }
    Some(knots)
}

fn parse_bspline_weights(elem: &[u8], expected: usize) -> Option<Vec<f64>> {
    if expected == 0 || expected > MAX_V7_BSPLINE_POLES {
        return None;
    }
    let start = GRAPHIC_HEADER_LEN;
    let end = start.checked_add(expected.checked_mul(4)?)?;
    if elem.len() < end {
        return None;
    }
    let mut weights = Vec::new();
    if weights.try_reserve_exact(expected).is_err() {
        return None;
    }
    let mut off = start;
    for _ in 0..expected {
        let raw = read_me_u32(elem, off)?;
        let w = f64::from(raw) / BSPLINE_NORM_SCALE;
        if !w.is_finite() || w <= 0.0 {
            return None;
        }
        weights.push(w);
        off = off.checked_add(4)?;
    }
    Some(weights)
}

fn frame_from_2d_angle(angle_raw: i32) -> [[f64; 3]; 3] {
    let rad = (f64::from(angle_raw) / ANGLE_UNITS_PER_DEG).to_radians();
    let (s, c) = rad.sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

fn decode_quaternion(raw: [i32; 4]) -> Option<[[f64; 3]; 3]> {
    decode_quaternion_frame(raw)
}

fn decode_arc_angles(start_raw: i32, sweep_raw: i32) -> Option<(f64, f64)> {
    let start_deg = f64::from(start_raw) / ANGLE_UNITS_PER_DEG;
    let sweep_bits = sweep_raw.cast_unsigned();
    let sweep_deg = if sweep_bits & 0x8000_0000 != 0 {
        let mag = sweep_bits & 0x7FFF_FFFF;
        if mag <= MAX_SWEEP_UNITS {
            -(f64::from(mag) / ANGLE_UNITS_PER_DEG)
        } else {
            f64::from(sweep_raw) / ANGLE_UNITS_PER_DEG
        }
    } else {
        f64::from(sweep_raw) / ANGLE_UNITS_PER_DEG
    };
    if !start_deg.is_finite() || !sweep_deg.is_finite() || sweep_deg == 0.0 {
        return None;
    }
    Some((start_deg.to_radians(), sweep_deg.to_radians()))
}

fn read_cell_matrix_2d(elem: &[u8], offset: usize) -> Option<[[f64; 3]; 3]> {
    let t00 = f64::from(read_me_i32(elem, offset)?) / CELL_MATRIX_SCALE;
    let t01 = f64::from(read_me_i32(elem, offset.checked_add(4)?)?) / CELL_MATRIX_SCALE;
    let t10 = f64::from(read_me_i32(elem, offset.checked_add(8)?)?) / CELL_MATRIX_SCALE;
    let t11 = f64::from(read_me_i32(elem, offset.checked_add(12)?)?) / CELL_MATRIX_SCALE;
    let rows = [[t00, t01, 0.0], [t10, t11, 0.0], [0.0, 0.0, 1.0]];
    rows.iter().flatten().all(|v| v.is_finite()).then_some(rows)
}

fn read_cell_matrix_3d(elem: &[u8], offset: usize) -> Option<[[f64; 3]; 3]> {
    let mut rows = [[0.0_f64; 3]; 3];
    let mut off = offset;
    for row in &mut rows {
        for cell in row.iter_mut() {
            *cell = f64::from(read_me_i32(elem, off)?) / CELL_MATRIX_SCALE;
            off = off.checked_add(4)?;
        }
    }
    rows.iter().flatten().all(|v| v.is_finite()).then_some(rows)
}

/// Decodes a pair of DEC RADIX-50 16-bit words into up to 6 ASCII characters.
pub(crate) fn decode_rad50_name(w0: u16, w1: u16) -> String {
    let mut out = String::with_capacity(6);
    for word in [w0, w1] {
        let c0 = usize::from(word / 1600);
        let c1 = usize::from((word / 40) % 40);
        let c2 = usize::from(word % 40);
        for idx in [c0, c1, c2] {
            if let Some(&ch) = RAD50_CHARS.get(idx) {
                out.push(char::from(ch));
            }
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "CELL".to_owned()
    } else {
        trimmed.to_owned()
    }
}
