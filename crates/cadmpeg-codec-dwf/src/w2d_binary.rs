// SPDX-License-Identifier: Apache-2.0
//! Bounded parser for Whip!/`W2D` single-byte binary opcodes and extended
//! binary `{size_u32_le opcode_u16_le payload ... '}'` opcodes.
//!
//! Unrecognized or malformed binary opcodes return `Err(reason)` so the caller
//! emits `dwf/w2d.decode-pending` honestly instead of silently skipping data.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::portable::Portable;

use crate::planar::{
    unit_to_mm, Affine2, PlanarContourSet2, PlanarCurve2, PlanarLoop2, PlanarPolytriangle2,
    PlanarText2, Rgba, MIN_CURVE_EXTENT,
};
use crate::w2d_state::W2dState;

// resource-cap: MAX_W2D_EXTENDED_OPCODE_BYTES = 2
const MAX_W2D_EXTENDED_OPCODE_BYTES: usize = 4 * 1024 * 1024;

// resource-cap: MAX_W2D_BINARY_CONTOURS = 4
const MAX_W2D_BINARY_CONTOURS: usize = 1_024;

// resource-cap: MAX_W2D_BINARY_POINTS = 2
const MAX_W2D_BINARY_POINTS: usize = 16_384;

// resource-cap: MAX_W2D_BINARY_TEXT_BYTES = 2
const MAX_W2D_BINARY_TEXT_BYTES: usize = 65_536;

// Extended binary opcode tags (`u16` LE).
const EXBO_SET_COLOR_RGBA_ALT: u16 = 0x0001;
const EXBO_DRAW_LINE_32R: u16 = 0x0005;
const EXBO_DRAW_POLYLINE_32R: u16 = 0x0006;
const EXBO_DRAW_POLYGON_32R: u16 = 0x0007;
const EXBO_DRAW_CIRCLE_32R: u16 = 0x0008;
const EXBO_DRAW_ELLIPSE_32R: u16 = 0x0009;
const EXBO_DRAW_CONTOUR_SET_32R: u16 = 0x000A;
const EXBO_DRAW_POLYTRIANGLE_32R: u16 = 0x000B;
const EXBO_SET_COLOR_RGBA: u16 = 0x0013;
const EXBO_SET_LAYER: u16 = 0x0018;
const EXBO_SET_ORIGIN: u16 = 0x001A;
const EXBO_DRAW_TEXT: u16 = 0x001D;
const EXBO_SET_OBJECT_NODE: u16 = 0x0022;
const EXBO_SET_UNITS: u16 = 0x0024;
const EXBO_SET_OBJECT_NODE_ALT: u16 = 0x002B;

