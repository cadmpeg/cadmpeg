// SPDX-License-Identifier: Apache-2.0
//! Accumulators that assemble DXF `(group_code, value)` streams into
//! structured [`DxfEntity`], [`LayerRecord`], and [`LtypeRecord`] values.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::acis;
use crate::dimstyle::DstyleXdataParser;
use crate::hatch_parse::HatchState;
use crate::mleader::MleaderBuilder;
use crate::model::{AcisEntityKind, DxfEntity, EntityCommon, LwVertex, PolyVertex};
use crate::stream::GroupValue;
use crate::viewport::ViewportData;

/// Maximum vertices accumulated into a single `LWPOLYLINE` or `POLYLINE`.
// resource-cap: MAX_POLYLINE_VERTICES = 2
const MAX_POLYLINE_VERTICES: usize = 262_144;
/// Maximum control points, fit points, or knots accumulated into a single `SPLINE`.
// resource-cap: MAX_SPLINE_ITEMS = 2
const MAX_SPLINE_ITEMS: usize = 65_536;
/// Maximum vertices accumulated into a single `LEADER`.
// resource-cap: MAX_LEADER_VERTICES = 2
const MAX_LEADER_VERTICES: usize = 65_536;
/// Maximum frozen layer handles retained per `VIEWPORT`.
// resource-cap: MAX_VIEWPORT_FROZEN_LAYERS = 1
const MAX_VIEWPORT_FROZEN_LAYERS: usize = 1_024;
/// Maximum decoded inline ACIS SAT bytes retained per entity.
// resource-cap: MAX_ACIS_ENTITY_BYTES = 2
const MAX_ACIS_ENTITY_BYTES: usize = 16 * 1024 * 1024;
/// Upper bound on single ACIS SAT line bytes decoded into scratch buffers.
// resource-cap: MAX_ACIS_LINE_BYTES = 2
const MAX_ACIS_LINE_BYTES: usize = 64 * 1024;

/// Accumulator for the entity currently being read from `ENTITIES` or `BLOCKS`.
#[derive(Debug)]
pub(crate) struct EntityBuilder {
    pub(crate) kind: String,
    common: EntityCommon,
    p10: [f64; 3],
    p11: [f64; 3],
    p12: [f64; 3],
    p13: [f64; 3],
    p14: [f64; 3],
    p15: [f64; 3],
    p16: [f64; 3],
    p17: [f64; 3],
    extrusion: [f64; 3],
    elevation: f64,
    r40: f64,
    r41: Option<f64>,
    r42: Option<f64>,
    r43: Option<f64>,
    r44: f64,
    r45: f64,
    r50: f64,
    r51: f64,
    r53: f64,
    i69: i64,
    flags70: i64,
    i71: i64,
    i72: i64,
    i73: i64,
    i90: i64,
    text_parts: Vec<String>,
    text_main: Option<String>,
    name2: Option<String>,
    dim_style3: Option<String>,
    // LWPOLYLINE state
    lw_verts: Vec<LwVertex>,
    lw_cur: Option<LwVertex>,
    // SPLINE state
    knots: Vec<f64>,
    ctrl_pts: Vec<[f64; 3]>,
    ctrl_cur: Option<[f64; 3]>,
    weights: Vec<f64>,
    fit_pts: Vec<[f64; 3]>,
    fit_cur: Option<[f64; 3]>,
    // LEADER state
    leader_verts: Vec<[f64; 3]>,
    leader_cur: Option<[f64; 3]>,
    // HATCH state
    hatch: Option<HatchState>,
    // MULTILEADER state
    mleader: Option<MleaderBuilder>,
    // DIMENSION XDATA DSTYLE override state
    dstyle: Option<DstyleXdataParser>,
    // VIEWPORT frozen layer handles
    frozen_layers: Vec<String>,
    // ACIS inline SAT state
    sat_bytes: Vec<u8>,
    sat_scratch: Vec<u8>,
    pub(crate) sat_header_version: Option<String>,
    pub(crate) sat_bytes_read: u64,
    history_handle: Option<String>,
    // POLYLINE child vertices (populated between POLYLINE and SEQEND)
    pub(crate) poly_verts: Vec<PolyVertex>,
    state_bits: u8,
    // Track whether code 11/21/31 appeared for MTEXT x-axis dir.
    mtext_xdir: Option<[f64; 3]>,
}

