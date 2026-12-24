// SPDX-License-Identifier: Apache-2.0
//! A `Perpendicular` constraint at the ends of two curves.
//!
//! The constraint makes the two ends one point and the curves perpendicular
//! there. `SketchRelation::Perpendicular` states no contact point, so the
//! constraint is two relations: the curves are perpendicular, and the ends
//! coincide.

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, SketchRelation};

use super::{curve_of, StoredConstraint, StoredOperand, View};

/// The two relations of a perpendicularity at the ends of two curves.
pub(super) struct AtEnds {
    /// The two curves are perpendicular.
    pub(super) curves: SketchRelation<Planar>,
    /// The two ends coincide.
    pub(super) ends: SketchRelation<Planar>,
}

/// The relations of `stored`, where it is a perpendicularity at an end of
/// one line and an end of another line or of a circular arc. A line is
/// perpendicular to an arc at a point of it where the line passes through the
/// center.
pub(super) fn at_ends(view: &View<'_>, stored: &StoredConstraint) -> Option<AtEnds> {
    let (Some(10), [first, second]) = (stored.code, stored.operands.as_slice()) else {
        return None;
    };
    let (a, a_end) = end(view, first)?;
    let (b, b_end) = end(view, second)?;
    let admitted = match (view.is_line(&a), view.is_line(&b)) {
        (true, true) => a != b,
        (true, false) => view.is_arc(&b),
        (false, true) => view.is_arc(&a),
        (false, false) => false,
    };
    admitted.then_some(AtEnds {
        curves: SketchRelation::Perpendicular {
            a: Operand::Entity(a),
            b: Operand::Entity(b),
        },
        ends: SketchRelation::Coincident {
            a: Operand::Entity(a_end),
            b: Operand::Entity(b_end),
        },
    })
}

/// The curve that `operand` names an end of, and the point at that end.
fn end(view: &View<'_>, operand: &StoredOperand) -> Option<(SketchEntityId, SketchEntityId)> {
    if !matches!(operand.position, 1 | 2) {
        return None;
    }
    let Operand::Entity(curve) = curve_of(operand)? else {
        return None;
    };
    Some((curve, view.point(operand)?))
}
