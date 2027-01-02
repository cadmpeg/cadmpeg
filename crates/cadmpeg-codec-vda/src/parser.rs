// SPDX-License-Identifier: Apache-2.0
//! Bounded DIN 66301 `VDA-FS` 1.0 and 2.0 ASCII lexer and statement parser.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::report::loss::LossNote;

use crate::detect::{is_vda_ident, strip_sequence_field, strip_vda_comment};
use crate::dialect::VdaDialect;
use crate::loss::VdaLossCode;
use crate::polynomial::{PolyConsSegment, PolyCurveSegment, PolySurfPatch, MAX_POLY_ORDER};

// resource-cap: MAX_PARSE_WORK = 4
const MAX_PARSE_WORK: usize = 4_000_000;

// resource-cap: MAX_HEADER_LINES = 2
const MAX_HEADER_LINES: usize = 4_096;

// resource-cap: MAX_STATEMENTS = 2
const MAX_STATEMENTS: usize = 200_000;

// resource-cap: MAX_STATEMENT_BYTES = 2
const MAX_STATEMENT_BYTES: usize = 16_777_216;

// resource-cap: MAX_POINT_SET_LEN = 2
const MAX_POINT_SET_LEN: usize = 500_000;

// resource-cap: MAX_CURVE_SEGMENTS = 2
const MAX_CURVE_SEGMENTS: usize = 100_000;

// resource-cap: MAX_SURF_PATCHES = 2
const MAX_SURF_PATCHES: usize = 250_000;

// resource-cap: MAX_FACE_LOOPS = 2
const MAX_FACE_LOOPS: usize = 4_096;

// resource-cap: MAX_LOOP_CURVES = 2
const MAX_LOOP_CURVES: usize = 16_384;

// resource-cap: MAX_GROUP_MEMBERS = 2
const MAX_GROUP_MEMBERS: usize = 100_000;

// resource-cap: MAX_SET_NESTING = 2
const MAX_SET_NESTING: usize = 64;

const EPS_MATRIX_BOTTOM_ROW: f64 = 1.0e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VdaLengthUnit {
    Millimeter,
    Centimeter,
    Meter,
    Inch,
}