const BIT_CAPPED: u8 = 1;
const BIT_HAS_R50: u8 = 2;
const BIT_ACIS_HEADER_SEEN: u8 = 4;
const BIT_HAS_P11: u8 = 8;
const BIT_HAS_P13: u8 = 16;
const BIT_HAS_P16: u8 = 32;

impl EntityBuilder {
    pub(crate) fn new(kind: String) -> Self {
        let hatch = (kind == "HATCH").then(HatchState::default);
        let mleader = (kind == "MULTILEADER").then(MleaderBuilder::default);
        let dstyle = (kind == "DIMENSION").then(DstyleXdataParser::default);
        Self {
            kind,
            common: EntityCommon::default(),
            p10: [0.0, 0.0, 0.0],
            p11: [0.0, 0.0, 0.0],
            p12: [0.0, 0.0, 0.0],
            p13: [0.0, 0.0, 0.0],
            p14: [0.0, 0.0, 0.0],
            p15: [0.0, 0.0, 0.0],
            p16: [0.0, 0.0, 0.0],
            p17: [0.0, 0.0, 0.0],
            extrusion: [0.0, 0.0, 1.0],
            elevation: 0.0,
            r40: 0.0,
            r41: None,
            r42: None,
            r43: None,
            r44: 0.0,
            r45: 0.0,
            r50: 0.0,
            r51: 0.0,
            r53: 0.0,
            i69: 0,
            flags70: 0,
            i71: 0,
            i72: 0,
            i73: 0,
            i90: 0,
            text_parts: Vec::new(),
            text_main: None,
            name2: None,
            dim_style3: None,
            lw_verts: Vec::new(),
            lw_cur: None,
            knots: Vec::new(),
            ctrl_pts: Vec::new(),
            ctrl_cur: None,
            weights: Vec::new(),
            fit_pts: Vec::new(),
            fit_cur: None,
            leader_verts: Vec::new(),
            leader_cur: None,
            hatch,
            mleader,
            dstyle,
            frozen_layers: Vec::new(),
            sat_bytes: Vec::new(),
            sat_scratch: Vec::new(),
            sat_header_version: None,
            sat_bytes_read: 0,
            history_handle: None,
            poly_verts: Vec::new(),
            state_bits: 0,
            mtext_xdir: None,
        }
    }

    pub(crate) const fn is_polyline(&self) -> bool {
        matches!(self.kind.as_bytes(), b"POLYLINE")
    }

    pub(crate) const fn was_capped(&self) -> bool {
        (self.state_bits & BIT_CAPPED) != 0
    }

    /// Feeds one `(code, value)` pair into the current entity accumulator.
    pub(crate) fn apply(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        if self.apply_common(code, value, decode_text) {
            return;
        }
        if AcisEntityKind::from_marker(&self.kind).is_some() {
            self.apply_acis(code, value);
            return;
        }
        match self.kind.as_str() {
            "LWPOLYLINE" => self.apply_lwpolyline(code, value),
            "SPLINE" => self.apply_spline(code, value),
            "HATCH" => {
                if let Some(hatch) = self.hatch.as_mut() {
                    hatch.apply(code, value, decode_text);
                }
            }
            "MULTILEADER" => {
                if let Some(ml) = self.mleader.as_mut() {
                    ml.apply(code, value, decode_text);
                }
            }
            "LEADER" => self.apply_leader(code, value, decode_text),
            "DIMENSION" => {
                if (1000..=1071).contains(&code) {
                    if let Some(ds) = self.dstyle.as_mut() {
                        ds.apply(code, value, decode_text);
                    }
                } else {
                    self.apply_general(code, value, decode_text);
                }
            }
            _ => self.apply_general(code, value, decode_text),
        }
    }

