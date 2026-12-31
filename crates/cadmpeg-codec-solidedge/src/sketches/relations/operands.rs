// SPDX-License-Identifier: Apache-2.0
//! The operands of the point, alignment, orientation and pair relations, by
//! class and record length (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use super::geometric::{COLINEAR_CLASS, CONCENTRIC_CLASS};
use super::projected;
use super::{aligned_to_x, point_selector, RelationCtx, SEL_CENTER};
use crate::layout::{
    align_2d, keypoint_2d, numbered_align_2d, numbered_point_on_2d, numbered_point_on_2d_padded,
    numbered_points_2d, numbered_points_2d_padded, orientation_2d, pair_relation_2d,
    plain_orientation_2d, plain_orientation_2d_marked, plain_pair_2d, point_on_2d,
};
use crate::sketches::HOLE_2D_CLASS;

const UNEXPECTED_LENGTH: &str = "unexpected record length";
const UNEXPECTED_LAYOUT: &str = "unexpected record layout";

/// The nonzero value of the last word of an 18-byte orientation record (§5.5).
const ORIENTATION_MARK: u32 = 4;

pub(super) type Operands<T> = Result<T, &'static str>;

/// The record form that gives the operands.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    Full,
    /// A shorter record of an older save. It states a relation only where the
    /// saved geometry has it.
    Short,
}

/// Two curve points, each a curve and a keypoint selector.
pub(super) struct PointPair {
    pub(super) points: [(u32, u32); 2],
    pub(super) form: Form,
}

pub(super) struct PointOnCurve {
    pub(super) owner: u32,
    pub(super) selector: u32,
    pub(super) curve: u32,
    pub(super) form: Form,
}

pub(super) struct Orientation {
    pub(super) line: u32,
    pub(super) form: Form,
}

pub(super) struct CurvePair {
    pub(super) first: u32,
    pub(super) second: u32,
    pub(super) form: Form,
}

fn word(bytes: &[u8], at: usize) -> Operands<u32> {
    View::u32_le_at(bytes, at).ok_or(UNEXPECTED_LENGTH)
}

fn zeros_from(bytes: &[u8], at: usize) -> Operands<()> {
    bytes
        .get(at..)
        .is_some_and(|tail| tail.iter().all(|byte| *byte == 0))
        .then_some(())
        .ok_or(UNEXPECTED_LAYOUT)
}

/// Tests the operands of a shorter record: at least one is a curve of the
/// sketch, and each other one is a topology proxy whose curve reads.
fn stated_operands(rctx: &RelationCtx<'_, '_>, ids: &[u32]) -> Operands<()> {
    let in_sketch = |id: &u32| rctx.sketch.curves.contains_key(id);
    let reads = |id: &u32| in_sketch(id) || projected::embedded_curve(rctx, *id).is_some();
    (ids.iter().any(in_sketch) && ids.iter().all(reads))
        .then_some(())
        .ok_or_else(|| rctx.missing_operand_reason(ids))
}

/// The selector of the point that `number` names on the curve of the sketch or
/// of the topology proxy `member`.
fn numbered_selector(rctx: &RelationCtx<'_, '_>, member: u32, number: u32) -> Operands<u32> {
    let selector = match rctx.sketch.curves.get(&member) {
        Some((_, PlanarCurve::Point(_))) => (number == 0
            && rctx
                .cluster
                .object_of_class(rctx.types, member, HOLE_2D_CLASS)
                .is_some())
        .then_some(SEL_CENTER),
        Some((_, curve)) => point_selector(curve, number),
        None => {
            projected::embedded_curve(rctx, member).and_then(|curve| point_selector(&curve, number))
        }
    };
    selector.ok_or("point number not known for the curve")
}

fn distinct(points: [(u32, u32); 2]) -> Operands<PointPair> {
    let [first, second] = points;
    if first == second {
        return Err("self-referencing keypoint");
    }
    Ok(PointPair {
        points,
        form: Form::Short,
    })
}