impl VdaLengthUnit {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Millimeter => "mm",
            Self::Centimeter => "cm",
            Self::Meter => "m",
            Self::Inch => "in",
        }
    }

    pub(crate) const fn to_mm_factor(self) -> f64 {
        use cadmpeg_ir::design::units::UnitSymbol::{Cm, In, Mm, M};
        match self {
            Self::Millimeter => Mm.canonical().0,
            Self::Centimeter => Cm.canonical().0,
            Self::Meter => M.canonical().0,
            Self::Inch => In.canonical().0,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct VdaHeaderMeta {
    pub(crate) declared_version: Option<VdaDialect>,
    pub(crate) declared_version_text: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) sender: Option<String>,
    pub(crate) system: Option<String>,
    pub(crate) date: Option<String>,
    pub(crate) project: Option<String>,
    pub(crate) part: Option<String>,
    pub(crate) unit: Option<VdaLengthUnit>,
    pub(crate) tolerance: Option<f64>,
    pub(crate) line_count: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct BeginSetScope {
    pub(crate) name: String,
    pub(crate) parent: Option<usize>,
    pub(crate) members: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ConsCurvePartner {
    pub(crate) curve_name: String,
    pub(crate) s1: f64,
    pub(crate) s2: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct FaceLoopSegment {
    pub(crate) cons_name: String,
    pub(crate) t_start: f64,
    pub(crate) t_end: f64,
}

#[derive(Debug, Clone)]
pub(crate) struct TopPair {
    pub(crate) face1: String,
    pub(crate) cons1: String,
    pub(crate) t1_start: f64,
    pub(crate) t1_end: f64,
    pub(crate) face2: String,
    pub(crate) cons2: String,
    pub(crate) t2_start: f64,
    pub(crate) t2_end: f64,
    pub(crate) tol: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) enum VdaEntity {
    Point([f64; 3]),
    Pset(Vec<[f64; 3]>),
    Mdi(Vec<([f64; 3], [f64; 3])>),
    Circle {
        center: [f64; 3],
        radius: f64,
        u_dir: [f64; 3],
        v_dir: [f64; 3],
        start_deg: f64,
        end_deg: f64,
    },
    Curve {
        knots: Vec<f64>,
        segments: Vec<PolyCurveSegment>,
    },
    Surf {
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        nu: usize,
        nv: usize,
        patches: Vec<PolySurfPatch>,
    },
    Cons {
        surf_name: String,
        partner: Option<ConsCurvePartner>,
        knots: Vec<f64>,
        segments: Vec<PolyConsSegment>,
    },
    Face {
        surf_name: String,
        loops: Vec<Vec<FaceLoopSegment>>,
    },
    Top {
        pair: Option<TopPair>,
        refs: Vec<String>,
    },
    Group {
        members: Vec<String>,
    },
    Set {
        members: Vec<String>,
    },
    Tmat {
        rows: [[f64; 4]; 3],
    },
    Tlist {
        tmats: Vec<String>,
    },
    Trans {
        first: String,
        second: String,
        is_copy: bool,
    },
    Unsupported {
        keyword: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct VdaEntityRecord {
    pub(crate) ordinal: usize,
    pub(crate) name: String,
    pub(crate) line: usize,
    pub(crate) kind: VdaEntity,
}

#[derive(Debug, Default)]
pub(crate) struct VdaDocument {
    pub(crate) header_name: Option<String>,
    pub(crate) header: VdaHeaderMeta,
    pub(crate) entities: Vec<VdaEntityRecord>,
    pub(crate) begin_sets: Vec<BeginSetScope>,
    pub(crate) entity_type_counts: BTreeMap<String, u64>,
    pub(crate) has_end: bool,
    pub(crate) has_v2_construct: bool,
    pub(crate) scan_capped: bool,
    pub(crate) losses: Vec<LossNote>,
}

impl VdaDocument {
    pub(crate) fn dialect(&self) -> VdaDialect {
        if self.has_v2_construct || self.header.declared_version == Some(VdaDialect::V2) {
            VdaDialect::V2
        } else {
            VdaDialect::V1
        }
    }
}

#[derive(Debug)]
struct PendingStatement {
    name: String,
    keyword: String,
    line: usize,
    body: String,
}

fn bump_entity_count(counts: &mut BTreeMap<String, u64>, keyword: String) -> bool {
    let entry = counts.entry(keyword).or_insert(0_u64);
    if let Some(next) = entry.checked_add(1) {
        *entry = next;
        true
    } else {
        false
    }
}

pub(crate) fn parse(bytes: &[u8], container_only: bool) -> VdaDocument {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let text = String::from_utf8_lossy(bytes);
    let work_cap = bytes
        .len()
        .checked_mul(8)
        .map_or(MAX_PARSE_WORK, |scaled| scaled.max(MAX_PARSE_WORK));
    let work = WorkBudget::new(work_cap);

    let mut doc = VdaDocument::default();
    let mut header_remaining: usize = 0;
    let mut header_lines_buf: Vec<String> = Vec::new();
    let mut pending: Option<PendingStatement> = None;
    let mut active_sets: Vec<usize> = Vec::new();
    let mut statement_count: usize = 0;

    for (zero_idx, raw_line) in text.split('\n').enumerate() {
        let Some(line_no) = zero_idx.checked_add(1) else {
            doc.scan_capped = true;
            break;
        };
        if !work.charge() {
            doc.scan_capped = true;
            doc.losses.push(
                VdaLossCode::ScanCapped
                    .note(format!("VDA-FS parse work cap reached at line {line_no}")),
            );
            break;
        }

        let raw_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let data_col = strip_sequence_field(raw_line);

        if let Some(next_header) = header_remaining.checked_sub(1) {
            header_lines_buf.push(data_col.trim_end().to_owned());
            header_remaining = next_header;
            if header_remaining == 0 {
                extract_header_meta(&header_lines_buf, &mut doc.header, &mut doc.losses);
                header_lines_buf.clear();
            }
            continue;
        }

        let stripped = strip_vda_comment(data_col).trim();
        if stripped.is_empty() {
            continue;
        }

        if let Some(start) = classify_line_start(stripped) {
            if let Some(stmt) = pending.take() {
                finish_statement(stmt, container_only, &work, &active_sets, &mut doc);
                if doc.scan_capped {
                    break;
                }
            }

            let Some(next_stmt) = statement_count.checked_add(1) else {
                doc.scan_capped = true;
                break;
            };
            statement_count = next_stmt;
            if statement_count > MAX_STATEMENTS {
                doc.scan_capped = true;
                doc.losses.push(VdaLossCode::ScanCapped.note(format!(
                    "VDA-FS statement count exceeded {MAX_STATEMENTS} at line {line_no}"
                )));
                break;
            }

            match start {
                LineStart::End => {
                    doc.has_end = true;
                    break;
                }
                LineStart::Header { name, count } => {
                    doc.header_name = Some(name);
                    if count > MAX_HEADER_LINES {
                        doc.losses.push(VdaLossCode::HeaderUnreadable.note(format!(
                            "HEADER line count {count} exceeds cap {MAX_HEADER_LINES}; clamping"
                        )));
                        header_remaining = MAX_HEADER_LINES;
                    } else {
                        header_remaining = count;
                    }
                    doc.header.line_count = doc
                        .header
                        .line_count
                        .checked_add(header_remaining)
                        .unwrap_or(MAX_HEADER_LINES);
                    header_lines_buf.clear();
                }
                LineStart::BeginSet { name } => {
                    doc.has_v2_construct = true;
                    if !bump_entity_count(&mut doc.entity_type_counts, "BEGINSET".to_owned()) {
                        doc.scan_capped = true;
                        break;
                    }
                    if active_sets.len() >= MAX_SET_NESTING {
                        doc.losses.push(VdaLossCode::SyntaxNoncanonical.note(format!(
                            "BEGINSET '{name}' at line {line_no} exceeds nesting cap {MAX_SET_NESTING}"
                        )));
                    } else {
                        let ordinal = doc.begin_sets.len();
                        let parent = active_sets.last().copied();
                        doc.begin_sets.push(BeginSetScope {
                            name,
                            parent,
                            members: Vec::new(),
                        });
                        active_sets.push(ordinal);
                    }
                }
                LineStart::EndSet => {
                    doc.has_v2_construct = true;
                    if !bump_entity_count(&mut doc.entity_type_counts, "ENDSET".to_owned()) {
                        doc.scan_capped = true;
                        break;
                    }
                    if active_sets.pop().is_none() {
                        doc.losses.push(
                            VdaLossCode::SyntaxNoncanonical
                                .note(format!("unmatched ENDSET at line {line_no}")),
                        );
                    }
                }
                LineStart::NamedEntity {
                    name,
                    keyword,
                    rest,
                } => {
                    pending = Some(PendingStatement {
                        name,
                        keyword,
                        line: line_no,
                        body: rest.to_owned(),
                    });
                }
            }
        } else if let Some(stmt) = pending.as_mut() {
            if !container_only {
                let needed = stmt
                    .body
                    .len()
                    .checked_add(stripped.len())
                    .and_then(|v| v.checked_add(1));
                if needed.is_none_or(|len| len > MAX_STATEMENT_BYTES) {
                    doc.scan_capped = true;
                    doc.losses.push(VdaLossCode::ScanCapped.note(format!(
                        "statement '{}' at line {} exceeded {} bytes",
                        stmt.name, stmt.line, MAX_STATEMENT_BYTES
                    )));
                    pending = None;
                    break;
                }
                if !stmt.body.is_empty() {
                    stmt.body.push(' ');
                }
                stmt.body.push_str(stripped);
            }
        } else {
            doc.losses.push(
                VdaLossCode::SyntaxNoncanonical
                    .note(format!("unrecognized VDA-FS line {line_no}: skipped")),
            );
        }
    }

    if header_remaining > 0 {
        doc.losses.push(VdaLossCode::HeaderUnreadable.note(format!(
            "HEADER block truncated with {header_remaining} expected line(s) missing"
        )));
        extract_header_meta(&header_lines_buf, &mut doc.header, &mut doc.losses);
    }

    if let Some(stmt) = pending.take() {
        if !doc.scan_capped {
            finish_statement(stmt, container_only, &work, &active_sets, &mut doc);
        }
    }

    if !active_sets.is_empty() && !doc.scan_capped {
        doc.losses
            .push(VdaLossCode::SyntaxNoncanonical.note(format!(
                "{} BEGINSET block(s) were not closed by ENDSET",
                active_sets.len()
            )));
    }

    doc
}

enum LineStart<'a> {
    End,
    Header {
        name: String,
        count: usize,
    },
    BeginSet {
        name: String,
    },
    EndSet,
    NamedEntity {
        name: String,
        keyword: String,
        rest: &'a str,
    },
}

fn classify_line_start(line: &str) -> Option<LineStart<'_>> {
    let upper = line.to_ascii_uppercase();
    if upper == "END" || upper == "END/" || upper.starts_with("END ") {
        return Some(LineStart::End);
    }
    if upper == "ENDSET" || upper == "ENDSET/" || upper.starts_with("ENDSET ") {
        return Some(LineStart::EndSet);
    }
    if upper == "BEGINSET" {
        return Some(LineStart::BeginSet {
            name: "SET".to_owned(),
        });
    }
    if let Some(after) = strip_prefix_ignore_ascii_case(line, "BEGINSET") {
        let after = after.trim_start();
        if let Some(rest) = after.strip_prefix('/') {
            let set_name = rest.trim();
            if !set_name.is_empty() {
                return Some(LineStart::BeginSet {
                    name: set_name.to_owned(),
                });
            }
        }
    }

    let (lhs, rhs) = line.split_once('=')?;
    let name = lhs.trim();
    if !is_vda_ident(name) {
        return None;
    }
    let rhs = rhs.trim();
    if rhs.eq_ignore_ascii_case("BEGINSET") {
        return Some(LineStart::BeginSet {
            name: name.to_owned(),
        });
    }
    if rhs.eq_ignore_ascii_case("ENDSET") {
        return Some(LineStart::EndSet);
    }

    let (kw_raw, rest) = rhs.split_once('/')?;
    let kw = kw_raw.trim();
    if kw.is_empty() || !kw.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let kw_upper = kw.to_ascii_uppercase();
    if kw_upper == "HEADER" {
        let count_str = rest.trim().split(',').next().unwrap_or("").trim();
        let count = count_str.parse::<usize>().ok()?;
        return Some(LineStart::Header {
            name: name.to_owned(),
            count,
        });
    }
    if kw_upper == "BEGINSET" {
        return Some(LineStart::BeginSet {
            name: name.to_owned(),
        });
    }
    if kw_upper == "ENDSET" {
        return Some(LineStart::EndSet);
    }

    Some(LineStart::NamedEntity {
        name: name.to_owned(),
        keyword: kw_upper,
        rest: rest.trim(),
    })
}

fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        text.get(prefix.len()..)
    } else {
        None
    }
}

fn is_v2_keyword(kw: &str) -> bool {
    matches!(
        kw,
        "CIRCLE" | "CONS" | "FACE" | "TOP" | "SET" | "TMAT" | "TLIST" | "TRANS" | "COPY" | "TEXT"
    )
}

fn finish_statement(
    stmt: PendingStatement,
    container_only: bool,
    work: &WorkBudget,
    active_sets: &[usize],
    doc: &mut VdaDocument,
) {
    if is_v2_keyword(&stmt.keyword) {
        doc.has_v2_construct = true;
    }
    if !bump_entity_count(&mut doc.entity_type_counts, stmt.keyword.clone()) {
        doc.scan_capped = true;
        return;
    }

    if let Some(&set_idx) = active_sets.last() {
        if let Some(scope) = doc.begin_sets.get_mut(set_idx) {
            if scope.members.len() < MAX_GROUP_MEMBERS {
                scope.members.push(stmt.name.clone());
            }
        }
    }

    if container_only {
        return;
    }

    let tokens: Vec<&str> = stmt
        .body
        .split(',')
        .map(str::trim)
        .filter(|tok| !tok.is_empty())
        .collect();

    if !work.charge_by(tokens.len().max(1)) {
        doc.scan_capped = true;
        doc.losses.push(VdaLossCode::ScanCapped.note(format!(
            "VDA-FS token parse work cap reached at entity '{}' (line {})",
            stmt.name, stmt.line
        )));
        return;
    }

    let parsed = match stmt.keyword.as_str() {
        "POINT" => parse_point(&tokens),
        "PSET" => parse_pset(&tokens),
        "MDI" => parse_mdi(&tokens),
        "CIRCLE" => parse_circle(&tokens),
        "CURVE" => parse_curve(&tokens),
        "SURF" => parse_surf(&tokens),
        "CONS" => parse_cons(&tokens),
        "FACE" => parse_face(&tokens),
        "TOP" => Ok(parse_top(&tokens)),
        "GROUP" => parse_member_list(&tokens, false),
        "SET" => parse_member_list(&tokens, true),
        "TMAT" => parse_tmat(&tokens),
        "TLIST" => parse_tlist(&tokens),
        "TRANS" => parse_trans(&tokens, false),
        "COPY" => parse_trans(&tokens, true),
        other => Ok(VdaEntity::Unsupported {
            keyword: other.to_owned(),
        }),
    };

    match parsed {
        Ok(kind) => {
            let ordinal = doc.entities.len();
            doc.entities.push(VdaEntityRecord {
                ordinal,
                name: stmt.name,
                line: stmt.line,
                kind,
            });
        }
        Err(reason) => {
            doc.losses.push(VdaLossCode::EntityInvalid.note(format!(
                "{} '{}' at line {}: {reason}",
                stmt.keyword, stmt.name, stmt.line
            )));
        }
    }
}

fn parse_f64(token: &str) -> Result<f64, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("empty numeric token".to_owned());
    }
    let val = if trimmed.contains(['D', 'd']) {
        let normalized = trimmed.replace(['D', 'd'], "E");
        normalized
            .parse::<f64>()
            .map_err(|_| format!("invalid floating-point literal '{trimmed}'"))?
    } else {
        trimmed
            .parse::<f64>()
            .map_err(|_| format!("invalid floating-point literal '{trimmed}'"))?
    };
    if !val.is_finite() {
        return Err(format!("non-finite numeric value '{trimmed}'"));
    }
    Ok(val)
}

