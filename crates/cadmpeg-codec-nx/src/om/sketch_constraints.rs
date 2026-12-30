// SPDX-License-Identifier: Apache-2.0
//! Cross-section decoder for `UGS::CS2_constraint` and `UGS::CS2_dim_constraint`
//! records linked from a `model`-section `UGS::SKETCH_new_sketch` object.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use super::model_objects::{
    parse_model_line, read_list_len, read_model_ref, read_om_scalar, ModelObjectTable, ModelRef,
};

const SKETCH_CONSTRAINTS_MARKER: [u8; 6] = [0xe0, 0x18, 0x01, 0x10, 0x81, 0x01];
const ENT_LIST_MARKER: [u8; 5] = [0xc4, 0x01, 0x0a, 0x81, 0x01];
const ENT_ONE_MARKER: [u8; 4] = [0xc4, 0x01, 0x0a, 0x81];
const OWNER_MARKER: [u8; 5] = [0xe0, 0x38, 0x01, 0x10, 0x81];
const DIM_REF_MARKER: [u8; 4] = [0xc4, 0x01, 0x0a, 0x61];
const CLASS_VERSION_PREFIX: [u8; 3] = [0x04, 0x01, 0xc0];
const DIM_VALUE_PREFIX: [u8; 5] = [0x00, 0x00, 0x80, 0xd8, 0x01];

const AXIS_ALIGN_TOLERANCE: f64 = 1.0e-4;
const MIN_REF_LINE_LENGTH: f64 = 1.0e-9;
const CLASS_TOKEN_SEARCH_WINDOW: usize = 8;

/// Entity geometry class used to validate decoded constraint operand types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeomEntityKind {
    Point,
    Line,
    Circular,
    OtherCurve,
}

/// Operand of a decoded `model` sketch constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolvedConstraintOperand {
    Entity(u32),
    FrameXAxis,
    FrameYAxis,
}

/// Semantic relation decoded from a `UGS::CS2_constraint` or
/// `UGS::CS2_dim_constraint` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResolvedConstraintKind {
    Horizontal(u32),
    Vertical(u32),
    Parallel(u32, u32),
    Perpendicular(u32, u32),
    Collinear(u32, u32),
    Tangent(u32, u32),
    Equal(u32, u32),
    Fixed(u32),
    Radial {
        object_id: u32,
        diameter: bool,
        value: PositiveLength,
    },
    Angle {
        a: ResolvedConstraintOperand,
        b: ResolvedConstraintOperand,
        value: Angle,
    },
}

/// One decoded constraint owned by a `UGS::SKETCH_new_sketch` object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedSketchConstraint {
    pub(crate) object_id: u32,
    pub(crate) source_offset: u64,
    pub(crate) kind: ResolvedConstraintKind,
}

/// Outcome of parsing the constraint list of one `UGS::SKETCH_new_sketch`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ParsedSketchConstraints {
    pub(crate) constraints: Vec<ResolvedSketchConstraint>,
    pub(crate) list_decoded: bool,
    pub(crate) unread_count: usize,
}

enum RefAxis {
    X,
    Y,
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    cadmpeg_core::bytes::find(haystack, needle)
}

fn inc(count: &mut usize) {
    if let Some(next) = count.checked_add(1) {
        *count = next;
    }
}

fn ref_line_axis(
    table: &ModelObjectTable<'_>,
    ref_idx: usize,
    basis: [Vector3; 3],
    length_scale: f64,
) -> Option<RefAxis> {
    let (bytes, _) = table.object(ref_idx)?;
    let ([p1, p2], _) = parse_model_line(bytes, length_scale)?;
    let dir = Vector3::new(p2.x - p1.x, p2.y - p1.y, p2.z - p1.z);
    let len = dir.dot(dir).sqrt();
    if !len.is_finite() || len <= MIN_REF_LINE_LENGTH {
        return None;
    }
    let ux = (dir.dot(basis[0]) / len).abs();
    let vy = (dir.dot(basis[1]) / len).abs();
    let wz = (dir.dot(basis[2]) / len).abs();
    if wz > AXIS_ALIGN_TOLERANCE {
        return None;
    }
    if (ux - 1.0).abs() <= AXIS_ALIGN_TOLERANCE {
        Some(RefAxis::X)
    } else if (vy - 1.0).abs() <= AXIS_ALIGN_TOLERANCE {
        Some(RefAxis::Y)
    } else {
        None
    }
}

