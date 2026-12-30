// SPDX-License-Identifier: Apache-2.0
//! Stateful accumulator for context-sensitive DXF `HATCH` boundary loops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::model::{HatchEdge, HatchPath, HatchPathKind, HatchPolylineVertex};
use crate::stream::GroupValue;

/// Maximum boundary path loops accumulated inside a single `HATCH`.
// resource-cap: MAX_HATCH_LOOPS = 2
const MAX_HATCH_LOOPS: usize = 16_384;
/// Maximum vertices or edges accumulated inside a single `HATCH` loop.
// resource-cap: MAX_HATCH_LOOP_ITEMS = 2
const MAX_HATCH_LOOP_ITEMS: usize = 65_536;
/// Maximum knots, control points, or fit points accumulated inside a `HATCH` spline edge.
// resource-cap: MAX_HATCH_SPLINE_ITEMS = 2
const MAX_HATCH_SPLINE_ITEMS: usize = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HatchPhase {
    Header,
    LoopHeader,
    PolylineVerts,
    EdgeLoop,
    Done,
}

#[derive(Debug, Clone)]
enum EdgeAccum {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    CircularArc {
        center: [f64; 2],
        radius: f64,
        start_angle_deg: f64,
        end_angle_deg: f64,
        ccw: bool,
    },
    EllipticArc {
        center: [f64; 2],
        major_endpoint: [f64; 2],
        ratio: f64,
        start_angle_deg: f64,
        end_angle_deg: f64,
        ccw: bool,
    },
    Spline {
        degree: i64,
        rational: bool,
        periodic: bool,
        knots: Vec<f64>,
        control_points: Vec<[f64; 2]>,
        ctrl_cur: Option<[f64; 2]>,
        weights: Vec<f64>,
        fit_points: Vec<[f64; 2]>,
        fit_cur: Option<[f64; 2]>,
        saw_fit_count: bool,
        fit_remaining: usize,
    },
}

impl EdgeAccum {
    fn from_type(edge_type: i64) -> Option<Self> {
        match edge_type {
            1 => Some(Self::Line {
                start: [0.0, 0.0],
                end: [0.0, 0.0],
            }),
            2 => Some(Self::CircularArc {
                center: [0.0, 0.0],
                radius: 0.0,
                start_angle_deg: 0.0,
                end_angle_deg: 360.0,
                ccw: true,
            }),
            3 => Some(Self::EllipticArc {
                center: [0.0, 0.0],
                major_endpoint: [1.0, 0.0],
                ratio: 1.0,
                start_angle_deg: 0.0,
                end_angle_deg: 360.0,
                ccw: true,
            }),
            4 => Some(Self::Spline {
                degree: 3,
                rational: false,
                periodic: false,
                knots: Vec::new(),
                control_points: Vec::new(),
                ctrl_cur: None,
                weights: Vec::new(),
                fit_points: Vec::new(),
                fit_cur: None,
                saw_fit_count: false,
                fit_remaining: 0,
            }),
            _ => None,
        }
    }

    fn finish(self) -> HatchEdge {
        match self {
            Self::Line { start, end } => HatchEdge::Line { start, end },
            Self::CircularArc {
                center,
                radius,
                start_angle_deg,
                end_angle_deg,
                ccw,
            } => HatchEdge::CircularArc {
                center,
                radius,
                start_angle_deg,
                end_angle_deg,
                ccw,
            },
            Self::EllipticArc {
                center,
                major_endpoint,
                ratio,
                start_angle_deg,
                end_angle_deg,
                ccw,
            } => HatchEdge::EllipticArc {
                center,
                major_endpoint,
                ratio,
                start_angle_deg,
                end_angle_deg,
                ccw,
            },
            Self::Spline {
                degree,
                rational,
                periodic,
                knots,
                mut control_points,
                ctrl_cur,
                weights,
                mut fit_points,
                fit_cur,
                ..
            } => {
                if let Some(last) = ctrl_cur {
                    if control_points.len() < MAX_HATCH_SPLINE_ITEMS {
                        control_points.push(last);
                    }
                }
                if let Some(last) = fit_cur {
                    if fit_points.len() < MAX_HATCH_SPLINE_ITEMS {
                        fit_points.push(last);
                    }
                }
                HatchEdge::Spline {
                    degree,
                    rational,
                    periodic,
                    knots,
                    control_points,
                    weights,
                    fit_points,
                }
            }
        }
    }
}

/// Accumulator for a DXF `HATCH` entity's boundary paths and fill header.
#[derive(Debug)]
pub(crate) struct HatchState {
    pub(crate) elevation: f64,
    pub(crate) pattern_name: Option<String>,
    pub(crate) solid_fill: bool,
    pub(crate) paths: Vec<HatchPath>,
    pub(crate) capped: bool,
    phase: HatchPhase,
    loop_flags: i64,
    poly_closed: bool,
    poly_verts: Vec<HatchPolylineVertex>,
    poly_cur: Option<HatchPolylineVertex>,
    edges: Vec<HatchEdge>,
    edge_cur: Option<EdgeAccum>,
    edges_expected: usize,
}