/// Parses one single-byte Whip! binary opcode starting at `bytes[start]`.
/// Returns the next byte offset on success.
pub(crate) fn parse_single_byte_opcode(
    bytes: &[u8],
    start: usize,
    state: &mut W2dState,
) -> Result<usize, String> {
    let slice = bytes
        .get(start..)
        .ok_or_else(|| "binary W2D opcode offset out of bounds".to_owned())?;
    let mut view = View::over_retained(slice);
    let opcode = view
        .u8()
        .ok_or_else(|| "truncated binary W2D opcode".to_owned())?;

    match opcode {
        // Relative 16-bit line (`'l'`).
        0x0C => {
            let (Some(dx0), Some(dy0), Some(dx1), Some(dy1)) = (
                read_i16(&mut view),
                read_i16(&mut view),
                read_i16(&mut view),
                read_i16(&mut view),
            ) else {
                return Err("truncated binary W2D relative line opcode 0x0c".to_owned());
            };
            let p0 = advance_origin(state.origin, dx0, dy0)?;
            let p1 = advance_origin(p0, dx1, dy1)?;
            state.origin = p1;
            emit_binary_line(p0, p1, state)?;
        }
        // Absolute 32-bit line (`'L'`).
        0x4C => {
            let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                read_i32(&mut view),
                read_i32(&mut view),
                read_i32(&mut view),
                read_i32(&mut view),
            ) else {
                return Err("truncated binary W2D absolute line opcode 0x4c".to_owned());
            };
            let p0 = [x0, y0];
            let p1 = [x1, y1];
            state.origin = p1;
            emit_binary_line(p0, p1, state)?;
        }
        // Relative 16-bit polyline / polygon.
        0x10 | 0x90 => {
            let close = opcode == 0x90;
            let count = read_whip_count(&mut view)?;
            let pts = read_relative_points_i16(&mut view, count, &mut state.origin)?;
            emit_binary_poly(&pts, close, state)?;
        }
        // Absolute 32-bit polyline / polygon.
        0x50 | 0xD0 => {
            let close = opcode == 0xD0;
            let count = read_whip_count(&mut view)?;
            let pts = read_absolute_points_i32(&mut view, count)?;
            if let Some(&last) = pts.last() {
                state.origin = last;
            }
            emit_binary_poly(&pts, close, state)?;
        }
        // Binary circle / ellipse (`cx, cy, major, minor, start, end, tilt`).
        0x12 => {
            let (Some(cx), Some(cy), Some(major), Some(minor)) = (
                read_i32(&mut view),
                read_i32(&mut view),
                view.u32_le(),
                view.u32_le(),
            ) else {
                return Err("truncated binary W2D ellipse/circle opcode 0x12".to_owned());
            };
            let (Some(start_ang), Some(end_ang), Some(tilt_ang)) =
                (view.u16_le(), view.u16_le(), view.u16_le())
            else {
                return Err("truncated binary W2D ellipse/circle angles in 0x12".to_owned());
            };
            emit_binary_circle_or_ellipse(
                [cx, cy],
                major,
                minor,
                Some((start_ang, end_ang)),
                tilt_ang,
                state,
            );
        }
        // RGBA color (`'C'`).
        0x43 => {
            let (Some(r), Some(g), Some(b), Some(a)) = (view.u8(), view.u8(), view.u8(), view.u8())
            else {
                return Err("truncated binary W2D RGBA color opcode 0x43".to_owned());
            };
            state.style.color = Some(Rgba::with_alpha(r, g, b, a));
        }
        // Indexed color (`'c'`).
        0x63 => {
            let index = view
                .u8()
                .ok_or_else(|| "truncated binary W2D indexed color opcode 0x63".to_owned())?;
            state.style.color = Some(whip_indexed_color(index));
        }
        // 32-bit origin update (`'O'`).
        0x4F => {
            let (Some(x), Some(y)) = (read_i32(&mut view), read_i32(&mut view)) else {
                return Err("truncated binary W2D origin opcode 0x4f".to_owned());
            };
            state.origin = [x, y];
        }
        // Line weight.
        0x17 => {
            let raw = read_i32(&mut view)
                .ok_or_else(|| "truncated binary W2D line-weight opcode 0x17".to_owned())?;
            if raw < 0 {
                return Err("negative binary W2D line weight".to_owned());
            }
            let scale = state.transform.a.portable_hypot(state.transform.b);
            let factor = if scale > 0.0 {
                scale
            } else {
                state.default_scale_mm
            };
            state.style.line_weight_mm = Some(f64::from(raw) * factor);
        }
        // Layer selection by numeric ID.
        0x0B => {
            let layer_num = view
                .u32_le()
                .ok_or_else(|| "truncated binary W2D layer opcode 0x0b".to_owned())?;
            let id = layer_num.to_string();
            state.select_layer(&id, None);
        }
        // Binary text (`x, y, u16 len, utf8`).
        0x0E => {
            let (Some(x), Some(y), Some(len_u16)) =
                (read_i32(&mut view), read_i32(&mut view), view.u16_le())
            else {
                return Err("truncated binary W2D text opcode 0x0e".to_owned());
            };
            let len = usize::from(len_u16);
            if len > MAX_W2D_BINARY_TEXT_BYTES {
                return Err("binary W2D text length exceeded MAX_W2D_BINARY_TEXT_BYTES".to_owned());
            }
            let raw_text = view
                .take(len)
                .ok_or_else(|| "truncated binary W2D text bytes".to_owned())?;
            let content = std::str::from_utf8(raw_text)
                .map_err(|_| "non-UTF-8 binary W2D text payload".to_owned())?
                .to_owned();
            emit_binary_text([x, y], content, state)?;
        }
        // Binary contour set (first contour outer, subsequent contours holes).
        0x18 => {
            let num_contours = read_whip_count(&mut view)?;
            if num_contours > MAX_W2D_BINARY_CONTOURS {
                return Err("binary W2D contour count exceeded MAX_W2D_BINARY_CONTOURS".to_owned());
            }
            let mut contours = Vec::with_capacity(num_contours);
            for _ in 0..num_contours {
                let count = read_whip_count(&mut view)?;
                let pts = read_absolute_points_i32(&mut view, count)?;
                contours.push(pts);
            }
            emit_binary_contour_set(contours, state)?;
        }
        other => {
            return Err(format!("binary Whip! opcode 0x{other:02x} is not decoded"));
        }
    }

    let consumed = slice
        .len()
        .checked_sub(view.remaining())
        .ok_or_else(|| "binary W2D opcode consumption underflow".to_owned())?;
    start
        .checked_add(consumed)
        .ok_or_else(|| "binary W2D opcode offset overflow".to_owned())
}