fn parse_entity_refs(bytes: &[u8], self_idx: usize) -> Option<Vec<usize>> {
    if let Some(ep) = find_bytes(bytes, &ENT_LIST_MARKER) {
        let mut at = ep.checked_add(ENT_LIST_MARKER.len())?;
        let count = read_list_len(bytes, &mut at)?;
        let mut refs = Vec::with_capacity(count);
        for _ in 0..count {
            match read_model_ref(bytes, &mut at, self_idx)? {
                ModelRef::Index(idx) => refs.push(idx),
                ModelRef::Null => return None,
            }
        }
        return Some(refs);
    }
    if let Some(ep) = find_bytes(bytes, &ENT_ONE_MARKER) {
        let mut at = ep.checked_add(ENT_ONE_MARKER.len())?;
        return match read_model_ref(bytes, &mut at, self_idx)? {
            ModelRef::Index(idx) => Some(vec![idx]),
            ModelRef::Null => None,
        };
    }
    None
}

fn skip_entity_refs_at(bytes: &[u8], at: &mut usize, self_idx: usize) -> Option<()> {
    if let Some(rest) = bytes.get(*at..) {
        if rest.starts_with(&ENT_LIST_MARKER) {
            let mut cur = at.checked_add(ENT_LIST_MARKER.len())?;
            let count = read_list_len(bytes, &mut cur)?;
            for _ in 0..count {
                read_model_ref(bytes, &mut cur, self_idx)?;
            }
            *at = cur;
        } else if rest.starts_with(&ENT_ONE_MARKER) {
            let mut cur = at.checked_add(ENT_ONE_MARKER.len())?;
            read_model_ref(bytes, &mut cur, self_idx)?;
            *at = cur;
        }
    }
    Some(())
}

fn parse_version_tail(bytes: &[u8], self_idx: usize) -> Option<(bool, &[u8])> {
    let op = find_bytes(bytes, &OWNER_MARKER)?;
    let mut at = op.checked_add(OWNER_MARKER.len())?;
    let _owner = read_model_ref(bytes, &mut at, self_idx)?;
    // Some versions place the entity-ref lane immediately after the owner ref.
    skip_entity_refs_at(bytes, &mut at, self_idx)?;
    let is_dim = if bytes.get(at..)?.starts_with(&DIM_REF_MARKER) {
        at = at.checked_add(DIM_REF_MARKER.len())?;
        let _dim = read_model_ref(bytes, &mut at, self_idx)?;
        true
    } else {
        false
    };
    let search_end = at
        .checked_add(CLASS_TOKEN_SEARCH_WINDOW.checked_add(4)?)?
        .min(bytes.len());
    let window = bytes.get(at..search_end)?;
    let rel = find_bytes(window, &CLASS_VERSION_PREFIX)?;
    if rel > CLASS_TOKEN_SEARCH_WINDOW {
        return None;
    }
    let ver_offset = rel.checked_add(CLASS_VERSION_PREFIX.len())?;
    let ver = *window.get(ver_offset)?;
    if !matches!(ver, 0x40 | 0x43 | 0x45) {
        return None;
    }
    let after = bytes.get(at.checked_add(ver_offset)?.checked_add(1)?..)?;
    Some((is_dim, after))
}

fn parse_geo_code(after: &[u8]) -> Option<(u8, u8)> {
    if after.starts_with(&[0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x01])
        || after.starts_with(&[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01, 0x01])
    {
        return Some((*after.get(8)?, *after.get(9)?));
    }
    if after.starts_with(&[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x01])
        || after.starts_with(&[0x04, 0x00, 0x65, 0x02, 0x00, 0x00, 0x01])
    {
        return Some((*after.get(7)?, *after.get(8)?));
    }
    None
}

enum ConstraintOutcome {
    Decoded(ResolvedConstraintKind),
    /// Internal vertex-to-curve topology binding or fixed sketch reference axis.
    Internal,
    Unread,
}