impl Default for HatchState {
    fn default() -> Self {
        Self {
            elevation: 0.0,
            pattern_name: None,
            solid_fill: false,
            paths: Vec::new(),
            capped: false,
            phase: HatchPhase::Header,
            loop_flags: 0,
            poly_closed: true,
            poly_verts: Vec::new(),
            poly_cur: None,
            edges: Vec::new(),
            edge_cur: None,
            edges_expected: 0,
        }
    }
}

impl HatchState {
    pub(crate) fn apply(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        if self.phase == HatchPhase::Done {
            return;
        }
        // Group code 92 always opens a new boundary path loop.
        if code == 92 {
            self.flush_loop();
            self.loop_flags = value.parse_i64().unwrap_or(0);
            self.poly_closed = true;
            self.edges_expected = 0;
            self.phase = HatchPhase::LoopHeader;
            return;
        }
        // Hatch pattern/gradient trailer codes terminate boundary path sections.
        if matches!(code, 75 | 76 | 52 | 41 | 77 | 78 | 98 | 450 | 460 | 470)
            && self.phase != HatchPhase::Header
        {
            self.flush_loop();
            self.phase = HatchPhase::Done;
            return;
        }
        match self.phase {
            HatchPhase::Header => match code {
                2 => {
                    if let Some(raw) = value.as_raw_bytes() {
                        let s = decode_text(raw).trim().to_owned();
                        if !s.is_empty() {
                            self.pattern_name = Some(s);
                        }
                    }
                }
                30 => {
                    if let Some(v) = value.parse_f64() {
                        self.elevation = v;
                    }
                }
                70 => {
                    if let Some(v) = value.parse_i64() {
                        self.solid_fill = v != 0;
                    }
                }
                _ => {}
            },
            HatchPhase::LoopHeader => {
                let is_polyline = (self.loop_flags & 2) != 0;
                if is_polyline {
                    match code {
                        72 => {}
                        73 => {
                            if let Some(v) = value.parse_i64() {
                                self.poly_closed = v != 0;
                            }
                        }
                        93 => {
                            self.phase = HatchPhase::PolylineVerts;
                        }
                        _ => {}
                    }
                } else if code == 93 {
                    self.edges_expected = value
                        .parse_i64()
                        .and_then(|v| usize::try_from(v.max(0)).ok())
                        .unwrap_or(0);
                    self.phase = HatchPhase::EdgeLoop;
                } else if code == 72 {
                    self.start_edge(value);
                    self.phase = HatchPhase::EdgeLoop;
                }
            }
            HatchPhase::PolylineVerts => match code {
                10 => {
                    if let Some(x) = value.parse_f64() {
                        self.flush_poly_vert();
                        self.poly_cur = Some(HatchPolylineVertex {
                            point: [x, 0.0],
                            bulge: 0.0,
                        });
                    }
                }
                20 => {
                    if let Some(y) = value.parse_f64() {
                        if let Some(cur) = self.poly_cur.as_mut() {
                            cur.point[1] = y;
                        }
                    }
                }
                42 => {
                    if let Some(b) = value.parse_f64() {
                        if let Some(cur) = self.poly_cur.as_mut() {
                            cur.bulge = b;
                        }
                    }
                }
                97 => {
                    self.flush_loop();
                    self.phase = HatchPhase::Header;
                }
                _ => {}
            },
            HatchPhase::EdgeLoop => self.apply_edge_pair(code, value),
            HatchPhase::Done => {}
        }
    }

    pub(crate) fn finish(mut self) -> (f64, Option<String>, bool, Vec<HatchPath>, bool) {
        self.flush_loop();
        (
            self.elevation,
            self.pattern_name,
            self.solid_fill,
            self.paths,
            self.capped,
        )
    }

    fn start_edge(&mut self, value: &GroupValue<'_>) {
        self.flush_edge();
        if let Some(ty) = value.parse_i64() {
            self.edge_cur = EdgeAccum::from_type(ty);
        }
    }