/// Parses one extended binary `{size_u32_le opcode_u16_le payload ... '}'`
/// Whip! opcode starting at `bytes[start] == b'{'`.
pub(crate) fn parse_extended_binary_opcode(
    bytes: &[u8],
    start: usize,
    state: &mut W2dState,
) -> Result<usize, String> {
    let slice = bytes
        .get(start..)
        .ok_or_else(|| "extended binary W2D offset out of bounds".to_owned())?;
    if slice.first().copied() != Some(b'{') {
        return Err("expected `{` for extended binary Whip! opcode".to_owned());
    }
    if slice.len() < 5 {
        return Err("truncated extended binary Whip! header".to_owned());
    }
    let size_u32 = View::u32_le_at(slice, 1)
        .ok_or_else(|| "truncated extended binary Whip! header".to_owned())?;
    let size =
        usize::try_from(size_u32).map_err(|_| "extended binary Whip! size overflow".to_owned())?;
    // Minimum body: 2-byte opcode + 1-byte closing `}`.
    if size < 3 {
        return Err("extended binary Whip! size is smaller than minimum frame".to_owned());
    }
    if size > MAX_W2D_EXTENDED_OPCODE_BYTES {
        return Err(
            "extended binary Whip! opcode exceeded MAX_W2D_EXTENDED_OPCODE_BYTES".to_owned(),
        );
    }
    let total = size
        .checked_add(5)
        .ok_or_else(|| "extended binary Whip! frame length overflow".to_owned())?;
    let frame = slice
        .get(..total)
        .ok_or_else(|| "truncated extended binary Whip! opcode frame".to_owned())?;
    if frame.last().copied() != Some(b'}') {
        return Err("extended binary Whip! opcode missing closing `}`".to_owned());
    }
    let body_end = total
        .checked_sub(1)
        .ok_or_else(|| "extended binary Whip! frame length underflow".to_owned())?;
    let body = frame
        .get(5..body_end)
        .ok_or_else(|| "extended binary Whip! body bounds error".to_owned())?;
    let mut view = View::over_retained(body);
    let opcode = view
        .u16_le()
        .ok_or_else(|| "truncated extended binary Whip! opcode tag".to_owned())?;

    match opcode {
        EXBO_SET_COLOR_RGBA | EXBO_SET_COLOR_RGBA_ALT => {
            let (Some(r), Some(g), Some(b), Some(a)) = (view.u8(), view.u8(), view.u8(), view.u8())
            else {
                return Err("truncated extended binary SetColorRGBA payload".to_owned());
            };
            state.style.color = Some(Rgba::with_alpha(r, g, b, a));
        }
        EXBO_SET_ORIGIN => {
            let (Some(x), Some(y)) = (read_i32(&mut view), read_i32(&mut view)) else {
                return Err("truncated extended binary SetOrigin payload".to_owned());
            };
            state.origin = [x, y];
        }
        EXBO_SET_LAYER => {
            let layer_num = view
                .u32_le()
                .ok_or_else(|| "truncated extended binary SetLayer payload".to_owned())?;
            let id = layer_num.to_string();
            let name = if view.remaining() > 0 {
                let name_len = usize::from(
                    view.u16_le()
                        .ok_or_else(|| "truncated SetLayer name length".to_owned())?,
                );
                if name_len > MAX_W2D_BINARY_TEXT_BYTES {
                    return Err("SetLayer name exceeded MAX_W2D_BINARY_TEXT_BYTES".to_owned());
                }
                let name_bytes = view
                    .take(name_len)
                    .ok_or_else(|| "truncated SetLayer name bytes".to_owned())?;
                let s = std::str::from_utf8(name_bytes)
                    .map_err(|_| "non-UTF-8 SetLayer name".to_owned())?;
                (!s.trim().is_empty()).then(|| s.to_owned())
            } else {
                None
            };
            state.select_layer(&id, name);
        }
        EXBO_SET_UNITS => {
            parse_exbo_set_units(&mut view, state)?;
        }
        EXBO_SET_OBJECT_NODE | EXBO_SET_OBJECT_NODE_ALT => {
            let node_num = view
                .u32_le()
                .ok_or_else(|| "truncated extended binary SetObjectNode payload".to_owned())?;
            if node_num == u32::MAX {
                state.current_node_id = None;
            } else {
                let node_str = node_num.to_string();
                state.current_node_id = Some(node_str.clone());
                state.current_layer_mut().record_node_id(&node_str);
            }
        }
        EXBO_DRAW_LINE_32R => {
            let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                read_i32(&mut view),
                read_i32(&mut view),
                read_i32(&mut view),
                read_i32(&mut view),
            ) else {
                return Err("truncated extended binary DrawLine32R payload".to_owned());
            };
            state.origin = [x1, y1];
            emit_binary_line([x0, y0], [x1, y1], state)?;
        }
        EXBO_DRAW_POLYLINE_32R | EXBO_DRAW_POLYGON_32R => {
            let close = opcode == EXBO_DRAW_POLYGON_32R;
            let count = read_u32_count(&mut view, MAX_W2D_BINARY_POINTS, "polyline/polygon")?;
            let pts = read_absolute_points_i32(&mut view, count)?;
            if let Some(&last) = pts.last() {
                state.origin = last;
            }
            emit_binary_poly(&pts, close, state)?;
        }
        EXBO_DRAW_CIRCLE_32R => {
            let (Some(cx), Some(cy), Some(radius)) =
                (read_i32(&mut view), read_i32(&mut view), view.u32_le())
            else {
                return Err("truncated extended binary DrawCircle32R payload".to_owned());
            };
            let angles = if view.remaining() >= 4 {
                let (Some(a0), Some(a1)) = (view.u16_le(), view.u16_le()) else {
                    return Err("truncated DrawCircle32R arc angles".to_owned());
                };
                Some((a0, a1))
            } else {
                None
            };
            emit_binary_circle_or_ellipse([cx, cy], radius, radius, angles, 0, state);
        }
        EXBO_DRAW_ELLIPSE_32R => {
            let (Some(cx), Some(cy), Some(major), Some(minor)) = (
                read_i32(&mut view),
                read_i32(&mut view),
                view.u32_le(),
                view.u32_le(),
            ) else {
                return Err("truncated extended binary DrawEllipse32R payload".to_owned());
            };
            let (angles, tilt) = if view.remaining() >= 6 {
                let (Some(a0), Some(a1), Some(t)) = (view.u16_le(), view.u16_le(), view.u16_le())
                else {
                    return Err("truncated DrawEllipse32R angles".to_owned());
                };
                (Some((a0, a1)), t)
            } else {
                (None, 0)
            };
            emit_binary_circle_or_ellipse([cx, cy], major, minor, angles, tilt, state);
        }
        EXBO_DRAW_CONTOUR_SET_32R => {
            let num_contours = read_u32_count(&mut view, MAX_W2D_BINARY_CONTOURS, "contour set")?;
            let mut contours = Vec::with_capacity(num_contours);
            for _ in 0..num_contours {
                let count = read_u32_count(&mut view, MAX_W2D_BINARY_POINTS, "contour")?;
                let pts = read_absolute_points_i32(&mut view, count)?;
                contours.push(pts);
            }
            emit_binary_contour_set(contours, state)?;
        }
        EXBO_DRAW_TEXT => {
            let (Some(x), Some(y)) = (read_i32(&mut view), read_i32(&mut view)) else {
                return Err("truncated extended binary DrawText position".to_owned());
            };
            let content = read_exbo_text_string(&mut view)?;
            emit_binary_text([x, y], content, state)?;
        }
        EXBO_DRAW_POLYTRIANGLE_32R => {
            let count = read_u32_count(&mut view, MAX_W2D_BINARY_POINTS, "polytriangle")?;
            let pts = read_absolute_points_i32(&mut view, count)?;
            emit_binary_polytriangle(&pts, state)?;
        }
        other => {
            return Err(format!(
                "extended binary Whip! opcode 0x{other:04x} is not decoded"
            ));
        }
    }

    start
        .checked_add(total)
        .ok_or_else(|| "extended binary Whip! next offset overflow".to_owned())
}

