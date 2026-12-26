// SPDX-License-Identifier: Apache-2.0
//! Cross-section OM decoders for `HOLE` (`SIMPLE HOLE`, `HOLE PACKAGE`,
//! `CBORE_HOLE`, `CSUNK_HOLE`) and `Pattern Feature` / `Pattern Geometry`
//! operations.

use cadmpeg_core::bytes::find;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::{
    iter_payload_refs, read_nullable_payload_ref, resolve_constant_scalar, resolve_expression_name,
    resolve_unique_model, NullablePayloadRef, ORTHONORMAL_TOLERANCE, STD_FEATURE_HEADER,
};
use crate::om::model_objects::{
    parse_axis_object, parse_direction_vector, parse_model_point, ExpressionObjectTable,
    ExtLinkTable, ModelObjectTable,
};
use crate::om::reference_index::PayloadIndexToken;

const HOLE_ANCHOR_TAIL: [u8; 5] = [0x01, 0x00, 0x00, 0x01, 0x00];
const LINEAR_DIR_ANCHOR: [u8; 4] = [0xff, 0x00, 0x00, 0x01];
const INTEGER_COUNT_TOLERANCE: f64 = 1.0e-6;

/// Parametric shape and extent expressions decoded from an NX hole OM record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedHoleShape {
    /// Simple blind hole: bore diameter, depth, and optional drill tip angle.
    SimpleBlind {
        diameter_expression: String,
        depth_expression: String,
        tip_angle_expression: Option<String>,
    },
    /// Simple through or until-selected hole.
    SimpleOpen {
        diameter_expression: String,
        tip_angle_expression: Option<String>,
        through: bool,
    },
    /// Counterbored or countersunk blind hole. `head_second_expression` is
    /// counterbore depth (length) or countersink included angle (angle).
    HeadedBlind {
        diameter_expression: String,
        head_diameter_expression: String,
        depth_expression: String,
        head_second_expression: String,
        tip_angle_expression: Option<String>,
    },
    /// Counterbored or countersunk through or until-selected hole.
    HeadedOpen {
        diameter_expression: String,
        head_diameter_expression: String,
        head_second_expression: String,
        tip_angle_expression: Option<String>,
        through: bool,
    },
}

/// Cross-section OM operands resolved for a `SIMPLE HOLE`, `HOLE PACKAGE`,
/// `CBORE_HOLE`, or `CSUNK_HOLE` operation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedHole {
    pub(crate) shape: ResolvedHoleShape,
    /// Direct position and axis direction `(origin_mm, unit_direction)` when
    /// encoded inline as 6 unnamed constant scalar expressions.
    pub(crate) direct_placement: Option<(FinitePoint3, UnitVector3)>,
    /// Package placement points (in mm) resolved from `UGS::POINT` objects in
    /// the `HOLE PACKAGE` header.
    pub(crate) package_points: Vec<FinitePoint3>,
}

/// One linear run of a decoded `Pattern Feature` or `Pattern Geometry`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedLinearRun {
    pub(crate) count: u32,
    pub(crate) pitch_expression: String,
    pub(crate) direction: Option<UnitVector3>,
}

/// Cross-section OM layout resolved for a `Pattern Feature` or `Pattern Geometry`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResolvedPattern {
    Linear {
        first: ResolvedLinearRun,
        second: Option<ResolvedLinearRun>,
    },
    Circular {
        axis: AxisValue,
        count: u32,
        pitch_angle_expression: String,
        radial: Option<(u32, String)>,
    },
}

fn scale_point(point: FinitePoint3, scale: f64) -> Option<FinitePoint3> {
    let raw = point.get();
    FinitePoint3::new(Point3::new(raw.x * scale, raw.y * scale, raw.z * scale))
}

fn skip_hole_depth_tag(bytes: &[u8], at: &mut usize) -> Option<()> {
    let b0 = *bytes.get(*at)?;
    match b0 {
        0x00..=0x7f => {
            *at += 1;
            Some(())
        }
        0x80..=0x8f => {
            bytes.get(*at + 1)?;
            *at += 2;
            Some(())
        }
        0x90 => {
            bytes.get(*at + 2)?;
            *at += 3;
            Some(())
        }
        _ => None,
    }
}