    fn apply_edge_pair(&mut self, code: i32, value: &GroupValue<'_>) {
        if code == 72 {
            self.start_edge(value);
            return;
        }
        // Distinguish spline fit-point count (97) from loop source-object count (97).
        if code == 97 {
            if let Some(EdgeAccum::Spline {
                saw_fit_count,
                fit_remaining,
                ..
            }) = self.edge_cur.as_mut()
            {
                let more_edges = self
                    .edges
                    .len()
                    .checked_add(1)
                    .is_some_and(|next| next < self.edges_expected);
                if !*saw_fit_count && more_edges {
                    *saw_fit_count = true;
                    *fit_remaining = value
                        .parse_i64()
                        .and_then(|v| usize::try_from(v.max(0)).ok())
                        .unwrap_or(0);
                    return;
                }
            }
            self.flush_loop();
            self.phase = HatchPhase::Header;
            return;
        }

        let Some(edge) = self.edge_cur.as_mut() else {
            return;
        };
        let mut hit_cap = false;
        match edge {
            EdgeAccum::Line { start, end } => match code {
                10 => set_f(&mut start[0], value),
                20 => set_f(&mut start[1], value),
                11 => set_f(&mut end[0], value),
                21 => set_f(&mut end[1], value),
                _ => {}
            },
            EdgeAccum::CircularArc {
                center,
                radius,
                start_angle_deg,
                end_angle_deg,
                ccw,
            } => match code {
                10 => set_f(&mut center[0], value),
                20 => set_f(&mut center[1], value),
                40 => set_f(radius, value),
                50 => set_f(start_angle_deg, value),
                51 => set_f(end_angle_deg, value),
                73 => {
                    if let Some(v) = value.parse_i64() {
                        *ccw = v != 0;
                    }
                }
                _ => {}
            },
            EdgeAccum::EllipticArc {
                center,
                major_endpoint,
                ratio,
                start_angle_deg,
                end_angle_deg,
                ccw,
            } => match code {
                10 => set_f(&mut center[0], value),
                20 => set_f(&mut center[1], value),
                11 => set_f(&mut major_endpoint[0], value),
                21 => set_f(&mut major_endpoint[1], value),
                40 => set_f(ratio, value),
                50 => set_f(start_angle_deg, value),
                51 => set_f(end_angle_deg, value),
                73 => {
                    if let Some(v) = value.parse_i64() {
                        *ccw = v != 0;
                    }
                }
                _ => {}
            },
            EdgeAccum::Spline {
                degree,
                rational,
                periodic,
                knots,
                control_points,
                ctrl_cur,
                weights,
                fit_points,
                fit_cur,
                fit_remaining,
                ..
            } => match code {
                94 => {
                    if let Some(v) = value.parse_i64() {
                        *degree = v;
                    }
                }
                73 => {
                    if let Some(v) = value.parse_i64() {
                        *rational = v != 0;
                    }
                }
                74 => {
                    if let Some(v) = value.parse_i64() {
                        *periodic = v != 0;
                    }
                }
                40 => {
                    if let Some(k) = value.parse_f64() {
                        if knots.len() < MAX_HATCH_SPLINE_ITEMS {
                            knots.push(k);
                        } else {
                            hit_cap = true;
                        }
                    }
                }
                42 => {
                    if let Some(w) = value.parse_f64() {
                        if weights.len() < MAX_HATCH_SPLINE_ITEMS {
                            weights.push(w);
                        } else {
                            hit_cap = true;
                        }
                    }
                }
                10 => {
                    if let Some(x) = value.parse_f64() {
                        if let Some(prev) = ctrl_cur.take() {
                            if control_points.len() < MAX_HATCH_SPLINE_ITEMS {
                                control_points.push(prev);
                            } else {
                                hit_cap = true;
                            }
                        }
                        *ctrl_cur = Some([x, 0.0]);
                    }
                }
                20 => {
                    if let Some(y) = value.parse_f64() {
                        if let Some(cur) = ctrl_cur.as_mut() {
                            cur[1] = y;
                        }
                    }
                }
                11 => {
                    if let Some(x) = value.parse_f64() {
                        if let Some(prev) = fit_cur.take() {
                            if fit_points.len() < MAX_HATCH_SPLINE_ITEMS {
                                fit_points.push(prev);
                            } else {
                                hit_cap = true;
                            }
                        }
                        *fit_cur = Some([x, 0.0]);
                        *fit_remaining = fit_remaining.checked_sub(1).unwrap_or(0);
                    }
                }
                21 => {
                    if let Some(y) = value.parse_f64() {
                        if let Some(cur) = fit_cur.as_mut() {
                            cur[1] = y;
                        }
                    }
                }
                _ => {}
            },
        }
        if hit_cap {
            self.capped = true;
        }
    }

    fn flush_poly_vert(&mut self) {
        if let Some(prev) = self.poly_cur.take() {
            if self.poly_verts.len() < MAX_HATCH_LOOP_ITEMS {
                self.poly_verts.push(prev);
            } else {
                self.capped = true;
            }
        }
    }

    fn flush_edge(&mut self) {
        if let Some(edge) = self.edge_cur.take() {
            if self.edges.len() < MAX_HATCH_LOOP_ITEMS {
                self.edges.push(edge.finish());
            } else {
                self.capped = true;
            }
        }
    }

    fn flush_loop(&mut self) {
        self.flush_poly_vert();
        self.flush_edge();
        let kind = if (self.loop_flags & 2) != 0 && !self.poly_verts.is_empty() {
            Some(HatchPathKind::Polyline {
                closed: self.poly_closed,
                vertices: std::mem::take(&mut self.poly_verts),
            })
        } else if !self.edges.is_empty() {
            Some(HatchPathKind::Edges(std::mem::take(&mut self.edges)))
        } else {
            self.poly_verts.clear();
            self.edges.clear();
            None
        };
        if let Some(kind) = kind {
            if self.paths.len() < MAX_HATCH_LOOPS {
                self.paths.push(HatchPath {
                    flags: self.loop_flags,
                    kind,
                });
            } else {
                self.capped = true;
            }
        }
        self.loop_flags = 0;
        self.edges_expected = 0;
    }
}

fn set_f(slot: &mut f64, value: &GroupValue<'_>) {
    if let Some(v) = value.parse_f64() {
        *slot = v;
    }
}