fn parse_exbo_set_units(view: &mut View<'_>, state: &mut W2dState) -> Result<(), String> {
    let rem = view.unread();
    if rem.is_empty() {
        return Err("empty extended binary SetUnits payload".to_owned());
    }
    let has_matrix_tail = rem.len() >= 128;
    let label_slice_len = if let Some(maybe_len_u16) = View::u16_le_at(rem, 0) {
        let maybe_len = usize::from(maybe_len_u16);
        let after_prefix = rem
            .len()
            .checked_sub(2)
            .ok_or_else(|| "SetUnits header underflow".to_owned())?;
        if maybe_len > 0
            && maybe_len <= MAX_W2D_BINARY_TEXT_BYTES
            && (maybe_len == after_prefix || maybe_len.checked_add(128) == Some(after_prefix))
        {
            // Consume u16 length prefix.
            view.u16_le()
                .ok_or_else(|| "truncated SetUnits length prefix".to_owned())?;
            maybe_len
        } else if has_matrix_tail {
            rem.len()
                .checked_sub(128)
                .ok_or_else(|| "SetUnits matrix tail underflow".to_owned())?
        } else {
            rem.len()
        }
    } else {
        rem.len()
    };

    let label_bytes = view
        .take(label_slice_len)
        .ok_or_else(|| "truncated SetUnits label".to_owned())?;
    let label = std::str::from_utf8(label_bytes)
        .map_err(|_| "non-UTF-8 SetUnits label".to_owned())?
        .trim_end_matches('\0')
        .trim();
    let scale_mm = if let Some(scale) = unit_to_mm(label) {
        scale
    } else if let Ok(numeric) = label.parse::<f64>() {
        if numeric.is_finite() && numeric > 0.0 {
            numeric
        } else {
            return Err("invalid numeric scale in extended binary SetUnits".to_owned());
        }
    } else {
        return Err(format!("unrecognized unit `{label}` in SetUnits"));
    };
    state.output.units_label = Some(label.to_owned());

    let matrix = if view.remaining() == 128 {
        let mut nums = [0.0_f64; 16];
        for slot in &mut nums {
            let val = view
                .f64_le()
                .ok_or_else(|| "truncated SetUnits matrix".to_owned())?;
            if !val.is_finite() {
                return Err("non-finite SetUnits matrix element".to_owned());
            }
            *slot = val;
        }
        let aff = Affine2::new(nums[0], nums[1], nums[4], nums[5], nums[12], nums[13]);
        if !aff.is_finite() {
            return Err("non-finite SetUnits affine matrix".to_owned());
        }
        aff
    } else if view.remaining() == 0 {
        Affine2::identity()
    } else {
        return Err("unexpected trailing bytes in extended binary SetUnits".to_owned());
    };

    state.transform = Affine2::uniform_scale(scale_mm).mul(matrix);
    Ok(())
}