    fn apply_acis(&mut self, code: i32, value: &GroupValue<'_>) {
        match code {
            1 | 3 => {
                let Some(raw) = value.as_raw_str() else {
                    return;
                };
                if raw.len() > MAX_ACIS_LINE_BYTES {
                    self.sat_bytes_read = self
                        .sat_bytes_read
                        .checked_add(cadmpeg_core::decode::u64_from_index(raw.len()))
                        .unwrap_or(self.sat_bytes_read);
                    self.state_bits |= BIT_CAPPED;
                    return;
                }
                self.sat_scratch.clear();
                acis::decode_obfuscated_sat_line(raw, &mut self.sat_scratch);
                let line_len = self.sat_scratch.len();
                self.sat_bytes_read = self
                    .sat_bytes_read
                    .checked_add(cadmpeg_core::decode::u64_from_index(line_len))
                    .unwrap_or(self.sat_bytes_read);
                if code == 1
                    && (self.state_bits & BIT_ACIS_HEADER_SEEN) == 0
                    && self.sat_header_version.is_none()
                {
                    self.sat_header_version = acis::extract_sat_header_version(&self.sat_scratch);
                }
                if code == 1 {
                    self.state_bits |= BIT_ACIS_HEADER_SEEN;
                }
                let sep_len = usize::from(
                    !self.sat_bytes.is_empty() && (code == 1 || self.sat_bytes.ends_with(b"#")),
                );
                let next_len = self
                    .sat_bytes
                    .len()
                    .checked_add(sep_len)
                    .and_then(|v| v.checked_add(line_len));
                if next_len.is_some_and(|n| n <= MAX_ACIS_ENTITY_BYTES) {
                    if sep_len == 1 {
                        self.sat_bytes.push(b'\n');
                    }
                    self.sat_bytes.extend_from_slice(&self.sat_scratch);
                } else {
                    self.state_bits |= BIT_CAPPED;
                }
            }
            350 => {
                if let Some(s) = value.as_trimmed_str() {
                    if !s.is_empty() {
                        self.history_handle = Some(s.to_owned());
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_leader(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        match code {
            3 => {
                if let Some(raw) = value.as_raw_bytes() {
                    let s = decode_text(raw).trim().to_owned();
                    if !s.is_empty() {
                        self.dim_style3 = Some(s);
                    }
                }
            }
            71 => {
                if let Some(v) = value.parse_i64() {
                    self.i71 = v;
                }
            }
            72 => {
                if let Some(v) = value.parse_i64() {
                    self.i72 = v;
                }
            }
            73 => {
                if let Some(v) = value.parse_i64() {
                    self.i73 = v;
                }
            }
            10 => {
                if let Some(x) = value.parse_f64() {
                    if let Some(prev) = self.leader_cur.take() {
                        if self.leader_verts.len() < MAX_LEADER_VERTICES {
                            self.leader_verts.push(prev);
                        } else {
                            self.state_bits |= BIT_CAPPED;
                        }
                    }
                    self.leader_cur = Some([x, 0.0, 0.0]);
                }
            }
            20 => {
                if let Some(y) = value.parse_f64() {
                    if let Some(cur) = self.leader_cur.as_mut() {
                        cur[1] = y;
                    }
                }
            }
            30 => {
                if let Some(z) = value.parse_f64() {
                    if let Some(cur) = self.leader_cur.as_mut() {
                        cur[2] = z;
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_common(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) -> bool {
        match code {
            5 => {
                self.common.handle = value.as_trimmed_str().map(str::to_owned);
                true
            }
            6 => {
                if let Some(raw) = value.as_raw_bytes() {
                    let s = decode_text(raw).trim().to_owned();
                    if !s.is_empty() {
                        self.common.ltype = Some(s);
                    }
                }
                true
            }
            8 => {
                if let Some(raw) = value.as_raw_bytes() {
                    let s = decode_text(raw).trim().to_owned();
                    if !s.is_empty() {
                        self.common.layer = s;
                    }
                }
                true
            }
            60 => {
                if let Some(v) = value.parse_i64() {
                    self.common.invisible = v != 0;
                }
                true
            }
            62 => {
                if let Some(v) = value.parse_i64() {
                    self.common.aci_color = Some(v);
                }
                true
            }
            67 => {
                if let Some(v) = value.parse_i64() {
                    self.common.paper_space = v != 0;
                }
                true
            }
            210 => {
                if let Some(v) = value.parse_f64() {
                    self.extrusion[0] = v;
                }
                true
            }
            220 => {
                if let Some(v) = value.parse_f64() {
                    self.extrusion[1] = v;
                }
                true
            }
            230 => {
                if let Some(v) = value.parse_f64() {
                    self.extrusion[2] = v;
                }
                true
            }
            370 => {
                if let Some(v) = value.parse_i64() {
                    self.common.lineweight = Some(v);
                }
                true
            }
            420 => {
                if let Some(v) = value.parse_i64() {
                    self.common.true_color = Some(v);
                }
                true
            }
            _ => false,
        }
    }

    fn apply_lwpolyline(&mut self, code: i32, value: &GroupValue<'_>) {
        match code {
            10 => {
                if let Some(x) = value.parse_f64() {
                    if let Some(prev) = self.lw_cur.take() {
                        if self.lw_verts.len() < MAX_POLYLINE_VERTICES {
                            self.lw_verts.push(prev);
                        } else {
                            self.state_bits |= BIT_CAPPED;
                        }
                    }
                    self.lw_cur = Some(LwVertex {
                        x,
                        y: 0.0,
                        bulge: 0.0,
                    });
                }
            }
            20 => {
                if let Some(y) = value.parse_f64() {
                    if let Some(cur) = self.lw_cur.as_mut() {
                        cur.y = y;
                    }
                }
            }
            42 => {
                if let Some(b) = value.parse_f64() {
                    if let Some(cur) = self.lw_cur.as_mut() {
                        cur.bulge = b;
                    }
                }
            }
            38 => {
                if let Some(v) = value.parse_f64() {
                    self.elevation = v;
                }
            }
            70 => {
                if let Some(v) = value.parse_i64() {
                    self.flags70 = v;
                }
            }
            _ => {}
        }
    }

    fn apply_spline(&mut self, code: i32, value: &GroupValue<'_>) {
        match code {
            70 => {
                if let Some(v) = value.parse_i64() {
                    self.flags70 = v;
                }
            }
            71 => {
                if let Some(v) = value.parse_i64() {
                    self.i71 = v;
                }
            }
            40 => {
                if let Some(k) = value.parse_f64() {
                    if self.knots.len() < MAX_SPLINE_ITEMS {
                        self.knots.push(k);
                    } else {
                        self.state_bits |= BIT_CAPPED;
                    }
                }
            }
            41 => {
                if let Some(w) = value.parse_f64() {
                    if self.weights.len() < MAX_SPLINE_ITEMS {
                        self.weights.push(w);
                    } else {
                        self.state_bits |= BIT_CAPPED;
                    }
                }
            }
            10 => {
                if let Some(x) = value.parse_f64() {
                    if let Some(prev) = self.ctrl_cur.take() {
                        if self.ctrl_pts.len() < MAX_SPLINE_ITEMS {
                            self.ctrl_pts.push(prev);
                        } else {
                            self.state_bits |= BIT_CAPPED;
                        }
                    }
                    self.ctrl_cur = Some([x, 0.0, 0.0]);
                }
            }
            20 => {
                if let Some(y) = value.parse_f64() {
                    if let Some(cur) = self.ctrl_cur.as_mut() {
                        cur[1] = y;
                    }
                }
            }
            30 => {
                if let Some(z) = value.parse_f64() {
                    if let Some(cur) = self.ctrl_cur.as_mut() {
                        cur[2] = z;
                    }
                }
            }
            11 => {
                if let Some(x) = value.parse_f64() {
                    if let Some(prev) = self.fit_cur.take() {
                        if self.fit_pts.len() < MAX_SPLINE_ITEMS {
                            self.fit_pts.push(prev);
                        } else {
                            self.state_bits |= BIT_CAPPED;
                        }
                    }
                    self.fit_cur = Some([x, 0.0, 0.0]);
                }
            }
            21 => {
                if let Some(y) = value.parse_f64() {
                    if let Some(cur) = self.fit_cur.as_mut() {
                        cur[1] = y;
                    }
                }
            }
            31 => {
                if let Some(z) = value.parse_f64() {
                    if let Some(cur) = self.fit_cur.as_mut() {
                        cur[2] = z;
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_general(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        match code {
            1 => {
                if let Some(raw) = value.as_raw_bytes() {
                    self.text_main = Some(decode_text(raw));
                }
            }
            2 => {
                if let Some(raw) = value.as_raw_bytes() {
                    self.name2 = Some(decode_text(raw).trim().to_owned());
                }
            }
            3 => {
                if let Some(raw) = value.as_raw_bytes() {
                    if self.kind == "MTEXT" {
                        self.text_parts.push(decode_text(raw));
                    } else if matches!(self.kind.as_str(), "DIMENSION" | "TOLERANCE") {
                        let s = decode_text(raw).trim().to_owned();
                        if !s.is_empty() {
                            self.dim_style3 = Some(s);
                        }
                    }
                }
            }
            7 => {}
            10 => set_f(&mut self.p10[0], value),
            20 => set_f(&mut self.p10[1], value),
            30 => {
                set_f(&mut self.p10[2], value);
                if self.kind == "POLYLINE" || self.kind == "SOLID" || self.kind == "TRACE" {
                    set_f(&mut self.elevation, value);
                }
            }
            11 => {
                self.state_bits |= BIT_HAS_P11;
                set_f(&mut self.p11[0], value);
                if self.kind == "MTEXT" {
                    if let Some(v) = value.parse_f64() {
                        self.mtext_xdir.get_or_insert([1.0, 0.0, 0.0])[0] = v;
                    }
                }
            }
            21 => {
                self.state_bits |= BIT_HAS_P11;
                set_f(&mut self.p11[1], value);
                if self.kind == "MTEXT" {
                    if let Some(v) = value.parse_f64() {
                        self.mtext_xdir.get_or_insert([0.0, 0.0, 0.0])[1] = v;
                    }
                }
            }
            31 => {
                self.state_bits |= BIT_HAS_P11;
                set_f(&mut self.p11[2], value);
                if self.kind == "MTEXT" {
                    if let Some(v) = value.parse_f64() {
                        self.mtext_xdir.get_or_insert([0.0, 0.0, 0.0])[2] = v;
                    }
                }
            }
            12 => set_f(&mut self.p12[0], value),
            22 => set_f(&mut self.p12[1], value),
            32 => set_f(&mut self.p12[2], value),
            13 => {
                self.state_bits |= BIT_HAS_P13;
                set_f(&mut self.p13[0], value);
            }
            23 => {
                self.state_bits |= BIT_HAS_P13;
                set_f(&mut self.p13[1], value);
            }
            33 => {
                self.state_bits |= BIT_HAS_P13;
                set_f(&mut self.p13[2], value);
            }
            14 => set_f(&mut self.p14[0], value),
            24 => set_f(&mut self.p14[1], value),
            34 => set_f(&mut self.p14[2], value),
            15 => set_f(&mut self.p15[0], value),
            25 => set_f(&mut self.p15[1], value),
            35 => set_f(&mut self.p15[2], value),
            16 => {
                self.state_bits |= BIT_HAS_P16;
                set_f(&mut self.p16[0], value);
            }
            26 => {
                self.state_bits |= BIT_HAS_P16;
                set_f(&mut self.p16[1], value);
            }
            36 => {
                self.state_bits |= BIT_HAS_P16;
                set_f(&mut self.p16[2], value);
            }
            17 => set_f(&mut self.p17[0], value),
            27 => set_f(&mut self.p17[1], value),
            37 => set_f(&mut self.p17[2], value),
            38 => set_f(&mut self.elevation, value),
            40 => set_f(&mut self.r40, value),
            41 => {
                if let Some(v) = value.parse_f64() {
                    self.r41 = Some(v);
                }
            }
            42 => {
                if let Some(v) = value.parse_f64() {
                    self.r42 = Some(v);
                }
            }
            43 => {
                if let Some(v) = value.parse_f64() {
                    self.r43 = Some(v);
                }
            }
            44 => set_f(&mut self.r44, value),
            45 => set_f(&mut self.r45, value),
            50 => {
                self.state_bits |= BIT_HAS_R50;
                set_f(&mut self.r50, value);
            }
            51 => set_f(&mut self.r51, value),
            53 => set_f(&mut self.r53, value),
            69 => {
                if let Some(v) = value.parse_i64() {
                    self.i69 = v;
                }
            }
            70 => {
                if let Some(v) = value.parse_i64() {
                    self.flags70 = v;
                }
            }
            71 => {
                if let Some(v) = value.parse_i64() {
                    self.i71 = v;
                }
            }
            72 => {
                if let Some(v) = value.parse_i64() {
                    self.i72 = v;
                }
            }
            73 => {
                if let Some(v) = value.parse_i64() {
                    self.i73 = v;
                }
            }
            90 => {
                if let Some(v) = value.parse_i64() {
                    self.i90 = v;
                }
            }
            331 | 341 if self.kind == "VIEWPORT" => {
                if let Some(h) = value.as_trimmed_str() {
                    if !h.is_empty() && self.frozen_layers.len() < MAX_VIEWPORT_FROZEN_LAYERS {
                        self.frozen_layers.push(h.to_owned());
                    } else if !h.is_empty() {
                        self.state_bits |= BIT_CAPPED;
                    }
                }
            }
            _ => {}
        }
    }

    /// Consumes this accumulator and produces a typed [`DxfEntity`], or `None`
    /// for unrecognized entity markers.
    pub(crate) fn finish(mut self) -> Option<DxfEntity> {
        let common = self.common;
        Some(match self.kind.as_str() {
            "LINE" => DxfEntity::Line {
                common,
                start: self.p10,
                end: self.p11,
            },
            "POINT" => DxfEntity::Point {
                common,
                pos: self.p10,
            },
            "RAY" => DxfEntity::Ray {
                common,
                origin: self.p10,
                direction: self.p11,
            },
            "XLINE" => DxfEntity::Xline {
                common,
                origin: self.p10,
                direction: self.p11,
            },
            "CIRCLE" => DxfEntity::Circle {
                common,
                center: self.p10,
                radius: self.r40,
                extrusion: self.extrusion,
            },
            "ARC" => DxfEntity::Arc {
                common,
                center: self.p10,
                radius: self.r40,
                start_angle_deg: self.r50,
                end_angle_deg: self.r51,
                extrusion: self.extrusion,
            },
            "ELLIPSE" => DxfEntity::Ellipse {
                common,
                center: self.p10,
                major_axis: self.p11,
                ratio: self.r40,
                start_param: self.r41.unwrap_or(0.0),
                end_param: self.r42.unwrap_or(std::f64::consts::TAU),
                extrusion: self.extrusion,
            },
            "LWPOLYLINE" => {
                if let Some(last) = self.lw_cur.take() {
                    if self.lw_verts.len() < MAX_POLYLINE_VERTICES {
                        self.lw_verts.push(last);
                    }
                }
                DxfEntity::LwPolyline {
                    common,
                    elevation: self.elevation,
                    flags: self.flags70,
                    extrusion: self.extrusion,
                    vertices: self.lw_verts,
                }
            }
            "POLYLINE" => DxfEntity::Polyline {
                common,
                flags: self.flags70,
                elevation: self.elevation,
                mesh_m: usize::try_from(self.i71.max(0)).unwrap_or(0),
                mesh_n: usize::try_from(self.i72.max(0)).unwrap_or(0),
                extrusion: self.extrusion,
                vertices: self.poly_verts,
            },
            "SPLINE" => {
                if let Some(last) = self.ctrl_cur.take() {
                    if self.ctrl_pts.len() < MAX_SPLINE_ITEMS {
                        self.ctrl_pts.push(last);
                    }
                }
                if let Some(last) = self.fit_cur.take() {
                    if self.fit_pts.len() < MAX_SPLINE_ITEMS {
                        self.fit_pts.push(last);
                    }
                }
                DxfEntity::Spline {
                    common,
                    flags: self.flags70,
                    degree: self.i71,
                    knots: self.knots,
                    control_points: self.ctrl_pts,
                    weights: self.weights,
                    fit_points: self.fit_pts,
                }
            }
            "3DFACE" => {
                let c3 = if (self.state_bits & BIT_HAS_P13) != 0 {
                    self.p13
                } else {
                    self.p12
                };
                DxfEntity::Face3d {
                    common,
                    corners: [self.p10, self.p11, self.p12, c3],
                    invis_flags: self.flags70,
                }
            }
            "SOLID" | "TRACE" => {
                let c2 = [self.p12[0], self.p12[1]];
                let c3 = if (self.state_bits & BIT_HAS_P13) != 0 {
                    [self.p13[0], self.p13[1]]
                } else {
                    c2
                };
                DxfEntity::SolidTrace {
                    common,
                    corners: [
                        [self.p10[0], self.p10[1]],
                        [self.p11[0], self.p11[1]],
                        c2,
                        c3,
                    ],
                    elevation: self.elevation,
                    extrusion: self.extrusion,
                    is_trace: self.kind == "TRACE",
                }
            }
            "TEXT" => DxfEntity::Text {
                common,
                ins_pt: [self.p10[0], self.p10[1]],
                align_pt: ((self.state_bits & BIT_HAS_P11) != 0)
                    .then_some([self.p11[0], self.p11[1]]),
                elevation: self.p10[2],
                height: self.r40,
                rotation_deg: self.r50,
                text: self.text_main.unwrap_or_default(),
                horiz_align: self.i72,
                vert_align: self.i73,
                extrusion: self.extrusion,
            },
            "MTEXT" => {
                let mut text = String::new();
                for part in self.text_parts {
                    text.push_str(&part);
                }
                if let Some(tail) = self.text_main {
                    text.push_str(&tail);
                }
                DxfEntity::Mtext {
                    common,
                    ins_pt: self.p10,
                    text_height: self.r40,
                    text,
                    x_axis_dir: self.mtext_xdir,
                    rotation_deg: ((self.state_bits & BIT_HAS_R50) != 0).then_some(self.r50),
                    extrusion: self.extrusion,
                }
            }
            "INSERT" => {
                let cols = u16::try_from(self.flags70.max(1)).ok();
                let rows = u16::try_from(self.i71.max(1)).ok();
                DxfEntity::Insert {
                    common,
                    block_name: self.name2.unwrap_or_default(),
                    ins_pt: self.p10,
                    scale: [
                        self.r41.unwrap_or(1.0),
                        self.r42.unwrap_or(1.0),
                        self.r43.unwrap_or(1.0),
                    ],
                    rotation_deg: self.r50,
                    extrusion: self.extrusion,
                    cols: cols.unwrap_or(1),
                    rows: rows.unwrap_or(1),
                    col_spacing: self.r44,
                    row_spacing: self.r45,
                }
            }
            "HATCH" => {
                let (elevation, pattern_name, solid_fill, paths, capped) = self
                    .hatch
                    .take()
                    .map_or((0.0, None, false, Vec::new(), false), HatchState::finish);
                if capped {
                    self.state_bits |= BIT_CAPPED;
                }
                DxfEntity::Hatch {
                    common,
                    elevation,
                    extrusion: self.extrusion,
                    pattern_name,
                    solid_fill,
                    paths,
                }
            }
            "DIMENSION" => {
                let dim_overrides = self.dstyle.take().and_then(|ds| {
                    if ds.was_capped() {
                        self.state_bits |= BIT_CAPPED;
                    }
                    ds.finish()
                });
                DxfEntity::Dimension {
                    common,
                    block_name: self.name2,
                    dim_style: self.dim_style3,
                    dim_overrides,
                    dim_type: self.flags70,
                    override_text: self.text_main.unwrap_or_default(),
                    measurement: self.r42,
                    def_pt: self.p10,
                    text_midpt: self.p11,
                    pt13: self.p13,
                    pt14: self.p14,
                    pt15: self.p15,
                    pt16: self.p16,
                    rotation_deg: self.r50,
                    text_rotation_deg: self.r53,
                    extrusion: self.extrusion,
                }
            }
            "TOLERANCE" => DxfEntity::Tolerance {
                common,
                dim_style: self.dim_style3,
                ins_pt: self.p10,
                text: self.text_main.unwrap_or_default(),
                x_axis_dir: ((self.state_bits & BIT_HAS_P11) != 0).then_some(self.p11),
                extrusion: self.extrusion,
            },
            "MULTILEADER" => {
                let data = self.mleader.take().map_or_else(Default::default, |ml| {
                    if ml.was_capped() {
                        self.state_bits |= BIT_CAPPED;
                    }
                    ml.finish()
                });
                DxfEntity::MultiLeader { common, data }
            }
            "VIEWPORT" => {
                let view_dir = if (self.state_bits & BIT_HAS_P16) != 0 {
                    self.p16
                } else {
                    [0.0, 0.0, 1.0]
                };
                DxfEntity::Viewport {
                    common,
                    data: ViewportData {
                        viewport_id: self.i69,
                        center: self.p10,
                        width: self.r40,
                        height: self.r41.unwrap_or(0.0),
                        view_center: [self.p12[0], self.p12[1]],
                        view_dir,
                        view_target: self.p17,
                        lens_length: self.r42.unwrap_or(50.0),
                        view_height: self.r45,
                        view_twist_deg: self.r51,
                        status_flags: self.i90,
                        frozen_layers: self.frozen_layers,
                    },
                }
            }
            "LEADER" => {
                if let Some(last) = self.leader_cur.take() {
                    if self.leader_verts.len() < MAX_LEADER_VERTICES {
                        self.leader_verts.push(last);
                    }
                }
                DxfEntity::Leader {
                    common,
                    dim_style: self.dim_style3,
                    arrowhead_on: self.i71 != 0,
                    path_type: self.i72,
                    creation_flag: self.i73,
                    vertices: self.leader_verts,
                    extrusion: self.extrusion,
                }
            }
            other if AcisEntityKind::from_marker(other).is_some() => {
                let kind = AcisEntityKind::from_marker(other).unwrap_or(AcisEntityKind::Solid3d);
                if !self.sat_bytes.is_empty() && !self.sat_bytes.ends_with(b"\n") {
                    self.sat_bytes.push(b'\n');
                }
                DxfEntity::Acis {
                    common,
                    kind,
                    sat_bytes: self.sat_bytes,
                    history_handle: self.history_handle,
                }
            }
            _ => return None,
        })
    }
}

/// Accumulator for a `VERTEX` record inside a `POLYLINE` .. `SEQEND` sequence.
#[derive(Debug, Default)]
pub(crate) struct VertexBuilder {
    vertex: PolyVertex,
}

impl VertexBuilder {
    pub(crate) fn apply(&mut self, code: i32, value: &GroupValue<'_>) {
        match code {
            10 => set_f(&mut self.vertex.pos[0], value),
            20 => set_f(&mut self.vertex.pos[1], value),
            30 => set_f(&mut self.vertex.pos[2], value),
            42 => set_f(&mut self.vertex.bulge, value),
            70 => {
                if let Some(v) = value.parse_i64() {
                    self.vertex.flags = v;
                }
            }
            71 => {
                if let Some(v) = value.parse_i64() {
                    self.vertex.face_indices[0] = v;
                }
            }
            72 => {
                if let Some(v) = value.parse_i64() {
                    self.vertex.face_indices[1] = v;
                }
            }
            73 => {
                if let Some(v) = value.parse_i64() {
                    self.vertex.face_indices[2] = v;
                }
            }
            74 => {
                if let Some(v) = value.parse_i64() {
                    self.vertex.face_indices[3] = v;
                }
            }
            _ => {}
        }
    }

    pub(crate) const fn finish(self) -> PolyVertex {
        self.vertex
    }
}

pub(crate) fn push_poly_vertex(target: &mut EntityBuilder, vertex: PolyVertex) {
    if target.poly_verts.len() < MAX_POLYLINE_VERTICES {
        target.poly_verts.push(vertex);
    } else {
        target.state_bits |= BIT_CAPPED;
    }
}

fn set_f(slot: &mut f64, value: &GroupValue<'_>) {
    if let Some(v) = value.parse_f64() {
        *slot = v;
    }
}
