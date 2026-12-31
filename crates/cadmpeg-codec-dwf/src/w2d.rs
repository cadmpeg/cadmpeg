// SPDX-License-Identifier: Apache-2.0
//! Bounded Whip! `W2D` and legacy `(DWF V00.xx)` ASCII/ZLIB 2D vector opcode
//! parser producing neutral [`PlanarSheet`] geometry in CAD XY millimeters.
//!
//! Unsupported extended/binary opcodes and truncated/oversized `(ZLIB ...)`
//! payloads set `has_unsupported` so `dwf/w2d.decode-pending` fires honestly.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::portable::Portable;

use crate::planar::{
    unit_to_mm, Affine2, PlanarCurve2, PlanarLayer2, PlanarLoop2, PlanarSheet, PlanarText2, Rgba,
    StrokeStyle, MIN_CURVE_EXTENT,
};

// resource-cap: MAX_W2D_OPCODES = 4
const MAX_W2D_OPCODES: usize = 65_536;

// resource-cap: MAX_W2D_WORK = 4
const MAX_W2D_WORK: usize = 250_000;

// resource-cap: MAX_W2D_PAREN_DEPTH = 4
const MAX_W2D_PAREN_DEPTH: usize = 32;

// resource-cap: MAX_W2D_ZLIB_DEPTH = 4
const MAX_W2D_ZLIB_DEPTH: usize = 2;

// resource-cap: MAX_W2D_ZLIB_BYTES = 2
const MAX_W2D_ZLIB_BYTES: usize = 16 * 1024 * 1024;

// resource-cap: MAX_W2D_POINTS_PER_POLY = 2
const MAX_W2D_POINTS_PER_POLY: usize = 16_384;

const DWF_HEADER_LEN: usize = 12;

/// Outcome of decoding a single legacy DWF or embedded `.w2d` stream.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct W2dDecodeOutput {
    pub(crate) sheet: PlanarSheet,
    pub(crate) has_unsupported: bool,
    pub(crate) unsupported_reason: Option<String>,
    pub(crate) saw_zlib: bool,
    pub(crate) opcode_count: u64,
    pub(crate) units_label: Option<String>,
}

impl W2dDecodeOutput {
    fn note_unsupported(&mut self, reason: impl Into<String>) {
        self.has_unsupported = true;
        if self.unsupported_reason.is_none() {
            self.unsupported_reason = Some(reason.into());
        }
    }
}

struct W2dState {
    default_scale_mm: f64,
    transform: Affine2,
    style: StrokeStyle,
    layers: Vec<PlanarLayer2>,
    layer_by_id: BTreeMap<String, usize>,
    active_layer: usize,
    output: W2dDecodeOutput,
    budget: WorkBudget,
    stopped: bool,
}

impl W2dState {
    fn new(name: Option<String>, default_scale_mm: f64) -> Self {
        let mut output = W2dDecodeOutput::default();
        output.sheet.name = name;
        Self {
            default_scale_mm: if default_scale_mm.is_finite() && default_scale_mm > 0.0 {
                default_scale_mm
            } else {
                1.0
            },
            transform: Affine2::uniform_scale(
                if default_scale_mm.is_finite() && default_scale_mm > 0.0 {
                    default_scale_mm
                } else {
                    1.0
                },
            ),
            style: StrokeStyle::default(),
            layers: vec![PlanarLayer2::default()],
            layer_by_id: BTreeMap::new(),
            active_layer: 0,
            output,
            budget: WorkBudget::new(MAX_W2D_WORK),
            stopped: false,
        }
    }

    fn current_layer_mut(&mut self) -> &mut PlanarLayer2 {
        if self.active_layer >= self.layers.len() {
            self.active_layer = 0;
        }
        &mut self.layers[self.active_layer]
    }

