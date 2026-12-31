// SPDX-License-Identifier: Apache-2.0
//! Bounded parser for DXF `MULTILEADER` (`AcDbMLeader`) entities including
//! nested `CONTEXT_DATA{`, `LEADER{`, and `LEADER_LINE{` blocks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::stream::GroupValue;

/// Maximum `LEADER{` branches retained inside one `MULTILEADER`.
// resource-cap: MAX_MLEADER_BRANCHES = 1
const MAX_MLEADER_BRANCHES: usize = 64;
/// Maximum `LEADER_LINE{` polylines retained inside one `LEADER{` branch.
// resource-cap: MAX_MLEADER_LINES = 1
const MAX_MLEADER_LINES: usize = 64;
/// Maximum vertices retained inside one `LEADER_LINE{`.
// resource-cap: MAX_MLEADER_VERTICES = 2
const MAX_MLEADER_VERTICES: usize = 4_096;

/// One `LEADER_LINE{ ... }` vertex sequence inside a `MULTILEADER`.
#[derive(Debug, Clone, Default)]
pub(crate) struct MleaderLine {
    pub(crate) vertices: Vec<[f64; 3]>,
}

/// One `LEADER{ ... }` branch inside a `MULTILEADER`.
#[derive(Debug, Clone, Default)]
pub(crate) struct MleaderBranch {
    pub(crate) last_point: Option<[f64; 3]>,
    pub(crate) dogleg_vec: Option<[f64; 3]>,
    pub(crate) dogleg_length: Option<f64>,
    pub(crate) lines: Vec<MleaderLine>,
}

/// Parsed payload of a DXF `MULTILEADER` entity.
#[derive(Debug, Clone, Default)]
pub(crate) struct MleaderData {
    pub(crate) override_flags: i64,
    pub(crate) leader_type: Option<i64>,
    pub(crate) content_type: Option<i64>,
    pub(crate) content_scale: Option<f64>,
    pub(crate) content_base: Option<[f64; 3]>,
    pub(crate) has_mtext: bool,
    pub(crate) mtext: Option<String>,
    pub(crate) text_location: Option<[f64; 3]>,
    pub(crate) text_normal: Option<[f64; 3]>,
    pub(crate) text_direction: Option<[f64; 3]>,
    pub(crate) text_height: Option<f64>,
    pub(crate) text_rotation_rad: Option<f64>,
    pub(crate) has_block: bool,
    pub(crate) block_handle: Option<String>,
    pub(crate) block_position: Option<[f64; 3]>,
    pub(crate) block_normal: Option<[f64; 3]>,
    pub(crate) block_scale: Option<[f64; 3]>,
    pub(crate) block_rotation_rad: Option<f64>,
    pub(crate) branches: Vec<MleaderBranch>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MleaderScope {
    Root,
    ContextData,
    Leader,
    LeaderLine,
}

/// Streaming state machine that parses one DXF `MULTILEADER` entity's groups.
#[derive(Debug)]
pub(crate) struct MleaderBuilder {
    scope: MleaderScope,
    data: MleaderData,
    cur_branch: Option<MleaderBranch>,
    cur_line: Option<MleaderLine>,
    cur_pt10: Option<[f64; 3]>,
    cur_pt11: Option<[f64; 3]>,
    cur_pt12: Option<[f64; 3]>,
    cur_pt13: Option<[f64; 3]>,
    cur_pt14: Option<[f64; 3]>,
    cur_pt15: Option<[f64; 3]>,
    cur_pt16: Option<[f64; 3]>,
    capped: bool,
}

impl Default for MleaderBuilder {
    fn default() -> Self {
        Self {
            scope: MleaderScope::Root,
            data: MleaderData::default(),
            cur_branch: None,
            cur_line: None,
            cur_pt10: None,
            cur_pt11: None,
            cur_pt12: None,
            cur_pt13: None,
            cur_pt14: None,
            cur_pt15: None,
            cur_pt16: None,
            capped: false,
        }
    }
}

impl MleaderBuilder {
    pub(crate) const fn was_capped(&self) -> bool {
        self.capped
    }

    /// Applies one non-common `(code, value)` pair to the `MULTILEADER` state machine.
    pub(crate) fn apply(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        match code {
            300 if value.as_trimmed_str() == Some("CONTEXT_DATA{") => {
                self.flush_leader();
                self.scope = MleaderScope::ContextData;
                return;
            }
            301 if value.as_trimmed_str() == Some("}") => {
                self.flush_leader();
                self.flush_context_points();
                self.scope = MleaderScope::Root;
                return;
            }
            302 if value.as_trimmed_str() == Some("LEADER{") => {
                self.flush_leader();
                self.scope = MleaderScope::Leader;
                self.cur_branch = Some(MleaderBranch::default());
                return;
            }
            303 if value.as_trimmed_str() == Some("}") => {
                self.flush_leader();
                self.scope = MleaderScope::ContextData;
                return;
            }
            304 if self.scope == MleaderScope::Leader
                && value.as_trimmed_str() == Some("LEADER_LINE{") =>
            {
                self.flush_line();
                self.scope = MleaderScope::LeaderLine;
                self.cur_line = Some(MleaderLine::default());
                return;
            }
            305 if value.as_trimmed_str() == Some("}") => {
                self.flush_line();
                self.scope = MleaderScope::Leader;
                return;
            }
            _ => {}
        }

        match self.scope {
            MleaderScope::Root => self.apply_root(code, value),
            MleaderScope::ContextData => self.apply_context(code, value, decode_text),
            MleaderScope::Leader => self.apply_leader(code, value),
            MleaderScope::LeaderLine => self.apply_leader_line(code, value),
        }
    }