fn parse_usize(token: &str) -> Result<usize, String> {
    let trimmed = token.trim();
    if let Ok(value) = trimmed.parse::<usize>() {
        return Ok(value);
    }
    // Some VDA-FS writers emit integer counts as `1.0` or `4.`
    let as_real = parse_f64(trimmed)?;
    if as_real >= 0.0 && as_real.fract() == 0.0 && as_real <= f64::from(u32::MAX) {
        let formatted = format!("{as_real:.0}");
        formatted
            .parse::<usize>()
            .map_err(|_| format!("invalid integer count '{trimmed}'"))
    } else {
        Err(format!("invalid integer count '{trimmed}'"))
    }
}

struct Cursor<'a> {
    tokens: &'a [&'a str],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(tokens: &'a [&'a str]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.tokens.get(self.pos..).map_or(0, <[&str]>::len)
    }

    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.pos).copied()
    }

    fn next_str(&mut self, label: &str) -> Result<&'a str, String> {
        let tok = self
            .tokens
            .get(self.pos)
            .copied()
            .ok_or_else(|| format!("unexpected end of parameters reading {label}"))?;
        self.pos = self
            .pos
            .checked_add(1)
            .ok_or_else(|| format!("parameter index overflow reading {label}"))?;
        Ok(tok)
    }

    fn next_f64(&mut self, label: &str) -> Result<f64, String> {
        let tok = self.next_str(label)?;
        parse_f64(tok).map_err(|err| format!("{label}: {err}"))
    }

    fn next_usize(&mut self, label: &str) -> Result<usize, String> {
        let tok = self.next_str(label)?;
        parse_usize(tok).map_err(|err| format!("{label}: {err}"))
    }

    fn next_point3(&mut self, label: &str) -> Result<[f64; 3], String> {
        Ok([
            self.next_f64(label)?,
            self.next_f64(label)?,
            self.next_f64(label)?,
        ])
    }

    fn next_vec_f64(&mut self, count: usize, label: &str) -> Result<Vec<f64>, String> {
        if self.remaining() < count {
            return Err(format!(
                "expected {count} value(s) for {label}, found {}",
                self.remaining()
            ));
        }
        let mut out = Vec::new();
        for _ in 0..count {
            out.push(self.next_f64(label)?);
        }
        Ok(out)
    }
}