    fn select_layer(&mut self, id: &str, name: Option<String>) {
        if let Some(&idx) = self.layer_by_id.get(id) {
            self.active_layer = idx;
            if let Some(new_name) = name {
                if self.layers[idx].name.is_none() {
                    self.layers[idx].name = Some(new_name);
                }
            }
            return;
        }
        let idx = self.layers.len();
        self.layers.push(PlanarLayer2 {
            name: name.or_else(|| Some(id.to_owned())),
            is_explicit: true,
            ..PlanarLayer2::default()
        });
        self.layer_by_id.insert(id.to_owned(), idx);
        self.active_layer = idx;
    }

    fn finish(mut self) -> W2dDecodeOutput {
        self.output.sheet.layers = self.layers;
        self.output
    }
}

/// Decodes a legacy `(DWF V00.xx)` or embedded `(W2D Vxx.xx)` vector stream
/// into canonical CAD XY millimeters.
pub(crate) fn decode_w2d_stream(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    sheet_name: Option<String>,
    fallback_units: Option<&str>,
) -> Result<W2dDecodeOutput, CodecError> {
    let default_scale_mm = fallback_units.and_then(unit_to_mm).unwrap_or(1.0);
    let mut state = W2dState::new(sheet_name, default_scale_mm);

    let start_offset = if bytes.len() >= DWF_HEADER_LEN
        && (bytes.starts_with(b"(DWF V") || bytes.starts_with(b"(W2D V"))
        && bytes[8] == b'.'
        && bytes[11] == b')'
    {
        DWF_HEADER_LEN
    } else {
        state
            .output
            .note_unsupported("W2D stream is missing a valid 12-byte version header");
        return Ok(state.finish());
    };

    parse_w2d_bytes(ctx, &bytes[start_offset..], 0, &mut state)?;
    Ok(state.finish())
}

fn parse_w2d_bytes(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    depth: usize,
    state: &mut W2dState,
) -> Result<(), CodecError> {
    if depth > MAX_W2D_ZLIB_DEPTH {
        state
            .output
            .note_unsupported("W2D `(ZLIB ...)` nesting exceeded MAX_W2D_ZLIB_DEPTH");
        return Ok(());
    }

    let mut pos: usize = 0;
    let limit = bytes.len();

    for _ in 0..MAX_W2D_OPCODES {
        if !state.budget.charge() {
            state
                .output
                .note_unsupported("W2D decode work budget exceeded");
            return Ok(());
        }
        while pos < limit && bytes[pos].is_ascii_whitespace() {
            let Some(next) = pos.checked_add(1) else {
                return Ok(());
            };
            pos = next;
        }
        if pos >= limit {
            return Ok(());
        }

        let lead = bytes[pos];
        if lead != b'(' {
            if lead == b'{' {
                state
                    .output
                    .note_unsupported("extended binary Whip! `{...}` opcode is not decoded");
            } else {
                state
                    .output
                    .note_unsupported(format!("binary Whip! opcode 0x{lead:02x} is not decoded"));
            }
            return Ok(());
        }

        // Handle `(ZLIB ...)` / `(LZ ...)` directly before paren scanning
        // because raw compressed bytes can contain literal `)` bytes.
        if let Some(after_tag) = match_zlib_opcode_start(bytes, pos) {
            state.output.saw_zlib = true;
            state.output.opcode_count = state
                .output
                .opcode_count
                .checked_add(1)
                .unwrap_or(state.output.opcode_count);
            if !decode_zlib_payload(ctx, &bytes[after_tag..], depth, state)? {
                return Ok(());
            }
            return Ok(());
        }

        let Some((next_pos, content)) = read_parenthesized_opcode(bytes, pos, limit) else {
            state
                .output
                .note_unsupported("unterminated parenthesized W2D opcode");
            return Ok(());
        };
        pos = next_pos;
        state.output.opcode_count = state
            .output
            .opcode_count
            .checked_add(1)
            .unwrap_or(state.output.opcode_count);

        handle_ascii_opcode(content, state);
        if state.stopped {
            return Ok(());
        }
    }

    state
        .output
        .note_unsupported("W2D opcode count exceeded MAX_W2D_OPCODES");
    Ok(())
}

