// SPDX-License-Identifier: Apache-2.0
//! Reusable field extraction, bounded RTF parsing, and curve conversion helpers
//! for the `views` module.

use cadmpeg_core::text::hex_value;

use crate::reader::{GraphObject, ObjectGraph};
use crate::value::{FieldValue, ObjData};

use super::types::{BoundedSpace, RawCurve3d};

// resource-cap: MAX_RTF_BYTES = 2
pub(super) const MAX_RTF_BYTES: usize = 512 * 1024;
// resource-cap: MAX_SPLINE_POINTS = 2
const MAX_SPLINE_POINTS: usize = 4096;
const MIN_CURVE_LEN_SQ_FT: f64 = 1.0e-18;
const MIN_CURVE_RADIUS_FT: f64 = 1.0e-9;

/// Extracts a non-negative element ID (handling 32-bit `m_id.m_id` and 64-bit `m_id.m_id64`).
pub(super) fn elem_id_u64(val: &FieldValue) -> Option<u64> {
    val.elem_id_nonneg()
}

/// Extracts a positive element ID (filtering out sentinel `-1` and `0`).
pub(super) fn positive_elem_id(val: &FieldValue) -> Option<u64> {
    val.elem_id_pos()
}

/// Reads a positive element ID field from an object.
pub(super) fn obj_pos_id(obj: &ObjData, key: &str) -> Option<u64> {
    obj.get(key).and_then(positive_elem_id)
}

/// Reads any non-negative element ID field (including `0`) from an object.
pub(super) fn obj_id_i64(obj: &ObjData, key: &str) -> Option<i64> {
    obj.get(key).and_then(FieldValue::as_elem_id)
}

/// Extracts text from a direct string or `{ m_str }` / `{ m_typeId }` wrapper.
pub(super) fn text_of(val: &FieldValue) -> Option<&str> {
    if let Some(s) = val.as_str() {
        return Some(s);
    }
    let obj = val.as_obj()?;
    obj.get("m_str")
        .or_else(|| obj.get("m_typeId"))
        .and_then(FieldValue::as_str)
}