    fn apply_root(&mut self, code: i32, value: &GroupValue<'_>) {
        match code {
            90 => {
                if let Some(v) = value.parse_i64() {
                    self.data.override_flags = v;
                }
            }
            170 => {
                if let Some(v) = value.parse_i64() {
                    self.data.leader_type = Some(v);
                }
            }
            172 => {
                if let Some(v) = value.parse_i64() {
                    self.data.content_type = Some(v);
                }
            }
            344 => {
                if let Some(h) = value.as_trimmed_str() {
                    if !h.is_empty() {
                        self.data.block_handle = Some(h.to_owned());
                    }
                }
            }
            _ => {}
        }
    }

    fn apply_context(
        &mut self,
        code: i32,
        value: &GroupValue<'_>,
        decode_text: &mut impl FnMut(&[u8]) -> String,
    ) {
        match code {
            40 => {
                if let Some(v) = value.parse_f64() {
                    self.data.content_scale = Some(v);
                }
            }
            41 => {
                if let Some(v) = value.parse_f64() {
                    self.data.text_height = Some(v);
                }
            }
            42 => {
                if let Some(v) = value.parse_f64() {
                    self.data.text_rotation_rad = Some(v);
                }
            }
            46 => {
                if let Some(v) = value.parse_f64() {
                    self.data.block_rotation_rad = Some(v);
                }
            }
            290 => {
                if let Some(v) = value.parse_i64() {
                    self.data.has_mtext = v != 0;
                }
            }
            296 => {
                if let Some(v) = value.parse_i64() {
                    self.data.has_block = v != 0;
                }
            }
            304 => {
                if let Some(raw) = value.as_raw_bytes() {
                    let s = decode_text(raw);
                    if let Some(existing) = self.data.mtext.as_mut() {
                        existing.push_str(&s);
                    } else {
                        self.data.mtext = Some(s);
                    }
                }
            }
            341 => {
                if let Some(h) = value.as_trimmed_str() {
                    if !h.is_empty() {
                        self.data.block_handle = Some(h.to_owned());
                    }
                }
            }
            10 => set_pt(&mut self.cur_pt10, 0, value),
            20 => set_pt(&mut self.cur_pt10, 1, value),
            30 => set_pt(&mut self.cur_pt10, 2, value),
            11 => set_pt(&mut self.cur_pt11, 0, value),
            21 => set_pt(&mut self.cur_pt11, 1, value),
            31 => set_pt(&mut self.cur_pt11, 2, value),
            12 => set_pt(&mut self.cur_pt12, 0, value),
            22 => set_pt(&mut self.cur_pt12, 1, value),
            32 => set_pt(&mut self.cur_pt12, 2, value),
            13 => set_pt(&mut self.cur_pt13, 0, value),
            23 => set_pt(&mut self.cur_pt13, 1, value),
            33 => set_pt(&mut self.cur_pt13, 2, value),
            14 => set_pt(&mut self.cur_pt14, 0, value),
            24 => set_pt(&mut self.cur_pt14, 1, value),
            34 => set_pt(&mut self.cur_pt14, 2, value),
            15 => set_pt(&mut self.cur_pt15, 0, value),
            25 => set_pt(&mut self.cur_pt15, 1, value),
            35 => set_pt(&mut self.cur_pt15, 2, value),
            16 => set_pt(&mut self.cur_pt16, 0, value),
            26 => set_pt(&mut self.cur_pt16, 1, value),
            36 => set_pt(&mut self.cur_pt16, 2, value),
            _ => {}
        }
    }

    fn apply_leader(&mut self, code: i32, value: &GroupValue<'_>) {
        let Some(branch) = self.cur_branch.as_mut() else {
            return;
        };
        match code {
            10 => set_pt(&mut branch.last_point, 0, value),
            20 => set_pt(&mut branch.last_point, 1, value),
            30 => set_pt(&mut branch.last_point, 2, value),
            11 => set_pt(&mut branch.dogleg_vec, 0, value),
            21 => set_pt(&mut branch.dogleg_vec, 1, value),
            31 => set_pt(&mut branch.dogleg_vec, 2, value),
            40 => {
                if let Some(v) = value.parse_f64() {
                    branch.dogleg_length = Some(v);
                }
            }
            _ => {}
        }
    }