fn match_zlib_opcode_start(bytes: &[u8], start: usize) -> Option<usize> {
    let rest = bytes.get(start..)?;
    let inner = rest.strip_prefix(b"(")?;
    let (tag_len, after_tag) = if inner.len() >= 4 && inner[..4].eq_ignore_ascii_case(b"ZLIB") {
        (4_usize, &inner[4..])
    } else if inner.len() >= 2 && inner[..2].eq_ignore_ascii_case(b"LZ") {
        (2_usize, &inner[2..])
    } else {
        return None;
    };
    let next = after_tag.first().copied()?;
    if next.is_ascii_whitespace() || next == 0x78 {
        start.checked_add(1)?.checked_add(tag_len)
    } else {
        None
    }
}

fn decode_zlib_payload(
    ctx: &DecodeContext<'_>,
    after_tag: &[u8],
    depth: usize,
    state: &mut W2dState,
) -> Result<bool, CodecError> {
    let mut pos: usize = 0;
    while pos < after_tag.len() && after_tag[pos].is_ascii_whitespace() {
        let Some(next) = pos.checked_add(1) else {
            return Ok(false);
        };
        pos = next;
    }

    let mut slice = after_tag.get(pos..).unwrap_or(&[]);
    // Optional explicit byte count before raw zlib stream: `(ZLIB <len> <bytes>)`.
    if slice.first().is_some_and(u8::is_ascii_digit) {
        let digits_len = slice.iter().take_while(|b| b.is_ascii_digit()).count();
        if let Ok(len_str) = std::str::from_utf8(&slice[..digits_len]) {
            if let Ok(declared_len) = len_str.parse::<usize>() {
                let mut data_start = digits_len;
                while data_start < slice.len() && slice[data_start].is_ascii_whitespace() {
                    let Some(next) = data_start.checked_add(1) else {
                        return Ok(false);
                    };
                    data_start = next;
                }
                let Some(end) = data_start.checked_add(declared_len) else {
                    state.output.note_unsupported("W2D ZLIB length overflow");
                    return Ok(false);
                };
                if end > slice.len() {
                    state.output.note_unsupported("truncated W2D ZLIB payload");
                    return Ok(false);
                }
                slice = &slice[data_start..end];
            }
        }
    }

    if slice.is_empty() {
        state.output.note_unsupported("empty W2D ZLIB payload");
        return Ok(false);
    }

    let Some(inflated) = ctx.inflate_probe(View::over_retained(slice), MAX_W2D_ZLIB_BYTES, true)?
    else {
        state
            .output
            .note_unsupported("corrupt or unreadable W2D ZLIB payload");
        return Ok(false);
    };
    if inflated.len() >= MAX_W2D_ZLIB_BYTES {
        state
            .output
            .note_unsupported("W2D ZLIB payload exceeded MAX_W2D_ZLIB_BYTES");
        return Ok(false);
    }
    if inflated.is_empty() {
        state
            .output
            .note_unsupported("W2D ZLIB payload inflated to empty stream");
        return Ok(false);
    }

    parse_w2d_bytes(
        ctx,
        &inflated,
        depth.checked_add(1).unwrap_or(MAX_W2D_ZLIB_DEPTH),
        state,
    )?;
    Ok(true)
}

fn read_parenthesized_opcode(bytes: &[u8], start: usize, limit: usize) -> Option<(usize, &[u8])> {
    if start >= limit || bytes[start] != b'(' {
        return None;
    }
    let inner_start = start.checked_add(1)?;
    let mut pos = inner_start;
    let mut depth: usize = 1;
    let mut quote: Option<u8> = None;
    let mut escaped = false;

    while pos < limit {
        let byte = bytes[pos];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == q {
                quote = None;
            }
        } else {
            match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'(' => {
                    depth = depth.checked_add(1)?;
                    if depth > MAX_W2D_PAREN_DEPTH {
                        return None;
                    }
                }
                b')' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        let inner = bytes.get(inner_start..pos)?;
                        return Some((pos.checked_add(1)?, inner));
                    }
                }
                _ => {}
            }
        }
        pos = pos.checked_add(1)?;
    }
    None
}