fn parse_point(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let coords = cur.next_point3("POINT coordinates")?;
    Ok(VdaEntity::Point(coords))
}

fn parse_pset(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let count = cur.next_usize("PSET point count")?;
    if count == 0 || count > MAX_POINT_SET_LEN {
        return Err(format!(
            "PSET point count {count} outside 1..={MAX_POINT_SET_LEN}"
        ));
    }
    let needed = count
        .checked_mul(3)
        .ok_or_else(|| "PSET coordinate count overflow".to_owned())?;
    if cur.remaining() < needed {
        return Err(format!(
            "PSET declares {count} points ({needed} reals) but only {} tokens remain",
            cur.remaining()
        ));
    }
    let mut points = Vec::new();
    for _ in 0..count {
        points.push(cur.next_point3("PSET point")?);
    }
    Ok(VdaEntity::Pset(points))
}

fn parse_mdi(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let count = cur.next_usize("MDI point count")?;
    if count == 0 || count > MAX_POINT_SET_LEN {
        return Err(format!(
            "MDI point count {count} outside 1..={MAX_POINT_SET_LEN}"
        ));
    }
    let needed = count
        .checked_mul(6)
        .ok_or_else(|| "MDI coordinate count overflow".to_owned())?;
    if cur.remaining() < needed {
        return Err(format!(
            "MDI declares {count} point-vectors ({needed} reals) but only {} tokens remain",
            cur.remaining()
        ));
    }
    let mut items = Vec::new();
    for _ in 0..count {
        let pos = cur.next_point3("MDI position")?;
        let vec = cur.next_point3("MDI normal")?;
        items.push((pos, vec));
    }
    Ok(VdaEntity::Mdi(items))
}