fn read_exbo_text_string(view: &mut View<'_>) -> Result<String, String> {
    let rem = view.unread();
    if let Some(len16_u16) = View::u16_le_at(rem, 0) {
        let len16 = usize::from(len16_u16);
        if len16.checked_add(2) == Some(rem.len()) {
            view.u16_le()
                .ok_or_else(|| "truncated DrawText u16 length".to_owned())?;
            if len16 > MAX_W2D_BINARY_TEXT_BYTES {
                return Err(
                    "extended binary DrawText exceeded MAX_W2D_BINARY_TEXT_BYTES".to_owned(),
                );
            }
            let raw = view
                .take(len16)
                .ok_or_else(|| "truncated DrawText payload".to_owned())?;
            return std::str::from_utf8(raw)
                .map(str::to_owned)
                .map_err(|_| "non-UTF-8 DrawText payload".to_owned());
        }
    }
    if let Some(len32_u32) = View::u32_le_at(rem, 0) {
        let len32 =
            usize::try_from(len32_u32).map_err(|_| "DrawText length overflow".to_owned())?;
        if len32.checked_add(4) == Some(rem.len()) {
            view.u32_le()
                .ok_or_else(|| "truncated DrawText u32 length".to_owned())?;
            if len32 > MAX_W2D_BINARY_TEXT_BYTES {
                return Err(
                    "extended binary DrawText exceeded MAX_W2D_BINARY_TEXT_BYTES".to_owned(),
                );
            }
            let raw = view
                .take(len32)
                .ok_or_else(|| "truncated DrawText payload".to_owned())?;
            return std::str::from_utf8(raw)
                .map(str::to_owned)
                .map_err(|_| "non-UTF-8 DrawText payload".to_owned());
        }
    }
    Err("malformed extended binary DrawText length framing".to_owned())
}