fn handle_ascii_opcode(content: &[u8], state: &mut W2dState) {
    let Ok(text) = std::str::from_utf8(content) else {
        state
            .output
            .note_unsupported("non-UTF-8 W2D opcode payload");
        return;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let split_at = trimmed
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '\'' || ch == '"' || ch == '(')
        .unwrap_or(trimmed.len());
    let name = &trimmed[..split_at];
    let rest = trimmed[split_at..].trim();

    match name.to_ascii_lowercase().as_str() {
        "units" => parse_units_opcode(rest, state),
        "color" => parse_color_opcode(rest, state),
        "lineweight" => parse_line_weight_opcode(rest, state),
        "layer" => parse_layer_opcode(rest, state),
        "line" => parse_line_opcode(rest, state),
        "polyline" => parse_poly_opcode(rest, false, state),
        "polygon" => parse_poly_opcode(rest, true, state),
        "circle" => parse_circle_opcode(rest, state),
        "ellipse" => parse_ellipse_opcode(rest, state),
        "text" => parse_text_opcode(rest, state),
        "endofdwf" | "endofw2d" => state.stopped = true,
        "author"
        | "title"
        | "subject"
        | "description"
        | "creator"
        | "created"
        | "modified"
        | "sourcefilename"
        | "keywords"
        | "copyright"
        | "comments"
        | "sourcecreationtime"
        | "sourcemodificationtime"
        | "creationtime"
        | "modificationtime"
        | "url"
        | "viewport"
        | "view"
        | "namedview"
        | "plotinfo"
        | "plotoptimized"
        | "background"
        | "visibility"
        | "transparency"
        | "linecap"
        | "linejoin"
        | "linestyle"
        | "linepattern"
        | "fill"
        | "dwf_version"
        | "w2d_version"
        | "definefont"
        | "font"
        | "pen" => {}
        other => {
            state
                .output
                .note_unsupported(format!("unsupported Whip! ASCII opcode `({other} ...)`"));
        }
    }
}

fn parse_units_opcode(rest: &str, state: &mut W2dState) {
    if rest.is_empty() {
        state.output.note_unsupported("empty `(Units ...)` opcode");
        return;
    }

    let (scale_mm, after_scale) = if rest.starts_with('\'') || rest.starts_with('"') {
        let Some((label, tail)) = parse_quoted_string_and_rest(rest) else {
            state
                .output
                .note_unsupported("malformed quoted unit in `(Units ...)`");
            return;
        };
        let Some(scale) = unit_to_mm(&label) else {
            state
                .output
                .note_unsupported(format!("unrecognized unit `{label}` in `(Units ...)`"));
            return;
        };
        state.output.units_label = Some(label);
        (scale, tail)
    } else {
        let split = rest
            .find(|ch: char| ch.is_ascii_whitespace() || ch == '(')
            .unwrap_or(rest.len());
        let token = &rest[..split];
        let tail = rest[split..].trim();
        if let Some(scale) = unit_to_mm(token) {
            state.output.units_label = Some(token.to_owned());
            (scale, tail)
        } else if let Ok(numeric) = token.parse::<f64>() {
            if numeric.is_finite() && numeric > 0.0 {
                state.output.units_label = Some(token.to_owned());
                (numeric, tail)
            } else {
                state
                    .output
                    .note_unsupported("invalid numeric scale in `(Units ...)`");
                return;
            }
        } else {
            state
                .output
                .note_unsupported(format!("unrecognized `(Units {token} ...)`"));
            return;
        }
    };

    let matrix = if after_scale.starts_with('(') {
        let Some(m) = parse_units_matrix_4x4(after_scale) else {
            state
                .output
                .note_unsupported("malformed 4x4 matrix in `(Units ...)`");
            return;
        };
        m
    } else {
        Affine2::identity()
    };

    state.transform = Affine2::uniform_scale(scale_mm).mul(matrix);
}