    fn apply_leader_line(&mut self, code: i32, value: &GroupValue<'_>) {
        let Some(line) = self.cur_line.as_mut() else {
            return;
        };
        match code {
            10 => {
                if let Some(x) = value.parse_f64() {
                    if let Some(prev) = self.cur_pt10.take() {
                        if line.vertices.len() < MAX_MLEADER_VERTICES {
                            line.vertices.push(prev);
                        } else {
                            self.capped = true;
                        }
                    }
                    self.cur_pt10 = Some([x, 0.0, 0.0]);
                }
            }
            20 => {
                if let Some(y) = value.parse_f64() {
                    if let Some(cur) = self.cur_pt10.as_mut() {
                        cur[1] = y;
                    }
                }
            }
            30 => {
                if let Some(z) = value.parse_f64() {
                    if let Some(cur) = self.cur_pt10.as_mut() {
                        cur[2] = z;
                    }
                }
            }
            _ => {}
        }
    }

    fn flush_line(&mut self) {
        if let Some(mut line) = self.cur_line.take() {
            if let Some(last) = self.cur_pt10.take() {
                if line.vertices.len() < MAX_MLEADER_VERTICES {
                    line.vertices.push(last);
                } else {
                    self.capped = true;
                }
            }
            if !line.vertices.is_empty() {
                if let Some(branch) = self.cur_branch.as_mut() {
                    if branch.lines.len() < MAX_MLEADER_LINES {
                        branch.lines.push(line);
                    } else {
                        self.capped = true;
                    }
                }
            }
        }
    }

    fn flush_leader(&mut self) {
        self.flush_line();
        if let Some(branch) = self.cur_branch.take() {
            if self.data.branches.len() < MAX_MLEADER_BRANCHES {
                self.data.branches.push(branch);
            } else {
                self.capped = true;
            }
        }
    }

    fn flush_context_points(&mut self) {
        if let Some(p) = self.cur_pt10.take() {
            self.data.content_base = Some(p);
        }
        if let Some(p) = self.cur_pt11.take() {
            self.data.text_normal = Some(p);
        }
        if let Some(p) = self.cur_pt12.take() {
            self.data.text_location = Some(p);
        }
        if let Some(p) = self.cur_pt13.take() {
            self.data.text_direction = Some(p);
        }
        if let Some(p) = self.cur_pt14.take() {
            self.data.block_normal = Some(p);
        }
        if let Some(p) = self.cur_pt15.take() {
            self.data.block_position = Some(p);
        }
        if let Some(p) = self.cur_pt16.take() {
            self.data.block_scale = Some(p);
        }
    }

    pub(crate) fn finish(mut self) -> MleaderData {
        self.flush_leader();
        self.flush_context_points();
        self.data
    }
}

fn set_pt(slot: &mut Option<[f64; 3]>, axis: usize, value: &GroupValue<'_>) {
    if let Some(v) = value.parse_f64() {
        slot.get_or_insert([0.0, 0.0, 0.0])[axis] = v;
    }
}

/// Squared distance below which consecutive leader stroke points coincide.
const COINCIDENT_POINT_DIST_SQ: f64 = 1.0e-18;
/// Minimum positive dogleg length or vector norm accepted on a leader branch.
const MIN_DOGLEG_LEN: f64 = 1.0e-12;

/// Builds the full stroke polyline for one `LEADER_LINE{` inside `branch`,
/// appending the branch landing point and dogleg endpoint when distinct.
pub(crate) fn build_branch_line_points(
    branch: &MleaderBranch,
    line: &MleaderLine,
) -> Vec<[f64; 3]> {
    let mut pts = line.vertices.clone();
    if let Some(last_pt) = branch.last_point {
        if pts
            .last()
            .is_none_or(|p| dist_sq(*p, last_pt) > COINCIDENT_POINT_DIST_SQ)
        {
            pts.push(last_pt);
        }
        if let (Some(dog_vec), Some(dog_len)) = (branch.dogleg_vec, branch.dogleg_length) {
            if dog_len.is_finite() && dog_len > MIN_DOGLEG_LEN {
                let norm =
                    (dog_vec[0] * dog_vec[0] + dog_vec[1] * dog_vec[1] + dog_vec[2] * dog_vec[2])
                        .sqrt();
                if norm.is_finite() && norm > MIN_DOGLEG_LEN {
                    let end = [
                        last_pt[0] + (dog_vec[0] / norm) * dog_len,
                        last_pt[1] + (dog_vec[1] / norm) * dog_len,
                        last_pt[2] + (dog_vec[2] / norm) * dog_len,
                    ];
                    if pts
                        .last()
                        .is_none_or(|p| dist_sq(*p, end) > COINCIDENT_POINT_DIST_SQ)
                    {
                        pts.push(end);
                    }
                }
            }
        }
    }
    pts
}

fn dist_sq(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    dx * dx + dy * dy + dz * dz
}