/// Locates `ff (01|02) 02 <ext_code: 01..=06> 01 00 00 01 00` inside a hole
/// payload and returns `(anchor_start, ext_code, payload_after_anchor)`.
fn find_hole_anchor(payload: &[u8]) -> Option<(usize, u8, usize)> {
    let mut scan = 0;
    while scan + 9 <= payload.len() {
        let rel = find(&payload[scan..], &HOLE_ANCHOR_TAIL)?;
        let tail_at = scan + rel;
        if tail_at >= 4
            && payload[tail_at - 4] == 0xff
            && matches!(payload[tail_at - 3], 0x01 | 0x02)
            && payload[tail_at - 2] == 0x02
            && (1..=6).contains(&payload[tail_at - 1])
        {
            return Some((
                tail_at - 4,
                payload[tail_at - 1],
                tail_at + HOLE_ANCHOR_TAIL.len(),
            ));
        }
        scan = tail_at + 1;
    }
    None
}

/// Decodes hole diameter, depth, counterbore/countersink head dimensions,
/// drill point tip angle, extent mode, and direct/package positions from a
/// `SIMPLE HOLE`, `HOLE PACKAGE`, `CBORE_HOLE`, or `CSUNK_HOLE` payload.
pub(crate) fn parse_hole_construction(
    payload: &[u8],
    label: &str,
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
    length_scale: f64,
) -> Option<ResolvedHole> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    let (anchor_start, ext_code, mut at) = find_hole_anchor(payload)?;

    // Read 6 position/direction slots (either 6 constant scalars or 6 nulls).
    let mut pos_scalars = [0.0; 6];
    let mut all_scalars = true;
    for dst in &mut pos_scalars {
        match read_nullable_payload_ref(payload, &mut at)? {
            NullablePayloadRef::Ref(tok) => {
                if let Some(val) = resolve_constant_scalar(tok.value(), ext_links, exp_tables) {
                    *dst = val;
                } else {
                    all_scalars = false;
                }
            }
            NullablePayloadRef::Null => {
                all_scalars = false;
            }
        }
    }

    let direct_placement = if all_scalars {
        let dir_vec = Vector3::new(pos_scalars[3], pos_scalars[4], pos_scalars[5]);
        if (dir_vec.dot(dir_vec).sqrt() - 1.0).abs() <= ORTHONORMAL_TOLERANCE {
            let origin = FinitePoint3::new(Point3::new(
                pos_scalars[0] * length_scale,
                pos_scalars[1] * length_scale,
                pos_scalars[2] * length_scale,
            ));
            let dir = UnitVector3::normalized(dir_vec);
            origin.zip(dir)
        } else {
            None
        }
    } else {
        None
    };

    let mut package_points = Vec::new();
    if direct_placement.is_none() && label == "HOLE PACKAGE" {
        for (_, token) in iter_payload_refs(&payload[..anchor_start]) {
            let Some(link) = ext_links.get(token.value()) else {
                continue;
            };
            if let Some(pt) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
                let (bytes, _) = table.object(idx)?;
                parse_model_point(bytes)
            })
            .and_then(|pt| scale_point(pt, length_scale))
            {
                if !package_points.contains(&pt) {
                    package_points.push(pt);
                }
            }
        }
    }

    let resolve_exp = |tok: PayloadIndexToken| {
        resolve_expression_name(tok.value(), ext_links, exp_tables).map(str::to_owned)
    };

    let dia_tok = PayloadIndexToken::read(payload.get(at..)?)?;
    at += dia_tok.raw().len();
    let diameter_expression = resolve_exp(dia_tok)?;

    let shape = if ext_code == 1 {
        // Blind hole: either 3 refs (`dia, depth, tip_angle`) or 5 refs
        // (`dia, head_dia, depth, head_second, tip_angle`).
        let r2 = PayloadIndexToken::read(payload.get(at..)?)?;
        at += r2.raw().len();
        let e2 = resolve_exp(r2)?;
        let r3 = PayloadIndexToken::read(payload.get(at..)?)?;
        at += r3.raw().len();
        let e3 = resolve_exp(r3)?;
        if let Some(r4) = PayloadIndexToken::read(payload.get(at..).unwrap_or(&[])) {
            let at4 = at + r4.raw().len();
            let e4 = resolve_exp(r4)?;
            let e5 =
                PayloadIndexToken::read(payload.get(at4..).unwrap_or(&[])).and_then(resolve_exp);
            ResolvedHoleShape::HeadedBlind {
                diameter_expression,
                head_diameter_expression: e2,
                depth_expression: e3,
                head_second_expression: e4,
                tip_angle_expression: e5,
            }
        } else {
            ResolvedHoleShape::SimpleBlind {
                diameter_expression,
                depth_expression: e2,
                tip_angle_expression: Some(e3),
            }
        }
    } else if matches!(ext_code, 2..=4) {
        let through = ext_code != 2;
        if let Some(r2) = PayloadIndexToken::read(payload.get(at..).unwrap_or(&[])) {
            // Headed non-blind: `dia, head_dia, <tag>, head_second, tip_angle`.
            at += r2.raw().len();
            let head_diameter_expression = resolve_exp(r2)?;
            skip_hole_depth_tag(payload, &mut at)?;
            let r3 = PayloadIndexToken::read(payload.get(at..)?)?;
            at += r3.raw().len();
            let head_second_expression = resolve_exp(r3)?;
            let tip_angle_expression =
                PayloadIndexToken::read(payload.get(at..).unwrap_or(&[])).and_then(resolve_exp);
            ResolvedHoleShape::HeadedOpen {
                diameter_expression,
                head_diameter_expression,
                head_second_expression,
                tip_angle_expression,
                through,
            }
        } else {
            // Simple non-blind: `dia, <tag>, tip_angle`.
            skip_hole_depth_tag(payload, &mut at)?;
            let tip_angle_expression =
                PayloadIndexToken::read(payload.get(at..).unwrap_or(&[])).and_then(resolve_exp);
            ResolvedHoleShape::SimpleOpen {
                diameter_expression,
                tip_angle_expression,
                through,
            }
        }
    } else {
        return None;
    };

    Some(ResolvedHole {
        shape,
        direct_placement,
        package_points,
    })
}