fn parse_units_matrix_4x4(text: &str) -> Option<Affine2> {
    let inner = text.trim().strip_prefix('(')?.strip_suffix(')')?;
    let nums: Vec<f64> = inner
        .split(|ch: char| ch.is_ascii_whitespace() || ch == '(' || ch == ')' || ch == ',')
        .filter(|tok| !tok.is_empty())
        .map(|tok| tok.parse::<f64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() != 16 {
        return None;
    }
    // WHIP! 4x4 matrix uses row-vector convention: `[x y z 1] * M`.
    // Extract 2D linear part and translation `(m[12], m[13])`.
    let aff = Affine2::new(nums[0], nums[1], nums[4], nums[5], nums[12], nums[13]);
    aff.is_finite().then_some(aff)
}

fn parse_color_opcode(rest: &str, state: &mut W2dState) {
    let tokens: Vec<&str> = rest
        .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.len() != 3 && tokens.len() != 4 {
        state
            .output
            .note_unsupported("unsupported `(Color ...)` argument count");
        return;
    }
    let (Some(r), Some(g), Some(b)) = (
        tokens[0].parse::<u8>().ok(),
        tokens[1].parse::<u8>().ok(),
        tokens[2].parse::<u8>().ok(),
    ) else {
        state
            .output
            .note_unsupported("non-byte RGB value in `(Color ...)`");
        return;
    };
    let a = if tokens.len() == 4 {
        match tokens[3].parse::<u8>() {
            Ok(v) => v,
            Err(_) => {
                state
                    .output
                    .note_unsupported("non-byte alpha value in `(Color ...)`");
                return;
            }
        }
    } else {
        255
    };
    state.style.color = Some(Rgba::with_alpha(r, g, b, a));
}

fn parse_line_weight_opcode(rest: &str, state: &mut W2dState) {
    let token = rest.split_whitespace().next().unwrap_or("");
    let Ok(raw) = token.parse::<f64>() else {
        state
            .output
            .note_unsupported("invalid numeric value in `(LineWeight ...)`");
        return;
    };
    if !raw.is_finite() || raw < 0.0 {
        state
            .output
            .note_unsupported("negative or non-finite `(LineWeight ...)`");
        return;
    }
    let scale = state.transform.a.portable_hypot(state.transform.b);
    let weight_mm = raw
        * if scale > 0.0 {
            scale
        } else {
            state.default_scale_mm
        };
    state.style.line_weight_mm = Some(weight_mm);
}

fn parse_layer_opcode(rest: &str, state: &mut W2dState) {
    if rest.is_empty() {
        state.output.note_unsupported("empty `(Layer ...)` opcode");
        return;
    }
    if rest.starts_with('"') || rest.starts_with('\'') {
        if let Some((name, _)) = parse_quoted_string_and_rest(rest) {
            state.select_layer(&name, Some(name.clone()));
            return;
        }
        state
            .output
            .note_unsupported("malformed quoted `(Layer ...)` name");
        return;
    }
    let split = rest
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let id = &rest[..split];
    let tail = rest[split..].trim();
    let name = if tail.is_empty() {
        None
    } else if tail.starts_with('"') || tail.starts_with('\'') {
        parse_quoted_string_and_rest(tail).map(|(n, _)| n)
    } else {
        Some(tail.to_owned())
    };
    state.select_layer(id, name);
}

fn parse_line_opcode(rest: &str, state: &mut W2dState) {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.len() != 2 {
        state
            .output
            .note_unsupported("`(Line ...)` requires two coordinate pairs");
        return;
    }
    let (Some(p0), Some(p1)) = (parse_point_pair(tokens[0]), parse_point_pair(tokens[1])) else {
        state
            .output
            .note_unsupported("malformed coordinates in `(Line ...)`");
        return;
    };
    let (Some(start), Some(end)) = (
        state.transform.apply_point(p0),
        state.transform.apply_point(p1),
    ) else {
        state
            .output
            .note_unsupported("non-finite transformed `(Line ...)`");
        return;
    };
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    if dx.portable_hypot(dy) <= MIN_CURVE_EXTENT {
        return;
    }
    let style = state.style;
    state
        .current_layer_mut()
        .push_curve(PlanarCurve2::Line { start, end }, style);
}

fn parse_poly_opcode(rest: &str, close: bool, state: &mut W2dState) {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.is_empty() {
        state
            .output
            .note_unsupported("empty polyline/polygon opcode");
        return;
    }

    let (expected_count, point_tokens) = if tokens[0].contains(',') {
        if tokens.len() > MAX_W2D_POINTS_PER_POLY {
            state
                .output
                .note_unsupported("polyline/polygon vertex count exceeded MAX_W2D_POINTS_PER_POLY");
            return;
        }
        (None, tokens.as_slice())
    } else {
        let Ok(count) = tokens[0].parse::<usize>() else {
            state
                .output
                .note_unsupported("invalid vertex count in polyline/polygon");
            return;
        };
        if count > MAX_W2D_POINTS_PER_POLY {
            state
                .output
                .note_unsupported("polyline/polygon vertex count exceeded MAX_W2D_POINTS_PER_POLY");
            return;
        }
        (Some(count), &tokens[1..])
    };

    if let Some(expected) = expected_count {
        if expected != point_tokens.len() {
            state
                .output
                .note_unsupported("polyline/polygon count does not match coordinate list");
            return;
        }
    }

    let mut pts = Vec::new();
    for tok in point_tokens {
        let Some(raw) = parse_point_pair(tok) else {
            state
                .output
                .note_unsupported("malformed coordinate pair in polyline/polygon");
            return;
        };
        let Some(mapped) = state.transform.apply_point(raw) else {
            state
                .output
                .note_unsupported("non-finite transformed polyline/polygon point");
            return;
        };
        pts.push(mapped);
    }

    if pts.len() < 2 {
        return;
    }

    let style = state.style;
    let layer = state.current_layer_mut();
    let mut indices = Vec::new();
    for pair in pts.windows(2) {
        let [start, end] = [pair[0], pair[1]];
        if (end[0] - start[0]).portable_hypot(end[1] - start[1]) > MIN_CURVE_EXTENT {
            indices.push(layer.push_curve(PlanarCurve2::Line { start, end }, style));
        }
    }
    if close && pts.len() >= 3 {
        if let (Some(&start), Some(&end)) = (pts.last(), pts.first()) {
            if (end[0] - start[0]).portable_hypot(end[1] - start[1]) > MIN_CURVE_EXTENT {
                indices.push(layer.push_curve(PlanarCurve2::Line { start, end }, style));
            }
        }
        if indices.len() >= 3 {
            layer.loops.push(PlanarLoop2 {
                curve_indices: indices,
            });
        }
    }
}

fn parse_circle_opcode(rest: &str, state: &mut W2dState) {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.len() < 2 {
        state
            .output
            .note_unsupported("`(Circle ...)` requires center and radius");
        return;
    }
    let Some(center) = parse_point_pair(tokens[0]) else {
        state
            .output
            .note_unsupported("malformed center in `(Circle ...)`");
        return;
    };

    let tail_nums: Vec<&str> = tokens[1..]
        .iter()
        .flat_map(|t| t.split(','))
        .filter(|s| !s.is_empty())
        .collect();
    if tail_nums.len() != 1 && tail_nums.len() != 3 {
        state
            .output
            .note_unsupported("unsupported `(Circle ...)` parameter count");
        return;
    }
    let Ok(radius) = tail_nums[0].parse::<f64>() else {
        state
            .output
            .note_unsupported("malformed radius in `(Circle ...)`");
        return;
    };
    let range = if tail_nums.len() == 3 {
        let (Some(start), Some(end)) = (
            parse_whip_angle(tail_nums[1]),
            parse_whip_angle(tail_nums[2]),
        ) else {
            state
                .output
                .note_unsupported("malformed arc angles in `(Circle ...)`");
            return;
        };
        Some([start, end])
    } else {
        None
    };

    let Some(curve) = state.transform.apply_arc(center, radius, range) else {
        return;
    };
    let style = state.style;
    state.current_layer_mut().push_curve(curve, style);
}

fn parse_ellipse_opcode(rest: &str, state: &mut W2dState) {
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.len() < 2 {
        state
            .output
            .note_unsupported("`(Ellipse ...)` requires center and radii");
        return;
    }
    let Some(center) = parse_point_pair(tokens[0]) else {
        state
            .output
            .note_unsupported("malformed center in `(Ellipse ...)`");
        return;
    };

    let tail_nums: Vec<&str> = tokens[1..]
        .iter()
        .flat_map(|t| t.split(','))
        .filter(|s| !s.is_empty())
        .collect();
    if tail_nums.len() != 2 && tail_nums.len() != 4 && tail_nums.len() != 5 {
        state
            .output
            .note_unsupported("unsupported `(Ellipse ...)` parameter count");
        return;
    }
    let (Ok(rx), Ok(ry)) = (tail_nums[0].parse::<f64>(), tail_nums[1].parse::<f64>()) else {
        state
            .output
            .note_unsupported("malformed radii in `(Ellipse ...)`");
        return;
    };
    let range = if tail_nums.len() >= 4 {
        let (Some(start), Some(end)) = (
            parse_whip_angle(tail_nums[2]),
            parse_whip_angle(tail_nums[3]),
        ) else {
            state
                .output
                .note_unsupported("malformed arc angles in `(Ellipse ...)`");
            return;
        };
        Some([start, end])
    } else {
        None
    };
    let tilt = if tail_nums.len() == 5 {
        let Some(angle) = parse_whip_angle(tail_nums[4]) else {
            state
                .output
                .note_unsupported("malformed tilt angle in `(Ellipse ...)`");
            return;
        };
        angle
    } else {
        0.0
    };

    let Some(curve) = state.transform.apply_ellipse(center, rx, ry, tilt, range) else {
        return;
    };
    let style = state.style;
    state.current_layer_mut().push_curve(curve, style);
}

fn parse_text_opcode(rest: &str, state: &mut W2dState) {
    let split = rest
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let Some(raw_anchor) = parse_point_pair(&rest[..split]) else {
        state
            .output
            .note_unsupported("malformed anchor in `(Text ...)`");
        return;
    };
    let tail = rest[split..].trim();
    let Some((content, _)) = parse_quoted_string_and_rest(tail) else {
        state
            .output
            .note_unsupported("malformed string in `(Text ...)`");
        return;
    };
    if content.trim().is_empty() {
        return;
    }
    let Some(anchor) = state.transform.apply_point(raw_anchor) else {
        return;
    };
    let style = state.style;
    state.current_layer_mut().texts.push(PlanarText2 {
        content,
        anchor,
        font: None,
        height_mm: None,
        angle_rad: None,
        style,
    });
}

fn parse_point_pair(token: &str) -> Option<[f64; 2]> {
    let (xs, ys) = token.split_once(',')?;
    let x = xs.trim().parse::<f64>().ok()?;
    let y = ys.trim().parse::<f64>().ok()?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

/// Parses a Whip! ASCII angle token: integer `0..=65536` values represent
/// `360 / 65536` degree units; floating-point tokens with a decimal point or
/// exponent represent radians directly.
fn parse_whip_angle(token: &str) -> Option<f64> {
    let trimmed = token.trim();
    let value = trimmed.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    let is_float_literal = trimmed.contains('.') || trimmed.contains('e') || trimmed.contains('E');
    if is_float_literal {
        Some(value)
    } else {
        Some(value * TAU / 65_536.0)
    }
}

fn parse_quoted_string_and_rest(text: &str) -> Option<(String, &str)> {
    let trimmed = text.trim();
    let first = *trimmed.as_bytes().first()?;
    if first != b'"' && first != b'\'' {
        return None;
    }
    let quote = char::from(first);
    let mut out = String::new();
    let mut escaped = false;
    let body = &trimmed[1..];
    for (idx, ch) in body.char_indices() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            let after = idx.checked_add(ch.len_utf8())?;
            return Some((out, body.get(after..).unwrap_or("").trim()));
        } else {
            out.push(ch);
        }
    }
    None
}