/// Extracts non-empty text from a field.
pub(super) fn nonempty_text(obj: &ObjData, key: &str) -> Option<String> {
    obj.get(key)
        .and_then(text_of)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Reads a byte sequence from either a `Bytes` value or a byte `Array`,
/// keeping at most `max_len` bytes. Returns `None` when absent or empty.
pub(super) fn bytes_field(obj: &ObjData, key: &str, max_len: usize) -> Option<Vec<u8>> {
    let val = obj.get(key)?;
    let bytes: Vec<u8> = if let Some(raw) = val.as_bytes() {
        raw[..raw.len().min(max_len)].to_vec()
    } else {
        val.as_array()?
            .iter()
            .filter_map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
            .take(max_len)
            .collect()
    };
    (!bytes.is_empty()).then_some(bytes)
}

/// Extracts a finite 2D vector.
pub(super) fn vec2(val: &FieldValue) -> Option<[f64; 2]> {
    let arr = val.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let x = arr[0].as_f64()?;
    let y = arr[1].as_f64()?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

/// Extracts a finite 3D vector.
pub(super) fn vec3(val: &FieldValue) -> Option<[f64; 3]> {
    let pt = val.as_point3_ft()?;
    pt.iter().all(|c| c.is_finite()).then_some(pt)
}

/// Extracts a finite 3x3 row-major matrix.
pub(super) fn mat3(val: &FieldValue) -> Option<[[f64; 3]; 3]> {
    let rows = val.as_array()?;
    if rows.len() != 3 {
        return None;
    }
    Some([vec3(&rows[0])?, vec3(&rows[1])?, vec3(&rows[2])?])
}

/// Reads a `BoundedSpace` object (`m_orig`, `m_basis`, `m_boundOffset`, `m_boundActive`, `m_isOn`).
pub(super) fn bounded_space_from_obj(obj: &ObjData) -> Option<BoundedSpace> {
    let origin_ft = obj.get("m_orig").and_then(vec3)?;
    let basis = obj.get("m_basis").and_then(mat3)?;
    let offsets = obj.get("m_boundOffset")?.as_array()?;
    let active_rows = obj.get("m_boundActive")?.as_array()?;
    if offsets.len() != 3 || active_rows.len() != 3 {
        return None;
    }
    let mut bounds_ft = [[0.0_f64; 2]; 3];
    let mut active = [[false; 2]; 3];
    for axis in 0..3 {
        let off_pair = offsets[axis].as_array()?;
        let act_pair = active_rows[axis].as_array()?;
        if off_pair.len() != 2 || act_pair.len() != 2 {
            return None;
        }
        let a0 = off_pair[0].as_f64()?;
        let a1 = off_pair[1].as_f64()?;
        if !a0.is_finite() || !a1.is_finite() {
            return None;
        }
        let f0 = act_pair[0]
            .as_bool()
            .or_else(|| act_pair[0].as_i64().map(|v| v != 0))?;
        let f1 = act_pair[1]
            .as_bool()
            .or_else(|| act_pair[1].as_i64().map(|v| v != 0))?;
        if a0 <= a1 {
            bounds_ft[axis] = [a0, a1];
            active[axis] = [f0, f1];
        } else {
            bounds_ft[axis] = [a1, a0];
            active[axis] = [f1, f0];
        }
    }
    Some(BoundedSpace {
        origin_ft,
        basis,
        bounds_ft,
        active,
        is_on: obj.bool_field("m_isOn"),
    })
}

/// Searches `ParamValueSetInt` objects in `graph` for a built-in parameter value.
pub(super) fn find_param_int(graph: &ObjectGraph, param_id: i64) -> Option<i64> {
    for (_, obj) in graph.objects_of_class("ParamValueSetInt") {
        let Some(entries) = obj.fields.array_field("m_paramSet") else {
            continue;
        };
        for entry in entries {
            let Some(e) = entry.as_obj() else {
                continue;
            };
            if e.elem_id("m_paramId") == Some(param_id) {
                if let Some(v) = e.i64_field("m_value") {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Searches `ParamValueSetElementId` objects in `graph` for a built-in parameter ID.
pub(super) fn find_param_elem_id(graph: &ObjectGraph, param_id: i64) -> Option<u64> {
    for (_, obj) in graph.objects_of_class("ParamValueSetElementId") {
        let Some(entries) = obj.fields.array_field("m_paramSet") else {
            continue;
        };
        for entry in entries {
            let Some(e) = entry.as_obj() else {
                continue;
            };
            if e.elem_id("m_paramId") == Some(param_id) {
                return e.get("m_value").and_then(positive_elem_id);
            }
        }
    }
    None
}

/// Reads the `SymbolInfo.m_name` from a type/attributes object graph.
pub(super) fn symbol_info_name(graph: &ObjectGraph) -> Option<String> {
    crate::structure::extract::symbol_info_name(graph, 0)
}

/// Converts a Revit curve geometry node (`GLine`, `GArc`, `GEllipse`, spline) into
/// [`RawCurve3d`] in model feet.
pub(super) fn curve_from_geom_obj(obj: &GraphObject) -> Option<RawCurve3d> {
    let f = &obj.fields;
    match obj.class_name.as_ref() {
        "GLine" => {
            let origin = f.get("m_origin").and_then(vec3)?;
            let dir = f.get("m_dirVec").and_then(vec3)?;
            let params = f.get("m_endParams").and_then(vec2)?;
            let start_ft = [
                origin[0] + dir[0] * params[0],
                origin[1] + dir[1] * params[0],
                origin[2] + dir[2] * params[0],
            ];
            let end_ft = [
                origin[0] + dir[0] * params[1],
                origin[1] + dir[1] * params[1],
                origin[2] + dir[2] * params[1],
            ];
            let dx = end_ft[0] - start_ft[0];
            let dy = end_ft[1] - start_ft[1];
            let dz = end_ft[2] - start_ft[2];
            if dx * dx + dy * dy + dz * dz <= MIN_CURVE_LEN_SQ_FT {
                return None;
            }
            Some(RawCurve3d::Line { start_ft, end_ft })
        }
        "GArc" => {
            let center_ft = f.get("m_center").and_then(vec3)?;
            let x_vec = f.get("m_xVec").and_then(vec3)?;
            let y_vec = f.get("m_yVec").and_then(vec3)?;
            let radius_ft = f.f64_field("m_radius")?;
            let param_range = f.get("m_endParams").and_then(vec2)?;
            if !radius_ft.is_finite() || radius_ft <= MIN_CURVE_RADIUS_FT {
                return None;
            }
            Some(RawCurve3d::Arc {
                center_ft,
                x_vec,
                y_vec,
                radius_ft,
                param_range,
            })
        }
        "GEllipse" => {
            f.get("m_center").and_then(vec3)?;
            f.get("m_xVec").and_then(vec3)?;
            f.get("m_yVec").and_then(vec3)?;
            let rx_ft = f.f64_field("m_radiusX").or_else(|| f.f64_field("m_radX"))?;
            let ry_ft = f.f64_field("m_radiusY").or_else(|| f.f64_field("m_radY"))?;
            if !rx_ft.is_finite()
                || !ry_ft.is_finite()
                || rx_ft <= MIN_CURVE_RADIUS_FT
                || ry_ft <= MIN_CURVE_RADIUS_FT
            {
                return None;
            }
            Some(RawCurve3d::Ellipse)
        }
        "GHermiteSpline" | "GNurbsCurve" | "GBSpline" => {
            let pts_arr = f
                .array_field("m_points")
                .or_else(|| f.array_field("m_ctrlPoints"))
                .or_else(|| f.array_field("m_fitPoints"))?;
            let mut points_ft = Vec::with_capacity(pts_arr.len().min(MAX_SPLINE_POINTS));
            for item in pts_arr.iter().take(MAX_SPLINE_POINTS) {
                if let Some(p) = vec3(item) {
                    points_ft.push(p);
                }
            }
            (points_ft.len() >= 2).then_some(RawCurve3d::Polyline { points_ft })
        }
        _ => None,
    }
}

/// Extracts plain text, primary font name, and font size in points from a
/// Revit `RtfData.m_arrRtfStream` payload.
pub(super) fn extract_rtf(bytes: &[u8]) -> (Option<String>, Option<String>, Option<f64>) {
    let slice = &bytes[..bytes.len().min(MAX_RTF_BYTES)];
    let slice = match slice.iter().position(|&b| b == 0) {
        Some(end) => &slice[..end],
        None => slice,
    };
    if !slice.starts_with(b"{\\rtf") {
        return (None, None, None);
    }

    let font_name = extract_rtf_font0(slice);
    let mut size_pt: Option<f64> = None;
    let mut out = String::new();
    let mut skip_depth: usize = 0;
    let mut depth: usize = 0;
    let mut skip_chars: usize = 0;
    let mut i = 0;

    while i < slice.len() {
        let b = slice[i];
        match b {
            b'{' => {
                depth = depth.checked_add(1).unwrap_or(depth);
                if skip_depth == 0 {
                    let rest = &slice[i + 1..];
                    if rest.starts_with(b"\\*")
                        || rest.starts_with(b"\\fonttbl")
                        || rest.starts_with(b"\\colortbl")
                        || rest.starts_with(b"\\stylesheet")
                        || rest.starts_with(b"\\info")
                        || rest.starts_with(b"\\listtable")
                        || rest.starts_with(b"\\listoverridetable")
                    {
                        skip_depth = depth;
                    }
                }
                i += 1;
            }
            b'}' => {
                if depth == skip_depth {
                    skip_depth = 0;
                }
                depth = match depth {
                    0 => 0,
                    n => n - 1,
                };
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= slice.len() {
                    break;
                }
                let next = slice[i];
                if next == b'\'' && i + 2 < slice.len() {
                    if skip_depth == 0 && skip_chars == 0 {
                        if let (Some(hi), Some(lo)) =
                            (hex_value(slice[i + 1]), hex_value(slice[i + 2]))
                        {
                            let byte = (hi << 4) | lo;
                            if let Some(ch) = cp1252_char(byte) {
                                out.push(ch);
                            }
                        }
                    } else if let Some(n) = skip_chars.checked_sub(1) {
                        skip_chars = n;
                    }
                    i += 3;
                } else if next == b'\\' || next == b'{' || next == b'}' {
                    if skip_depth == 0 && skip_chars == 0 {
                        out.push(char::from(next));
                    } else if let Some(n) = skip_chars.checked_sub(1) {
                        skip_chars = n;
                    }
                    i += 1;
                } else if next == b'\r' || next == b'\n' {
                    if skip_depth == 0 {
                        out.push('\n');
                    }
                    i += 1;
                } else {
                    let word_start = i;
                    while i < slice.len() && slice[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = &slice[word_start..i];
                    let num_start = i;
                    if i < slice.len() && slice[i] == b'-' {
                        i += 1;
                    }
                    while i < slice.len() && slice[i].is_ascii_digit() {
                        i += 1;
                    }
                    let num = std::str::from_utf8(&slice[num_start..i])
                        .ok()
                        .and_then(|s| s.parse::<i64>().ok());
                    if i < slice.len() && slice[i] == b' ' {
                        i += 1;
                    }
                    if skip_depth == 0 {
                        match word {
                            b"par" | b"line" => out.push('\n'),
                            b"tab" => out.push('\t'),
                            b"fs" => {
                                if let Some(half_pt) = num.filter(|&v| v > 0) {
                                    if size_pt.is_none() {
                                        size_pt =
                                            i32::try_from(half_pt).ok().map(|h| f64::from(h) / 2.0);
                                    }
                                }
                            }
                            b"u" => {
                                if let Some(code) = num {
                                    let u = if code < 0 { code + 65536 } else { code };
                                    if let Ok(u32_val) = u32::try_from(u) {
                                        if let Some(ch) = char::from_u32(u32_val) {
                                            out.push(ch);
                                            skip_chars = 1;
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            b'\r' | b'\n' => {
                i += 1;
            }
            _ => {
                if skip_depth == 0 {
                    if skip_chars > 0 {
                        skip_chars -= 1;
                    } else if b.is_ascii() {
                        out.push(char::from(b));
                    }
                }
                i += 1;
            }
        }
    }

    let trimmed = out.trim_end_matches('\n').to_owned();
    let text = (!trimmed.trim().is_empty()).then_some(trimmed);
    (text, font_name, size_pt)
}

fn extract_rtf_font0(slice: &[u8]) -> Option<String> {
    let key = b"{\\fonttbl";
    let start = slice.windows(key.len()).position(|w| w == key)?;
    let rest = &slice[start + key.len()..];
    let f0 = b"\\f0";
    let fpos = rest.windows(f0.len()).position(|w| w == f0)?;
    let after = &rest[fpos + f0.len()..];
    let semi = after.iter().position(|&b| b == b';')?;
    let entry = std::str::from_utf8(&after[..semi]).ok()?;
    let mut name = entry.trim();
    while name.starts_with('\\') {
        let mut idx = 1_usize;
        for (off, ch) in name[1..].char_indices() {
            if ch.is_whitespace() {
                idx = 1 + off + ch.len_utf8();
                break;
            }
            idx = 1 + off + ch.len_utf8();
        }
        name = name[idx..].trim_start();
    }
    (!name.is_empty()).then(|| name.to_owned())
}

fn cp1252_char(b: u8) -> Option<char> {
    match b {
        0x20..=0x7e | 0xa0..=0xff => Some(char::from(b)),
        0x80 => Some('\u{20ac}'),
        0x91 | 0x92 => Some('\''),
        0x93 | 0x94 => Some('"'),
        0x96 => Some('\u{2013}'),
        0x97 => Some('\u{2014}'),
        _ => None,
    }
}

/// Returns `true` for user-facing `DBView*` classes (excluding types, cutters,
/// previews, and the root project browser view).
#[cfg(test)]
pub(super) fn is_user_view_class(class_name: &str) -> bool {
    class_name.starts_with("DBView")
        && !matches!(
            class_name,
            "DBViewProject"
                | "DBViewInfo"
                | "DBViewInfoForPreview"
                | "DBView3dEnergyAnalysisPreview"
                | "DBViewScheduleData"
                | "DBViewType"
                | "DBViewTypeAreaPlan"
                | "DBViewTypesForNewLevel"
        )
        && !class_name.ends_with("Cutter")
}