fn parse_circle(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let center = cur.next_point3("CIRCLE center")?;
    let radius = cur.next_f64("CIRCLE radius")?;
    let u_dir = cur.next_point3("CIRCLE u-direction")?;
    let v_dir = cur.next_point3("CIRCLE v-direction")?;
    let (start_deg, end_deg) = if cur.remaining() >= 2 {
        (
            cur.next_f64("CIRCLE start angle")?,
            cur.next_f64("CIRCLE end angle")?,
        )
    } else {
        (0.0, 360.0)
    };
    Ok(VdaEntity::Circle {
        center,
        radius,
        u_dir,
        v_dir,
        start_deg,
        end_deg,
    })
}

fn parse_curve(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let seg_count = cur.next_usize("CURVE segment count")?;
    if seg_count == 0 || seg_count > MAX_CURVE_SEGMENTS {
        return Err(format!(
            "CURVE segment count {seg_count} outside 1..={MAX_CURVE_SEGMENTS}"
        ));
    }
    let knot_count = seg_count
        .checked_add(1)
        .ok_or_else(|| "CURVE knot count overflow".to_owned())?;
    let knots = cur.next_vec_f64(knot_count, "CURVE breakpoints")?;
    let mut segments = Vec::new();
    for _ in 0..seg_count {
        let order = cur.next_usize("CURVE segment order")?;
        if order == 0 || order > MAX_POLY_ORDER {
            return Err(format!(
                "CURVE segment order {order} outside 1..={MAX_POLY_ORDER}"
            ));
        }
        let x = cur.next_vec_f64(order, "CURVE X coefficients")?;
        let y = cur.next_vec_f64(order, "CURVE Y coefficients")?;
        let z = cur.next_vec_f64(order, "CURVE Z coefficients")?;
        segments.push(PolyCurveSegment { order, x, y, z });
    }
    Ok(VdaEntity::Curve { knots, segments })
}

