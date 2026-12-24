// SPDX-License-Identifier: Apache-2.0
//! The fact that a constraint kept in its native form lacks.

use std::borrow::Cow;

use cadmpeg_ir::design::ops::sketch::DefiningRole;

use super::{quantity, OperandTarget, StoredConstraint, View};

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
        5 if at_knot => {
            "is a tangency at a spline knot, and no stored file shows what it holds there"
        }
        10 if at_point => {
            "is a perpendicularity at a point of curves other than lines and circular arcs, or not at an end of each, and no typed relation holds its point"
        }
        9 if stored.operands.len() > 2 => {
            "measures an angle at a point of two curves, and no typed relation holds that point"
        }
        15 => "stores no InternalAlignmentType and index that the decoder reads",
        19 => "names a circle that no active alignment makes a spline pole",
        22.. => "has a Type that the decoder does not know",
        _ => "has no typed relation of its stored operands",
    })
}