fn numbered_points(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Operands<PointPair> {
    let first = word(bytes, numbered_points_2d::FIRST)?;
    let second = word(bytes, numbered_points_2d::SECOND)?;
    let first_number = word(bytes, numbered_points_2d::FIRST_NUMBER)?;
    let second_number = word(bytes, numbered_points_2d::SECOND_NUMBER)?;
    zeros_from(bytes, numbered_points_2d::TAIL)?;
    stated_operands(rctx, &[first, second])?;
    distinct([
        (first, numbered_selector(rctx, first, first_number)?),
        (second, numbered_selector(rctx, second, second_number)?),
    ])
}

fn numbered_align(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Operands<PointPair> {
    let first = word(bytes, numbered_align_2d::FIRST)?;
    let second = word(bytes, numbered_align_2d::SECOND)?;
    stated_operands(rctx, &[first, second])?;
    let point = |member, [number_at, repeat_at]: [usize; 2], selector| -> Operands<(u32, u32)> {
        let number = word(bytes, number_at)?;
        let repeat = word(bytes, repeat_at)?;
        let named = numbered_selector(rctx, member, number)?;
        if repeat != number || word(bytes, selector)? != named {
            return Err("point number and selector do not agree");
        }
        Ok((member, named))
    };
    distinct([
        point(
            first,
            [
                numbered_align_2d::FIRST_NUMBER,
                numbered_align_2d::FIRST_NUMBER_REPEAT,
            ],
            numbered_align_2d::FIRST_SELECTOR,
        )?,
        point(
            second,
            [
                numbered_align_2d::SECOND_NUMBER,
                numbered_align_2d::SECOND_NUMBER_REPEAT,
            ],
            numbered_align_2d::SECOND_SELECTOR,
        )?,
    ])
}

pub(super) fn keypoint(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Operands<PointPair> {
    match bytes.len() {
        keypoint_2d::LEN => {
            let first = word(bytes, keypoint_2d::FIRST)?;
            let second = word(bytes, keypoint_2d::SECOND)?;
            Ok(PointPair {
                points: [
                    (first, word(bytes, keypoint_2d::FIRST_SELECTOR)?),
                    (second, word(bytes, keypoint_2d::SECOND_SELECTOR)?),
                ],
                form: Form::Full,
            })
        }
        numbered_points_2d::LEN | numbered_points_2d_padded::LEN => numbered_points(rctx, bytes),
        _ => Err(UNEXPECTED_LENGTH),
    }
}

pub(super) fn align(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Operands<PointPair> {
    match bytes.len() {
        align_2d::LEN => {
            let first = word(bytes, align_2d::FIRST)?;
            let second = word(bytes, align_2d::SECOND)?;
            if word(bytes, align_2d::REF_WORD)? != 0 {
                return Err("non-zero reference word");
            }
            along_sketch_x(bytes, align_2d::DIR_X, align_2d::DIR_Y)?;
            Ok(PointPair {
                points: [
                    (first, word(bytes, align_2d::FIRST_SELECTOR)?),
                    (second, word(bytes, align_2d::SECOND_SELECTOR)?),
                ],
                form: Form::Full,
            })
        }
        numbered_align_2d::LEN => numbered_align(rctx, bytes),
        numbered_points_2d::LEN | numbered_points_2d_padded::LEN => numbered_points(rctx, bytes),
        _ => Err(UNEXPECTED_LENGTH),
    }
}

pub(super) fn point_on(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Operands<PointOnCurve> {
    match bytes.len() {
        point_on_2d::LEN => Ok(PointOnCurve {
            owner: word(bytes, point_on_2d::POINT_OWNER)?,
            selector: word(bytes, point_on_2d::POINT_SELECTOR)?,
            curve: word(bytes, point_on_2d::CURVE)?,
            form: Form::Full,
        }),
        numbered_point_on_2d::LEN | numbered_point_on_2d_padded::LEN => {
            let owner = word(bytes, numbered_point_on_2d::POINT_OWNER)?;
            let curve = word(bytes, numbered_point_on_2d::CURVE)?;
            let number = word(bytes, numbered_point_on_2d::POINT_NUMBER)?;
            zeros_from(bytes, numbered_point_on_2d::TAIL)?;
            stated_operands(rctx, &[owner, curve])?;
            if owner == curve {
                return Err("self-referencing keypoint");
            }
            Ok(PointOnCurve {
                owner,
                selector: numbered_selector(rctx, owner, number)?,
                curve,
                form: Form::Short,
            })
        }
        _ => Err(UNEXPECTED_LENGTH),
    }
}

pub(super) fn orientation(rctx: &RelationCtx<'_, '_>, bytes: &[u8]) -> Operands<Orientation> {
    let line = match bytes.len() {
        orientation_2d::LEN => {
            if word(bytes, orientation_2d::REF_ENTITY)? != 0 {
                return Err("non-zero reference entity");
            }
            along_sketch_x(bytes, orientation_2d::DIR_X, orientation_2d::DIR_Y)?;
            return Ok(Orientation {
                line: word(bytes, orientation_2d::ENTITY)?,
                form: Form::Full,
            });
        }
        plain_orientation_2d::LEN => {
            zeros_from(bytes, plain_orientation_2d::TAIL)?;
            word(bytes, plain_orientation_2d::ENTITY)?
        }
        plain_orientation_2d_marked::LEN => {
            let gap = plain_orientation_2d_marked::ZEROS..plain_orientation_2d_marked::MARK;
            let mark = word(bytes, plain_orientation_2d_marked::MARK)?;
            if bytes.get(gap) != Some(&[0, 0]) || !matches!(mark, 0 | ORIENTATION_MARK) {
                return Err(UNEXPECTED_LAYOUT);
            }
            word(bytes, plain_orientation_2d_marked::ENTITY)?
        }
        _ => return Err(UNEXPECTED_LENGTH),
    };
    stated_operands(rctx, &[line])?;
    Ok(Orientation {
        line,
        form: Form::Short,
    })
}

/// The operands of a pair relation of `class`. The 18-byte record is not known
/// for the concentric and the collinear relation (§5.5).
pub(super) fn curve_pair(
    rctx: &RelationCtx<'_, '_>,
    class: &str,
    bytes: &[u8],
) -> Operands<CurvePair> {
    match bytes.len() {
        pair_relation_2d::LEN => Ok(CurvePair {
            first: word(bytes, pair_relation_2d::FIRST)?,
            second: word(bytes, pair_relation_2d::SECOND)?,
            form: Form::Full,
        }),
        plain_pair_2d::LEN if !matches!(class, CONCENTRIC_CLASS | COLINEAR_CLASS) => {
            let first = word(bytes, plain_pair_2d::FIRST)?;
            let second = word(bytes, plain_pair_2d::SECOND)?;
            zeros_from(bytes, plain_pair_2d::TAIL)?;
            stated_operands(rctx, &[first, second])?;
            Ok(CurvePair {
                first,
                second,
                form: Form::Short,
            })
        }
        _ => Err(UNEXPECTED_LENGTH),
    }
}

fn along_sketch_x(bytes: &[u8], x: usize, y: usize) -> Operands<()> {
    let (Some(dx), Some(dy)) = (View::f64_le_at(bytes, x), View::f64_le_at(bytes, y)) else {
        return Err(UNEXPECTED_LENGTH);
    };
    aligned_to_x(dx, dy)
        .then_some(())
        .ok_or("rotated reference direction")
}