fn emit_binary_line(p0: [i32; 2], p1: [i32; 2], state: &mut W2dState) -> Result<(), String> {
    let start = state
        .transform
        .apply_point([f64::from(p0[0]), f64::from(p0[1])])
        .ok_or_else(|| "non-finite transformed binary W2D line start".to_owned())?;
    let end = state
        .transform
        .apply_point([f64::from(p1[0]), f64::from(p1[1])])
        .ok_or_else(|| "non-finite transformed binary W2D line end".to_owned())?;
    if (end[0] - start[0]).portable_hypot(end[1] - start[1]) <= MIN_CURVE_EXTENT {
        return Ok(());
    }
    let style = state.style;
    let node_id = state.current_node_id.clone();
    let layer = state.current_layer_mut();
    if let Some(id) = node_id {
        layer.record_node_id(&id);
    }
    layer.push_curve(PlanarCurve2::Line { start, end }, style);
    Ok(())
}

fn emit_binary_poly(pts: &[[i32; 2]], close: bool, state: &mut W2dState) -> Result<(), String> {
    if pts.len() < 2 {
        return Ok(());
    }
    let mut mapped = Vec::with_capacity(pts.len());
    for &[x, y] in pts {
        let pt = state
            .transform
            .apply_point([f64::from(x), f64::from(y)])
            .ok_or_else(|| "non-finite transformed binary W2D poly vertex".to_owned())?;
        mapped.push(pt);
    }
    let style = state.style;
    let node_id = state.current_node_id.clone();
    let layer = state.current_layer_mut();
    if let Some(id) = node_id {
        layer.record_node_id(&id);
    }
    let mut indices = Vec::new();
    for pair in mapped.windows(2) {
        let [start, end] = [pair[0], pair[1]];
        if (end[0] - start[0]).portable_hypot(end[1] - start[1]) > MIN_CURVE_EXTENT {
            indices.push(layer.push_curve(PlanarCurve2::Line { start, end }, style));
        }
    }
    if close && mapped.len() >= 3 {
        if let (Some(&start), Some(&end)) = (mapped.last(), mapped.first()) {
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
    Ok(())
}

fn emit_binary_circle_or_ellipse(
    center: [i32; 2],
    major: u32,
    minor: u32,
    angles: Option<(u16, u16)>,
    tilt: u16,
    state: &mut W2dState,
) {
    let c = [f64::from(center[0]), f64::from(center[1])];
    let rx = f64::from(major);
    let ry = f64::from(minor);
    let range = angles.and_then(|(a0, a1)| {
        if a0 == a1 {
            None
        } else {
            Some([
                f64::from(a0) * TAU / 65_536.0,
                f64::from(a1) * TAU / 65_536.0,
            ])
        }
    });
    let curve = if minor == 0 || major == minor {
        state.transform.apply_arc(c, rx, range)
    } else {
        let tilt_rad = f64::from(tilt) * TAU / 65_536.0;
        state.transform.apply_ellipse(c, rx, ry, tilt_rad, range)
    };
    if let Some(curve) = curve {
        let style = state.style;
        let node_id = state.current_node_id.clone();
        let layer = state.current_layer_mut();
        if let Some(id) = node_id {
            layer.record_node_id(&id);
        }
        layer.push_curve(curve, style);
    }
}

fn emit_binary_text(pos: [i32; 2], content: String, state: &mut W2dState) -> Result<(), String> {
    if content.trim().is_empty() {
        return Ok(());
    }
    let anchor = state
        .transform
        .apply_point([f64::from(pos[0]), f64::from(pos[1])])
        .ok_or_else(|| "non-finite transformed binary W2D text anchor".to_owned())?;
    let style = state.style;
    let node_id = state.current_node_id.clone();
    let layer = state.current_layer_mut();
    if let Some(id) = node_id {
        layer.record_node_id(&id);
    }
    layer.texts.push(PlanarText2 {
        content,
        anchor,
        font: None,
        height_mm: None,
        angle_rad: None,
        style,
    });
    Ok(())
}

fn emit_binary_contour_set(
    contours: Vec<Vec<[i32; 2]>>,
    state: &mut W2dState,
) -> Result<(), String> {
    let mut mapped_contours = Vec::new();
    for contour in contours {
        if contour.len() < 3 {
            continue;
        }
        let mut ring = Vec::with_capacity(contour.len());
        for [x, y] in contour {
            let pt = state
                .transform
                .apply_point([f64::from(x), f64::from(y)])
                .ok_or_else(|| "non-finite transformed binary W2D contour vertex".to_owned())?;
            ring.push(pt);
        }
        mapped_contours.push(ring);
    }
    let Some((outer, holes)) = mapped_contours.split_first() else {
        return Ok(());
    };
    let style = state.style;
    let node_id = state.current_node_id.clone();
    let layer = state.current_layer_mut();
    if let Some(ref id) = node_id {
        layer.record_node_id(id);
    }
    layer.contour_sets.push(PlanarContourSet2 {
        outer: outer.clone(),
        holes: holes.to_vec(),
        style,
        node_id,
    });
    Ok(())
}

fn emit_binary_polytriangle(pts: &[[i32; 2]], state: &mut W2dState) -> Result<(), String> {
    if pts.len() < 3 {
        return Ok(());
    }
    let mut positions = Vec::with_capacity(pts.len());
    for &[x, y] in pts {
        let pt = state
            .transform
            .apply_point([f64::from(x), f64::from(y)])
            .ok_or_else(|| "non-finite transformed polytriangle vertex".to_owned())?;
        positions.push(pt);
    }
    let mut triangles = Vec::new();
    let tri_count = pts
        .len()
        .checked_sub(2)
        .ok_or_else(|| "polytriangle triangle count underflow".to_owned())?;
    for i in 0..tri_count {
        let a = u32::try_from(i).map_err(|_| "polytriangle index overflow".to_owned())?;
        let b = a
            .checked_add(1)
            .ok_or_else(|| "polytriangle index overflow".to_owned())?;
        let c = a
            .checked_add(2)
            .ok_or_else(|| "polytriangle index overflow".to_owned())?;
        triangles.push(if i.is_multiple_of(2) {
            [a, b, c]
        } else {
            [a, c, b]
        });
    }
    let style = state.style;
    let node_id = state.current_node_id.clone();
    let layer = state.current_layer_mut();
    if let Some(ref id) = node_id {
        layer.record_node_id(id);
    }
    layer.polytriangles.push(PlanarPolytriangle2 {
        positions,
        triangles,
        style,
        node_id,
    });
    Ok(())
}

fn read_whip_count(view: &mut View<'_>) -> Result<usize, String> {
    let first = view
        .u8()
        .ok_or_else(|| "truncated Whip! binary vertex count".to_owned())?;
    let count = if first == 0 {
        usize::from(
            view.u16_le()
                .ok_or_else(|| "truncated Whip! extended u16 vertex count".to_owned())?,
        )
    } else {
        usize::from(first)
    };
    if count > MAX_W2D_BINARY_POINTS {
        return Err("Whip! binary vertex count exceeded MAX_W2D_BINARY_POINTS".to_owned());
    }
    Ok(count)
}

fn read_u32_count(view: &mut View<'_>, max: usize, label: &str) -> Result<usize, String> {
    let raw = view
        .u32_le()
        .ok_or_else(|| format!("truncated extended binary {label} count"))?;
    let count = usize::try_from(raw).map_err(|_| format!("{label} count overflow"))?;
    if count > max {
        return Err(format!("extended binary {label} count exceeded cap"));
    }
    Ok(count)
}

fn read_relative_points_i16(
    view: &mut View<'_>,
    count: usize,
    origin: &mut [i32; 2],
) -> Result<Vec<[i32; 2]>, String> {
    let mut pts = Vec::with_capacity(count);
    for _ in 0..count {
        let (Some(dx), Some(dy)) = (read_i16(view), read_i16(view)) else {
            return Err("truncated relative 16-bit W2D point list".to_owned());
        };
        let next = advance_origin(*origin, dx, dy)?;
        *origin = next;
        pts.push(next);
    }
    Ok(pts)
}

fn read_absolute_points_i32(view: &mut View<'_>, count: usize) -> Result<Vec<[i32; 2]>, String> {
    let mut pts = Vec::with_capacity(count);
    for _ in 0..count {
        let (Some(x), Some(y)) = (read_i32(view), read_i32(view)) else {
            return Err("truncated absolute 32-bit W2D point list".to_owned());
        };
        pts.push([x, y]);
    }
    Ok(pts)
}

fn advance_origin(origin: [i32; 2], dx: i16, dy: i16) -> Result<[i32; 2], String> {
    let x = origin[0]
        .checked_add(i32::from(dx))
        .ok_or_else(|| "binary W2D relative origin X overflow".to_owned())?;
    let y = origin[1]
        .checked_add(i32::from(dy))
        .ok_or_else(|| "binary W2D relative origin Y overflow".to_owned())?;
    Ok([x, y])
}

fn read_i16(view: &mut View<'_>) -> Option<i16> {
    view.i16_le()
}

fn read_i32(view: &mut View<'_>) -> Option<i32> {
    view.i32_le()
}

/// Maps a standard Whip! 8-bit indexed color entry to RGB.
fn whip_indexed_color(index: u8) -> Rgba {
    match index {
        0 => Rgba::rgb(0, 0, 0),
        1 => Rgba::rgb(255, 0, 0),
        2 => Rgba::rgb(255, 255, 0),
        3 => Rgba::rgb(0, 255, 0),
        4 => Rgba::rgb(0, 255, 255),
        5 => Rgba::rgb(0, 0, 255),
        6 => Rgba::rgb(255, 0, 255),
        7 => Rgba::rgb(255, 255, 255),
        8 => Rgba::rgb(128, 128, 128),
        9 => Rgba::rgb(192, 192, 192),
        10..=249 => {
            let offset = index.checked_sub(10).map_or(0, |v| v);
            let r = (offset.checked_rem(6).map_or(0, |v| v))
                .checked_mul(51)
                .map_or(0, |v| v);
            let g = (offset
                .checked_div(6)
                .map_or(0, |v| v)
                .checked_rem(6)
                .map_or(0, |v| v))
            .checked_mul(51)
            .map_or(0, |v| v);
            let b = (offset
                .checked_div(36)
                .map_or(0, |v| v)
                .checked_rem(6)
                .map_or(0, |v| v))
            .checked_mul(51)
            .map_or(0, |v| v);
            Rgba::rgb(r, g, b)
        }
        250..=255 => {
            let shade = match index {
                250 => 51,
                251 => 91,
                252 => 131,
                253 => 171,
                254 => 211,
                _ => 251,
            };
            Rgba::rgb(shade, shade, shade)
        }
    }
}
