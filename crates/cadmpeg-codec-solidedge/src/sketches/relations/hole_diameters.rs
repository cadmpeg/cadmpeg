// SPDX-License-Identifier: Apache-2.0
//! Diameter dimensions of hole positions (`docs/formats/solidedge.md` §5.5).
//!
//! The sketch states a hole position as a point, which has no diameter. The
//! hole step that drills the position states the size as its bore diameter.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use super::RelationCtx;
use crate::dimension::{diameter, parse_jdim_tail};
use crate::layout::hole_2d;
use crate::psm::Object;

const EPS_BORE_M: f64 = 1e-6;

const NO_STEP: &str = "no hole step uses the hole position of the diameter";
const NO_BORE: &str = "the hole step states no bore diameter";
const DISAGREES: &str = "the hole diameter disagrees with the bore diameter";

/// A diameter dimension of a hole position. Lengths are in metres.
pub(crate) struct HoleDiameter {
    pub(crate) member: u32,
    /// The hole object that the dimension names.
    pub(crate) hole: u32,
    stated: f64,
    /// The bore diameter of the hole object. `None` where it stores none.
    bore: Option<f64>,
}

impl HoleDiameter {
    /// The dimension `object` with the header value `header` on the hole object
    /// `hole`.
    pub(super) fn read(
        rctx: &RelationCtx<'_, '_>,
        object: &Object<'_>,
        hole: &Object<'_>,
        header: f64,
    ) -> Result<Self, &'static str> {
        let bore = View::f64_le_at(hole.bytes, hole_2d::BORE_DIAMETER)
            .filter(|bore| bore.is_finite() && *bore > 0.0);
        let tail = parse_jdim_tail(rctx.ctx, object.bytes).map(|(tail, _)| tail);
        let (stated, _) =
            diameter(object.bytes, Some(header), tail, bore).ok_or("unexpected record length")?;
        if !stated.is_finite() || stated <= 0.0 {
            return Err("invalid dimension value");
        }
        Ok(Self {
            member: object.id,
            hole: hole.id,
            stated,
            bore,
        })
    }

    fn agrees(&self, bore: f64) -> bool {
        (self.stated - bore).abs() <= EPS_BORE_M
    }

    pub(super) fn agrees_with_hole(&self) -> bool {
        self.bore.is_some_and(|bore| self.agrees(bore))
    }

    /// Why no hole step states the dimension, where `steps` holds the bore
    /// diameter of each step that drills the hole object. `None` where one does.
    pub(crate) fn unread_reason(&self, steps: &[Option<f64>]) -> Option<&'static str> {
        if steps.is_empty() {
            return Some(NO_STEP);
        }
        let mut bores = steps.iter().copied().flatten().peekable();
        if bores.peek().is_none() {
            return Some(NO_BORE);
        }
        let stated = self.agrees_with_hole() && bores.any(|bore| self.agrees(bore));
        (!stated).then_some(DISAGREES)
    }
}

#[cfg(test)]
mod tests {
    use super::{HoleDiameter, DISAGREES, NO_BORE, NO_STEP};

    #[test]
    fn a_step_with_the_same_bore_states_the_diameter() {
        const NEAR: f64 = 0.007 + 5e-7;
        const FAR: f64 = 0.007 + 5e-6;
        for (bore, steps, reason) in [
            (Some(0.007), vec![Some(0.007)], None),
            (Some(NEAR), vec![Some(NEAR)], None),
            (Some(0.007), vec![None, Some(0.009), Some(0.007)], None),
            (Some(0.007), vec![], Some(NO_STEP)),
            (None, vec![], Some(NO_STEP)),
            (Some(0.007), vec![None, None], Some(NO_BORE)),
            (Some(0.007), vec![Some(FAR)], Some(DISAGREES)),
            (Some(FAR), vec![Some(0.007)], Some(DISAGREES)),
            (Some(0.0035), vec![Some(0.0035)], Some(DISAGREES)),
            (None, vec![Some(0.007)], Some(DISAGREES)),
        ] {
            let dimension = HoleDiameter {
                member: 1,
                hole: 2,
                stated: 0.007,
                bore,
            };
            assert_eq!(
                dimension.unread_reason(&steps),
                reason,
                "{bore:?} {steps:?}"
            );
        }
    }
}