fn resolve_named_count(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<u32> {
    let link = ext_links.get(ref_index)?;
    let mut found = None;
    for table in exp_tables {
        let Some(idx) = table.index_by_oid(link.object_id) else {
            continue;
        };
        if let Some(val) = table.named_expression_scalar(idx) {
            if found.is_some() {
                return None;
            }
            found = Some(val);
        }
    }
    let val = found?;
    if !val.is_finite() || val < 1.0 || val > f64::from(u32::MAX) {
        return None;
    }
    let rounded = val.round();
    if (val - rounded).abs() > INTEGER_COUNT_TOLERANCE {
        return None;
    }
    format!("{rounded:.0}").parse::<u32>().ok()
}

/// Reads one pattern run header:
/// `<cls> <count_ref> ff 00 [ff] (01|02) <pitch_ref> <aux_or_span_ref> [<span_ref>]`.
fn read_linear_run_block(
    payload: &[u8],
    at: &mut usize,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<(u32, String)> {
    // Skip `<cls>`.
    *at = at.checked_add(1)?;
    let count_tok = PayloadIndexToken::read(payload.get(*at..)?)?;
    *at += count_tok.raw().len();
    if payload.get(*at..*at + 2) != Some(&[0xff, 0x00]) {
        return None;
    }
    *at += 2;
    if payload.get(*at) == Some(&0xff) {
        *at += 1;
    }
    if !matches!(payload.get(*at), Some(0x01 | 0x02)) {
        return None;
    }
    *at += 1;
    let pitch_tok = PayloadIndexToken::read(payload.get(*at..)?)?;
    *at += pitch_tok.raw().len();
    let span_tok = PayloadIndexToken::read(payload.get(*at..)?)?;
    *at += span_tok.raw().len();

    let count = resolve_named_count(count_tok.value(), ext_links, exp_tables)?;
    let pitch = resolve_expression_name(pitch_tok.value(), ext_links, exp_tables)?.to_owned();
    Some((count, pitch))
}

/// Decodes a linear or circular layout from a `Pattern Feature` or
/// `Pattern Geometry` operation payload.
pub(crate) fn parse_pattern_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
    length_scale: f64,
) -> Option<ResolvedPattern> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    let window = &payload[..payload.len().min(200)];
    if let Some(linear) = parse_linear_pattern(window, ext_links, model_tables, exp_tables) {
        return Some(linear);
    }
    parse_circular_pattern(window, ext_links, model_tables, exp_tables, length_scale)
}

