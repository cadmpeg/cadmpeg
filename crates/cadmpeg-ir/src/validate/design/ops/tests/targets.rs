// SPDX-License-Identifier: Apache-2.0
//! The bodies a feature changes (§6).

use super::*;
use crate::design::container::OrderedKind;

#[test]
fn a_member_of_a_body_and_an_assembly_feature_have_no_targets_and_others_have() {
    let cutting = |targets| {
        let mut operation = extrude();
        operation.output.boolean = Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets,
        });
        FeatureOperation::Extrude(Box::new(operation))
    };
    let unstated = "targets is None on a feature that is no member of a Body container";
    let timeline = with(cutting(None));
    assert_finding(&timeline, unstated);
    for targets in [Targets::All, Targets::unread(Anchor::Input)] {
        assert_no_finding_containing(&with(cutting(Some(targets))), unstated);
    }

    let mut partly_read = timeline.clone();
    partly_read.design.features[0].unstated = Some(crate::topology::Unstated::Members);
    assert_no_finding_containing(&partly_read, unstated);
    let mut of_unstated_kind = timeline.clone();
    let Container::Ordered { id, members, .. } = &of_unstated_kind.design.containers[0] else {
        panic!("an ordered container")
    };
    of_unstated_kind.design.containers[0] = Container::Unstated {
        id: id.clone(),
        members: members.iter().cloned().collect(),
    };
    assert_no_finding_containing(&of_unstated_kind, unstated);

    let mut member = timeline;
    let Container::Ordered { kind, .. } = &mut member.design.containers[0] else {
        panic!("an ordered container")
    };
    *kind = OrderedKind::Body;
    assert_no_finding_containing(&member, unstated);

    assert_no_finding_containing(&in_assembly(cutting(None)), unstated);
}