fn parse_surf(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let nu = cur.next_usize("SURF u-patch count")?;
    let nv = cur.next_usize("SURF v-patch count")?;
    let total_patches = nu
        .checked_mul(nv)
        .ok_or_else(|| "SURF patch count overflow".to_owned())?;
    if total_patches == 0 || total_patches > MAX_SURF_PATCHES {
        return Err(format!(
            "SURF patch count {nu}x{nv} outside 1..={MAX_SURF_PATCHES}"
        ));
    }
    let u_knots = cur.next_vec_f64(
        nu.checked_add(1)
            .ok_or_else(|| "SURF u-knot count overflow".to_owned())?,
        "SURF u-breakpoints",
    )?;
    let v_knots = cur.next_vec_f64(
        nv.checked_add(1)
            .ok_or_else(|| "SURF v-knot count overflow".to_owned())?,
        "SURF v-breakpoints",
    )?;
    let mut patches = Vec::new();
    for _ in 0..total_patches {
        let u_order = cur.next_usize("SURF patch u-order")?;
        let v_order = cur.next_usize("SURF patch v-order")?;
        if u_order == 0 || u_order > MAX_POLY_ORDER || v_order == 0 || v_order > MAX_POLY_ORDER {
            return Err(format!(
                "SURF patch order ({u_order}, {v_order}) outside 1..={MAX_POLY_ORDER}"
            ));
        }
        let coeff_count = u_order
            .checked_mul(v_order)
            .ok_or_else(|| "SURF coefficient count overflow".to_owned())?;
        let x = cur.next_vec_f64(coeff_count, "SURF X coefficients")?;
        let y = cur.next_vec_f64(coeff_count, "SURF Y coefficients")?;
        let z = cur.next_vec_f64(coeff_count, "SURF Z coefficients")?;
        patches.push(PolySurfPatch {
            u_order,
            v_order,
            x,
            y,
            z,
        });
    }
    Ok(VdaEntity::Surf {
        u_knots,
        v_knots,
        nu,
        nv,
        patches,
    })
}

fn parse_cons(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let surf_name = cur.next_str("CONS surface name")?.to_owned();
    if !is_vda_ident(&surf_name) {
        return Err(format!("invalid CONS surface identifier '{surf_name}'"));
    }

    // Form A (DIN 66301-2 full): surf, curve, s1, s2, n, t0..tn, segments...
    // Form B (compact):          surf, n, t0..tn, segments...
    let partner = if let Some(next) = cur.peek() {
        if is_vda_ident(next) {
            let curve_name = cur.next_str("CONS 3D curve name")?.to_owned();
            let s1 = cur.next_f64("CONS 3D curve start parameter")?;
            let s2 = cur.next_f64("CONS 3D curve end parameter")?;
            Some(ConsCurvePartner { curve_name, s1, s2 })
        } else {
            None
        }
    } else {
        return Err("CONS missing segment count".to_owned());
    };

    let seg_count = cur.next_usize("CONS segment count")?;
    if seg_count == 0 || seg_count > MAX_CURVE_SEGMENTS {
        return Err(format!(
            "CONS segment count {seg_count} outside 1..={MAX_CURVE_SEGMENTS}"
        ));
    }
    let knot_count = seg_count
        .checked_add(1)
        .ok_or_else(|| "CONS knot count overflow".to_owned())?;
    let knots = cur.next_vec_f64(knot_count, "CONS breakpoints")?;
    let mut segments = Vec::new();
    for _ in 0..seg_count {
        let order = cur.next_usize("CONS segment order")?;
        if order == 0 || order > MAX_POLY_ORDER {
            return Err(format!(
                "CONS segment order {order} outside 1..={MAX_POLY_ORDER}"
            ));
        }
        let u = cur.next_vec_f64(order, "CONS U coefficients")?;
        let v = cur.next_vec_f64(order, "CONS V coefficients")?;
        segments.push(PolyConsSegment { order, u, v });
    }

    Ok(VdaEntity::Cons {
        surf_name,
        partner,
        knots,
        segments,
    })
}

fn parse_face(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let surf_name = cur.next_str("FACE surface name")?.to_owned();
    if !is_vda_ident(&surf_name) {
        return Err(format!("invalid FACE surface identifier '{surf_name}'"));
    }
    let loop_count = cur.next_usize("FACE loop count")?;
    if loop_count > MAX_FACE_LOOPS {
        return Err(format!(
            "FACE loop count {loop_count} exceeds {MAX_FACE_LOOPS}"
        ));
    }
    let mut loops = Vec::new();
    for _ in 0..loop_count {
        let edge_count = cur.next_usize("FACE loop curve count")?;
        if edge_count == 0 || edge_count > MAX_LOOP_CURVES {
            return Err(format!(
                "FACE loop curve count {edge_count} outside 1..={MAX_LOOP_CURVES}"
            ));
        }
        let mut edges = Vec::new();
        for _ in 0..edge_count {
            let cons_name = cur.next_str("FACE CONS name")?.to_owned();
            let t_start = cur.next_f64("FACE CONS start parameter")?;
            let t_end = cur.next_f64("FACE CONS end parameter")?;
            edges.push(FaceLoopSegment {
                cons_name,
                t_start,
                t_end,
            });
        }
        loops.push(edges);
    }
    Ok(VdaEntity::Face { surf_name, loops })
}

fn parse_top(tokens: &[&str]) -> VdaEntity {
    let refs = tokens
        .iter()
        .copied()
        .filter(|tok| is_vda_ident(tok))
        .take(MAX_GROUP_MEMBERS)
        .map(str::to_owned)
        .collect();
    let pair = parse_top_pair(tokens).ok();
    VdaEntity::Top { pair, refs }
}

