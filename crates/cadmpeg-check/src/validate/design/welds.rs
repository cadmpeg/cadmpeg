// SPDX-License-Identifier: Apache-2.0
//! Welds.

use std::collections::BTreeMap;

use super::ops::picks;
use super::{error, warning};
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut positions: BTreeMap<(&str, u32), &str> = BTreeMap::new();
    for weld in &index.ir.design.welds {
        let id = weld.id.as_str();
        let scope = weld.scope.as_str();
        if let Some(position) = weld.position {
            if let Some(first) = positions.insert((scope, position), id) {
                error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.weld-repeats-sequence-position",
                        "the weld has place {position} in the welding sequence, as {first} does"
                    ),
                );
            }
        }
        if weld.arrow_side.is_none() && weld.other_side.is_none() {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.weld-states-no-side",
                    "the weld states a weld on neither side of its joint"
                ),
            );
        }
        for operand in &weld.operands {
            let picked = operand
                .selection
                .as_ref()
                .is_some_and(|picks| !picks::is_empty(picks));
            if !picked && operand.points.is_empty() {
                error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.weld-operand-empty",
                        "the weld's operand {} holds no pick and no point",
                        operand.role.as_str()
                    ),
                );
            }
        }
        if let Some(run) = &weld.run.intermittent {
            if run.pitch.get() < run.length.get() {
                warning(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.weld-pitch-less-element-length",
                        "the weld's elements are longer than the distance between their centres"
                    ),
                );
            }
        }
        for body in &weld.bodies {
            let owner = index.scope_of(MemberKey::Feature(body.as_str()));
            if owner.is_some_and(|owner| owner != scope) {
                error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.weld-body-other-scope",
                        "the weld names feature {}, which another scope holds",
                        body.as_str()
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::validate::design::fixture::{
        assert_finding, assert_no_finding, assert_warning, with_scope_records,
    };
    use cadmpeg_ir::design::feature::OperationFamily;
    use cadmpeg_ir::test_support::design::{id, unresolved};

    /// Part 10: a weld with a side, filled operands, and elements no longer
    /// than their pitch keeps every rule.
    #[test]
    fn a_weld_states_a_side_and_filled_operands() {
        let mut ir = with_scope_records();
        for rule in [
            "design.weld-states-no-side",
            "design.weld-operand-empty",
            "design.weld-pitch-less-element-length",
        ] {
            assert_no_finding(&ir, rule);
        }
        let weld = &mut ir.design.welds[0];
        weld.arrow_side = None;
        weld.other_side = None;
        weld.operands[0].points.clear();
        let run = weld.run.intermittent.as_mut().unwrap();
        std::mem::swap(&mut run.length, &mut run.pitch);
        assert_finding(&ir, "design.weld-states-no-side");
        assert_finding(&ir, "design.weld-operand-empty");
        assert_warning(&ir, "design.weld-pitch-less-element-length");
    }

    #[test]
    fn two_welds_of_a_scope_hold_two_places_in_its_sequence() {
        let mut ir = with_scope_records();
        let mut second = ir.design.welds[0].clone();
        second.id = id("weld", "second");
        second.position = Some(1);
        ir.design.welds.push(second);
        assert_no_finding(&ir, "design.weld-repeats-sequence-position");
        ir.design.welds[1].position = ir.design.welds[0].position;
        assert_finding(&ir, "design.weld-repeats-sequence-position");
    }

    #[test]
    fn a_weld_names_bead_bodies_of_its_own_scope() {
        let mut ir = with_scope_records();
        ir.design.welds[0].bodies = vec![id("feature", "extrude")];
        assert_no_finding(&ir, "design.weld-body-other-scope");
        ir.design.welds[0].scope = id("definition", "other");
        assert_finding(&ir, "design.weld-body-other-scope");
        ir.design
            .features
            .push(unresolved("loose", OperationFamily::Extrude));
        ir.design.welds[0].bodies = vec![id("feature", "loose")];
        assert_no_finding(&ir, "design.weld-body-other-scope");
    }
}