fn parse_linear_pattern(
    window: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedPattern> {
    let end = window.len().checked_sub(24)?;
    for start in 12..end {
        let mut at = start;
        let Some((count1, pitch1)) = read_linear_run_block(window, &mut at, ext_links, exp_tables)
        else {
            continue;
        };
        let Some((count2, pitch2)) = read_linear_run_block(window, &mut at, ext_links, exp_tables)
        else {
            continue;
        };
        if window.get(at) != Some(&0xff) {
            continue;
        }
        // Skip `ff <dir_cls> <angle_ref> <ref_dir_ref> ff 00 00 01 <dir1_ref> (<dir2_ref>|ff)`.
        at += 2;
        let Some(angle_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += angle_tok.raw().len();
        let Some(ref_dir_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += ref_dir_tok.raw().len();
        if window.get(at..at + LINEAR_DIR_ANCHOR.len()) != Some(&LINEAR_DIR_ANCHOR) {
            continue;
        }
        at += LINEAR_DIR_ANCHOR.len();
        let dir1_ref = read_nullable_payload_ref(window, &mut at)?;
        let dir2_ref = read_nullable_payload_ref(window, &mut at)?;

        let resolve_dir = |r: NullablePayloadRef| match r {
            NullablePayloadRef::Null => None,
            NullablePayloadRef::Ref(tok) => {
                let link = ext_links.get(tok.value())?;
                resolve_unique_model(model_tables, link.object_id, |table, idx| {
                    let (bytes, _) = table.object(idx)?;
                    parse_direction_vector(bytes)
                })
            }
        };
        let dir1 = resolve_dir(dir1_ref)?;
        let dir2 = resolve_dir(dir2_ref);
        if count1 < 2 {
            continue;
        }
        let second = (count2 >= 2).then_some(ResolvedLinearRun {
            count: count2,
            pitch_expression: pitch2,
            direction: dir2,
        });
        return Some(ResolvedPattern::Linear {
            first: ResolvedLinearRun {
                count: count1,
                pitch_expression: pitch1,
                direction: Some(dir1),
            },
            second,
        });
    }
    None
}

fn parse_circular_pattern(
    window: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
    length_scale: f64,
) -> Option<ResolvedPattern> {
    let end = window.len().checked_sub(24)?;
    for start in 12..end {
        let mut at = start + 1;
        let Some(count_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += count_tok.raw().len();
        if window.get(at..at + 2) != Some(&[0xff, 0x00]) {
            continue;
        }
        at += 2;
        if window.get(at) == Some(&0xff) {
            at += 1;
        }
        if !matches!(window.get(at), Some(0x01 | 0x02)) {
            continue;
        }
        at += 1;
        let Some(pitch_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += pitch_tok.raw().len();
        let Some(rad_aux_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += rad_aux_tok.raw().len();
        let Some(span_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += span_tok.raw().len();
        if window.get(at) != Some(&0x01) {
            continue;
        }
        at += 1;
        let Some((rad_count, rad_pitch)) =
            read_linear_run_block(window, &mut at, ext_links, exp_tables)
        else {
            continue;
        };
        if window.get(at) != Some(&0xff) {
            continue;
        }
        // Skip `ff <axis_cls> <offset_angle_ref> <ref_dir_ref> ff 00 00 <axis_ref>`.
        at += 2;
        let Some(off_ang_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += off_ang_tok.raw().len();
        let Some(ref_dir_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        at += ref_dir_tok.raw().len();
        if window.get(at..at + 2) != Some(&[0xff, 0x00]) {
            continue;
        }
        at += 2;
        if window.get(at) == Some(&0x00) {
            at += 1;
        }
        let Some(axis_tok) = PayloadIndexToken::read(window.get(at..).unwrap_or(&[])) else {
            continue;
        };
        let Some(axis_link) = ext_links.get(axis_tok.value()) else {
            continue;
        };
        let Some(mut axis) =
            resolve_unique_model(model_tables, axis_link.object_id, |table, idx| {
                let (bytes, _) = table.object(idx)?;
                parse_axis_object(bytes)
            })
        else {
            continue;
        };
        axis.origin = scale_point(axis.origin, length_scale)?;
        let Some(count) = resolve_named_count(count_tok.value(), ext_links, exp_tables) else {
            continue;
        };
        if count < 2 {
            continue;
        }
        let Some(pitch_angle_expression) =
            resolve_expression_name(pitch_tok.value(), ext_links, exp_tables).map(str::to_owned)
        else {
            continue;
        };
        let radial = (rad_count >= 2).then_some((rad_count, rad_pitch));
        return Some(ResolvedPattern::Circular {
            axis,
            count,
            pitch_angle_expression,
            radial,
        });
    }
    None
}