fn parse_top_pair(tokens: &[&str]) -> Result<TopPair, String> {
    if tokens.len() != 8 && tokens.len() != 9 {
        return Err(format!(
            "TOP expects 8 or 9 parameters, found {}",
            tokens.len()
        ));
    }
    let mut cur = Cursor::new(tokens);
    let face1 = cur.next_str("TOP face1")?.to_owned();
    let cons1 = cur.next_str("TOP cons1")?.to_owned();
    let t1_start = cur.next_f64("TOP t1_start")?;
    let t1_end = cur.next_f64("TOP t1_end")?;
    let face2 = cur.next_str("TOP face2")?.to_owned();
    let cons2 = cur.next_str("TOP cons2")?.to_owned();
    let t2_start = cur.next_f64("TOP t2_start")?;
    let t2_end = cur.next_f64("TOP t2_end")?;
    if !is_vda_ident(&face1)
        || !is_vda_ident(&cons1)
        || !is_vda_ident(&face2)
        || !is_vda_ident(&cons2)
    {
        return Err("TOP contains invalid entity identifier".to_owned());
    }
    let tol = if tokens.len() == 9 {
        let t = cur.next_f64("TOP tolerance")?;
        if t < 0.0 {
            return Err("TOP tolerance must be non-negative".to_owned());
        }
        Some(t)
    } else {
        None
    };
    Ok(TopPair {
        face1,
        cons1,
        t1_start,
        t1_end,
        face2,
        cons2,
        t2_start,
        t2_end,
        tol,
    })
}

fn parse_member_list(tokens: &[&str], is_set: bool) -> Result<VdaEntity, String> {
    if tokens.len() > MAX_GROUP_MEMBERS {
        return Err(format!(
            "member list length {} exceeds {MAX_GROUP_MEMBERS}",
            tokens.len()
        ));
    }
    let members: Vec<String> = tokens
        .iter()
        .copied()
        .filter(|tok| is_vda_ident(tok))
        .map(str::to_owned)
        .collect();
    if is_set {
        Ok(VdaEntity::Set { members })
    } else {
        Ok(VdaEntity::Group { members })
    }
}

fn parse_tmat(tokens: &[&str]) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    if tokens.len() != 12 && tokens.len() != 16 {
        return Err(format!(
            "TMAT expects 12 (3x4) or 16 (4x4) reals, found {}",
            tokens.len()
        ));
    }
    let vals = cur.next_vec_f64(tokens.len(), "TMAT matrix entries")?;
    let (rows, tail) = match vals.as_slice() {
        [r00, r01, r02, r03, r10, r11, r12, r13, r20, r21, r22, r23, tail @ ..] => (
            [
                [*r00, *r01, *r02, *r03],
                [*r10, *r11, *r12, *r13],
                [*r20, *r21, *r22, *r23],
            ],
            tail,
        ),
        _ => {
            return Err(format!(
                "TMAT expects 12 (3x4) or 16 (4x4) reals, found {}",
                vals.len()
            ));
        }
    };
    if let [b0, b1, b2, b3] = tail {
        let bottom_ok = b0.abs() <= EPS_MATRIX_BOTTOM_ROW
            && b1.abs() <= EPS_MATRIX_BOTTOM_ROW
            && b2.abs() <= EPS_MATRIX_BOTTOM_ROW
            && (*b3 - 1.0).abs() <= EPS_MATRIX_BOTTOM_ROW;
        if !bottom_ok {
            return Err("TMAT 4x4 matrix is projective (bottom row != [0, 0, 0, 1])".to_owned());
        }
    }
    Ok(VdaEntity::Tmat { rows })
}

fn parse_tlist(tokens: &[&str]) -> Result<VdaEntity, String> {
    if tokens.is_empty() || tokens.len() > MAX_GROUP_MEMBERS {
        return Err(format!(
            "TLIST length {} outside 1..={MAX_GROUP_MEMBERS}",
            tokens.len()
        ));
    }
    let tmats: Vec<String> = tokens
        .iter()
        .copied()
        .filter(|tok| is_vda_ident(tok))
        .map(str::to_owned)
        .collect();
    if tmats.is_empty() {
        return Err("TLIST contains no valid TMAT identifiers".to_owned());
    }
    Ok(VdaEntity::Tlist { tmats })
}

fn parse_trans(tokens: &[&str], is_copy: bool) -> Result<VdaEntity, String> {
    let mut cur = Cursor::new(tokens);
    let first = cur.next_str("TRANS/COPY first operand")?.to_owned();
    let second = cur.next_str("TRANS/COPY second operand")?.to_owned();
    if !is_vda_ident(&first) || !is_vda_ident(&second) {
        return Err("TRANS/COPY requires two entity identifiers".to_owned());
    }
    Ok(VdaEntity::Trans {
        first,
        second,
        is_copy,
    })
}

