// SPDX-License-Identifier: Apache-2.0
//! The fact that a constraint kept in its native form lacks.

use std::borrow::Cow;

use cadmpeg_ir::design::ops::sketch::DefiningRole;

use super::{quantity, OperandTarget, StoredConstraint, View};

/// The type codes that name a constraint family.
const FAMILIES: std::ops::RangeInclusive<i64> = 0..=21;

/// What `stored`, a constraint that no typed relation states, lacks for one.
/// The text completes a sentence whose subject is the constraint.
pub(super) fn missing_fact(view: &View<'_>, stored: &StoredConstraint) -> Cow<'static, str> {
    let Some(code) = stored.code else {
        return Cow::Borrowed(if stored.type_malformed {
            "stores a Type that is not an integer"
        } else {
            "stores no Type"
        });
    };
    if !FAMILIES.contains(&code) {
        return Cow::Borrowed("has a Type that the decoder does not know");
    }
    if quantity(code).is_some() && stored.parameter.is_none() {
        return Cow::Borrowed("stores no readable Value");
    }
    for operand in &stored.operands {
        if let OperandTarget::Unresolved(geometry) = &operand.target {
            return Cow::Owned(format!(
                "names GeoId {geometry} at PointPos {}, which is no geometry of the sketch",
                operand.position
            ));
        }
    }
    if stored.operands.iter().any(|operand| view.unplaced(operand)) {
        return Cow::Borrowed("names a point of a curve that stores no position there");
    }
    let at_knot = stored
        .operands
        .iter()
        .filter_map(|operand| view.point(operand))
        .any(|point| view.has_role(&point, |role| matches!(role, DefiningRole::Knot(_))));
    let at_point = stored.operands.iter().any(|operand| operand.position != 0);
    Cow::Borrowed(match code {
        2 | 3 => "orients neither one line nor two points",
        5 if at_knot => {
            "is a tangency at a spline knot, and no stored file shows what it holds there"
        }
        5 => "is a tangency of operands that are not two curves, at the center of one, or at the vertex of a parabola and a second point",
        10 if at_point => {
            "is a perpendicularity at a point of curves other than lines and circular arcs, or not at an end of each, and no typed relation holds its point"
        }
        9 if stored.operands.len() > 2 => {
            "measures an angle at a point of two curves, and no typed relation holds that point"
        }
        9 => "measures an angle of curves that are not lines, and no typed relation states the directions it measures",
        11 | 18 => "measures the radius of an operand that is no whole circle or arc",
        12 => "equates operands that are neither two lines nor two circles or arcs, and no typed relation states the sizes it holds equal",
        15 => return alignment(stored),
        19 => "names a circle that no active alignment makes a spline pole",
        _ => "has no typed relation of its stored operands",
    })
}

/// What an internal alignment that gives its helper no role lacks.
fn alignment(stored: &StoredConstraint) -> Cow<'static, str> {
    let element = match stored.alignment_type {
        None => return Cow::Borrowed("stores no readable InternalAlignmentType"),
        Some(9) => "pole",
        Some(10) => "knot",
        Some(code) => {
            return Cow::Owned(format!(
                "has InternalAlignmentType {code}, which the decoder does not know"
            ))
        }
    };
    match stored.alignment_index {
        None => Cow::Owned(format!(
            "is aligned to a {element} and stores no readable InternalAlignmentIndex"
        )),
        Some(index) => Cow::Owned(format!(
            "is aligned to {element} {index}, which its spline does not store"
        )),
    }
}