fn decode_geo_constraint(
    table: &ModelObjectTable<'_>,
    refs: &[usize],
    code: (u8, u8),
    basis: [Vector3; 3],
    ref_entities: &BTreeSet<usize>,
    geom_entities: &BTreeMap<usize, (u32, GeomEntityKind)>,
    length_scale: f64,
) -> ConstraintOutcome {
    match (code, refs) {
        // Internal endpoint (0x0a, 0x01) and arc-center (0x07, 0x01) vertex bindings.
        ((0x0a | 0x07, 0x01), [_, _]) => ConstraintOutcome::Internal,
        ((0x13, 0x01), [r]) => {
            if ref_entities.contains(r) {
                ConstraintOutcome::Internal
            } else if let Some(&(oid, _)) = geom_entities.get(r) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Fixed(oid))
            } else {
                ConstraintOutcome::Unread
            }
        }
        ((0x13, 0x02), [r]) if ref_entities.contains(r) => ConstraintOutcome::Internal,
        ((0x05, 0x03 | 0x04), [a, b]) => {
            let want_x = code.1 == 0x03;
            let pair = if ref_entities.contains(a) {
                Some((*a, *b))
            } else if ref_entities.contains(b) {
                Some((*b, *a))
            } else {
                None
            };
            let Some((ref_idx, ent_idx)) = pair else {
                return ConstraintOutcome::Unread;
            };
            let Some(&(oid, GeomEntityKind::Line)) = geom_entities.get(&ent_idx) else {
                return ConstraintOutcome::Unread;
            };
            match (want_x, ref_line_axis(table, ref_idx, basis, length_scale)) {
                (true, Some(RefAxis::X)) => {
                    ConstraintOutcome::Decoded(ResolvedConstraintKind::Horizontal(oid))
                }
                (false, Some(RefAxis::Y)) => {
                    ConstraintOutcome::Decoded(ResolvedConstraintKind::Vertical(oid))
                }
                _ => ConstraintOutcome::Unread,
            }
        }
        ((0x05, 0x05) | (0x06, 0x06) | (0x0a, 0x07), [a, b]) if a != b => {
            let (Some(&(oa, GeomEntityKind::Line)), Some(&(ob, GeomEntityKind::Line))) =
                (geom_entities.get(a), geom_entities.get(b))
            else {
                return ConstraintOutcome::Unread;
            };
            let kind = match code {
                (0x05, 0x05) => ResolvedConstraintKind::Parallel(oa, ob),
                (0x06, 0x06) => ResolvedConstraintKind::Perpendicular(oa, ob),
                _ => ResolvedConstraintKind::Collinear(oa, ob),
            };
            ConstraintOutcome::Decoded(kind)
        }
        ((0x0b, 0x11), [a, b]) if a != b => {
            let (Some(&(oa, ka)), Some(&(ob, kb))) = (geom_entities.get(a), geom_entities.get(b))
            else {
                return ConstraintOutcome::Unread;
            };
            if matches!(ka, GeomEntityKind::Point) || matches!(kb, GeomEntityKind::Point) {
                return ConstraintOutcome::Unread;
            }
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Tangent(oa, ob))
        }
        ((0x11, 0x09), [a, b]) if a != b => {
            let (Some(&(oa, ka)), Some(&(ob, kb))) = (geom_entities.get(a), geom_entities.get(b))
            else {
                return ConstraintOutcome::Unread;
            };
            if matches!(
                (ka, kb),
                (GeomEntityKind::Line, GeomEntityKind::Line)
                    | (GeomEntityKind::Circular, GeomEntityKind::Circular)
            ) {
                ConstraintOutcome::Decoded(ResolvedConstraintKind::Equal(oa, ob))
            } else {
                ConstraintOutcome::Unread
            }
        }
        _ => ConstraintOutcome::Unread,
    }
}

fn resolve_angle_operand(
    table: &ModelObjectTable<'_>,
    idx: usize,
    basis: [Vector3; 3],
    ref_entities: &BTreeSet<usize>,
    geom_entities: &BTreeMap<usize, (u32, GeomEntityKind)>,
    length_scale: f64,
) -> Option<ResolvedConstraintOperand> {
    if let Some(&(oid, GeomEntityKind::Line)) = geom_entities.get(&idx) {
        return Some(ResolvedConstraintOperand::Entity(oid));
    }
    if ref_entities.contains(&idx) {
        return match ref_line_axis(table, idx, basis, length_scale)? {
            RefAxis::X => Some(ResolvedConstraintOperand::FrameXAxis),
            RefAxis::Y => Some(ResolvedConstraintOperand::FrameYAxis),
        };
    }
    None
}