fn extract_header_meta(lines: &[String], meta: &mut VdaHeaderMeta, losses: &mut Vec<LossNote>) {
    let mut stripped_ctrl = false;
    for raw in lines {
        let mut clean = String::new();
        for ch in raw.chars() {
            if ch.is_control() && ch != '\t' {
                stripped_ctrl = true;
            } else {
                clean.push(ch);
            }
        }
        let line = clean.trim();
        if line.is_empty() {
            continue;
        }
        let upper = line.to_ascii_uppercase();

        if meta.declared_version.is_none() {
            if upper.contains("VDA-FS 2.0")
                || upper.contains("VDAFS 2.0")
                || upper.contains("VDA 2.0")
                || upper.contains("VDA-FS V2")
                || upper.contains("VERS=2.0")
                || upper.contains("VERSION=2.0")
                || upper.contains("VERSION 2.0")
            {
                meta.declared_version = Some(VdaDialect::V2);
                meta.declared_version_text = Some("2.0".to_owned());
            } else if upper.contains("VDA-FS 1.0")
                || upper.contains("VDAFS 1.0")
                || upper.contains("VDA 1.0")
                || upper.contains("VDA-FS V1")
                || upper.contains("VERS=1.0")
                || upper.contains("VERSION=1.0")
                || upper.contains("VERSION 1.0")
            {
                meta.declared_version = Some(VdaDialect::V1);
                meta.declared_version_text = Some("1.0".to_owned());
            }
        }

        if let Some((key, val)) = split_header_kv(line) {
            let key_u = key.to_ascii_uppercase();
            if val.is_empty() {
                continue;
            }
            match key_u.as_str() {
                "AUTHOR" | "AUTOR" | "USER" | "CREATOR" => {
                    if meta.author.is_none() {
                        meta.author = Some(val.to_owned());
                    }
                }
                "SENDER" | "ABSENDER" | "COMPANY" | "FIRMA" => {
                    if meta.sender.is_none() {
                        meta.sender = Some(val.to_owned());
                    }
                }
                "SYSTEM" | "CAD-SYSTEM" | "SENDING SYSTEM" | "PRODUCER" => {
                    if meta.system.is_none() {
                        meta.system = Some(val.to_owned());
                    }
                }
                "DATE" | "DATUM" => {
                    if meta.date.is_none() {
                        meta.date = Some(val.to_owned());
                    }
                }
                "PROJECT" | "PROJEKT" => {
                    if meta.project.is_none() {
                        meta.project = Some(val.to_owned());
                    }
                }
                "PART" | "TEIL" | "FILE" | "DATEI" => {
                    if meta.part.is_none() {
                        meta.part = Some(val.to_owned());
                    }
                }
                "UNIT" | "UNITS" | "EINHEIT" => {
                    if meta.unit.is_none() {
                        meta.unit = parse_length_unit(val);
                    }
                }
                "TOL" | "TOLERANCE" | "TOLERANZ" | "EPS" | "RESOLUTION" => {
                    if meta.tolerance.is_none() {
                        let first = val.split_whitespace().next().unwrap_or("");
                        if let Ok(t) = parse_f64(first) {
                            if t > 0.0 {
                                meta.tolerance = Some(t);
                            }
                        }
                    }
                }
                "VERSION" | "VERS" | "FORMAT" if meta.declared_version.is_none() => {
                    let vu = val.to_ascii_uppercase();
                    if vu.contains("2.0") || vu == "2" {
                        meta.declared_version = Some(VdaDialect::V2);
                        meta.declared_version_text = Some("2.0".to_owned());
                    } else if vu.contains("1.0") || vu == "1" {
                        meta.declared_version = Some(VdaDialect::V1);
                        meta.declared_version_text = Some("1.0".to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    if stripped_ctrl {
        losses.push(
            VdaLossCode::HeaderUnreadable
                .note("VDA-FS HEADER contained control characters that were omitted"),
        );
    }
}

fn split_header_kv(line: &str) -> Option<(&str, &str)> {
    let (sep_idx, sep_len) = match (line.find('='), line.find(':')) {
        (Some(a), Some(b)) => {
            if a <= b {
                (a, 1)
            } else {
                (b, 1)
            }
        }
        (Some(a), None) => (a, 1),
        (None, Some(b)) => (b, 1),
        (None, None) => return None,
    };
    let key = line.get(..sep_idx)?.trim();
    let val_start = sep_idx.checked_add(sep_len)?;
    let val = line.get(val_start..)?.trim();
    if key.is_empty() || key.len() > 24 {
        return None;
    }
    Some((key, val))
}

fn parse_length_unit(raw: &str) -> Option<VdaLengthUnit> {
    let tok = raw
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    match tok.as_str() {
        "MM" | "MILLIMETER" | "MILLIMETERS" | "MILLIMETRE" | "MILLIMETRES" => {
            Some(VdaLengthUnit::Millimeter)
        }
        "CM" | "CENTIMETER" | "CENTIMETERS" => Some(VdaLengthUnit::Centimeter),
        "M" | "METER" | "METERS" | "METRE" | "METRES" => Some(VdaLengthUnit::Meter),
        "IN" | "INCH" | "INCHES" => Some(VdaLengthUnit::Inch),
        _ => None,
    }
}