fn decode_dim_constraint(
    table: &ModelObjectTable<'_>,
    refs: &[usize],
    after: &[u8],
    basis: [Vector3; 3],
    ref_entities: &BTreeSet<usize>,
    geom_entities: &BTreeMap<usize, (u32, GeomEntityKind)>,
    length_scale: f64,
) -> ConstraintOutcome {
    let Some(rest) = after.strip_prefix(&DIM_VALUE_PREFIX) else {
        return ConstraintOutcome::Unread;
    };
    let mut at = 0_usize;
    let Some(raw_value) = read_om_scalar(rest, &mut at) else {
        return ConstraintOutcome::Unread;
    };
    let Some(tail_end) = at.checked_add(4) else {
        return ConstraintOutcome::Unread;
    };
    let Some(tail) = rest.get(at..tail_end) else {
        return ConstraintOutcome::Unread;
    };
    let code = (tail[2], tail[3]);
    match (code, refs) {
        ((0x01, 0x08) | (0x08, 0x12), [r]) => {
            let Some(&(object_id, GeomEntityKind::Circular)) = geom_entities.get(r) else {
                return ConstraintOutcome::Unread;
            };
            let Some(value) = PositiveLength::new(raw_value * length_scale) else {
                return ConstraintOutcome::Unread;
            };
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Radial {
                object_id,
                diameter: false,
                value,
            })
        }
        ((0x01, 0x09) | (0x09, 0x13), [r]) => {
            let Some(&(object_id, GeomEntityKind::Circular)) = geom_entities.get(r) else {
                return ConstraintOutcome::Unread;
            };
            let Some(value) = PositiveLength::new(raw_value * length_scale) else {
                return ConstraintOutcome::Unread;
            };
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Radial {
                object_id,
                diameter: true,
                value,
            })
        }
        ((0x01, 0x04) | (0x04, 0x18), [a, b]) if a != b => {
            let Some(op_a) =
                resolve_angle_operand(table, *a, basis, ref_entities, geom_entities, length_scale)
            else {
                return ConstraintOutcome::Unread;
            };
            let Some(op_b) =
                resolve_angle_operand(table, *b, basis, ref_entities, geom_entities, length_scale)
            else {
                return ConstraintOutcome::Unread;
            };
            if matches!(
                (op_a, op_b),
                (
                    ResolvedConstraintOperand::FrameXAxis | ResolvedConstraintOperand::FrameYAxis,
                    ResolvedConstraintOperand::FrameXAxis | ResolvedConstraintOperand::FrameYAxis
                )
            ) {
                return ConstraintOutcome::Unread;
            }
            let Some(value) = Angle::new(raw_value.to_radians()) else {
                return ConstraintOutcome::Unread;
            };
            ConstraintOutcome::Decoded(ResolvedConstraintKind::Angle {
                a: op_a,
                b: op_b,
                value,
            })
        }
        _ => ConstraintOutcome::Unread,
    }
}

/// Parses the constraint list of one `UGS::SKETCH_new_sketch` object.
pub(super) fn parse_sketch_constraints(
    table: &ModelObjectTable<'_>,
    sketch_index: usize,
    sketch_bytes: &[u8],
    basis: [Vector3; 3],
    ref_entities: &BTreeSet<usize>,
    geom_entities: &BTreeMap<usize, (u32, GeomEntityKind)>,
    length_scale: f64,
) -> ParsedSketchConstraints {
    let mut parsed = ParsedSketchConstraints::default();
    let Some(cp) = find_bytes(sketch_bytes, &SKETCH_CONSTRAINTS_MARKER) else {
        return parsed;
    };
    let Some(mut at) = cp.checked_add(SKETCH_CONSTRAINTS_MARKER.len()) else {
        return parsed;
    };
    let count = if sketch_bytes.get(at) == Some(&0x01) {
        0_usize
    } else {
        let Some(len) = read_list_len(sketch_bytes, &mut at) else {
            return parsed;
        };
        len
    };
    let mut seen = BTreeSet::new();
    let mut list_ok = true;
    for _ in 0..count {
        let target = match read_model_ref(sketch_bytes, &mut at, sketch_index) {
            Some(ModelRef::Index(idx)) => idx,
            Some(ModelRef::Null) => continue,
            None => {
                list_ok = false;
                break;
            }
        };
        if !seen.insert(target) {
            continue;
        }
        let Some((bytes, source_offset)) = table.object(target) else {
            inc(&mut parsed.unread_count);
            continue;
        };
        let Some(object_id) = table.object_id(target) else {
            inc(&mut parsed.unread_count);
            continue;
        };
        let (Some(refs), Some((is_dim, after))) = (
            parse_entity_refs(bytes, target),
            parse_version_tail(bytes, target),
        ) else {
            inc(&mut parsed.unread_count);
            continue;
        };
        let outcome = if is_dim {
            decode_dim_constraint(
                table,
                &refs,
                after,
                basis,
                ref_entities,
                geom_entities,
                length_scale,
            )
        } else if let Some(code) = parse_geo_code(after) {
            decode_geo_constraint(
                table,
                &refs,
                code,
                basis,
                ref_entities,
                geom_entities,
                length_scale,
            )
        } else {
            ConstraintOutcome::Unread
        };
        match outcome {
            ConstraintOutcome::Decoded(kind) => parsed.constraints.push(ResolvedSketchConstraint {
                object_id,
                source_offset,
                kind,
            }),
            ConstraintOutcome::Internal => {}
            ConstraintOutcome::Unread => inc(&mut parsed.unread_count),
        }
    }
    parsed.list_decoded = list_ok;
    parsed
}

#[cfg(test)]
mod tests;
