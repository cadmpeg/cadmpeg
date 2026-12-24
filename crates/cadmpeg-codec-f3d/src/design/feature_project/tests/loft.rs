// SPDX-License-Identifier: Apache-2.0

use super::extrude_fallbacks::profile_group;
use crate::design::feature_project::sweep_loft::loft_groups;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignLoftConstruction;
use crate::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::DesignOperandRole;

fn loft_groups_with_roles(
    groups: &[(u32, DesignOperandRole)],
) -> Vec<DesignConstructionOperandGroup> {
    groups
        .iter()
        .zip(0u32..)
        .map(|((index, role), ordinal)| {
            let mut group = profile_group(*index, ordinal);
            group.operand_role = DesignConstructionOperandRole::Other(*role);
            group
        })
        .collect()
}

/// The counts of the sections and the rails that `groups` give a Loft with the
/// lists.
fn assign(
    groups: &[&DesignConstructionOperandGroup],
    unclosed: &[u32],
    operation: DesignExtrudeOperation,
    section_records: Vec<u32>,
    rail_groups: Vec<u32>,
) -> Result<(usize, usize), &'static str> {
    let construction = DesignLoftConstruction {
        operation,
        operation_offset: 128,
        reference_target: None,
        section_records,
        rail_groups,
        closed_flag: None,
        solid_flag: None,
        merge_flag: None,
        first_condition: None,
        last_condition: None,
    };
    loft_groups(&construction, groups, unclosed)
        .map(|assigned| (assigned.sections.len(), assigned.rails.len()))
}

/// A group whose frame does not close stands for a section, a rail or the
/// existing-body group, and the lists name it at most once.
#[test]
fn an_unclosed_group_stands_for_any_group_of_a_loft() {
    let groups = loft_groups_with_roles(&[
        (700, DesignOperandRole::BODIES_B),
        (702, DesignOperandRole::PROFILE),
        (704, DesignOperandRole::ROLE_0X5),
    ]);
    let groups = groups.iter().collect::<Vec<_>>();
    let cut = |groups: &[&_], unclosed: &[u32], sections, rails| {
        assign(
            groups,
            unclosed,
            DesignExtrudeOperation::Cut,
            sections,
            rails,
        )
    };
    let names_no_group = "a section-list entry names no construction-operand group of the scope";
    assert_eq!(
        cut(&groups[..2], &[], vec![701, 703], vec![]),
        Err(names_no_group)
    );
    assert_eq!(
        cut(&groups[..2], &[704], vec![701, 703], vec![]),
        Ok((1, 0))
    );
    assert_eq!(cut(&groups, &[705], vec![701, 703], vec![705]), Ok((2, 0)));
    assert_eq!(
        cut(&groups[1..], &[700], vec![701, 703], vec![]),
        Ok((2, 0))
    );
    assert_eq!(
        cut(&groups[..2], &[704], vec![701, 703], vec![704]),
        Err("two list entries name one group")
    );
}

#[test]
fn loft_groups_reject_lists_that_do_not_partition_the_groups() {
    let groups = loft_groups_with_roles(&[
        (700, DesignOperandRole::BODIES_B),
        (702, DesignOperandRole::PROFILE),
        (704, DesignOperandRole::ROLE_0X5),
        (705, DesignOperandRole::ROLE_0X7),
    ]);
    let groups = groups.iter().collect::<Vec<_>>();
    let assign_of = |groups: &[_], operation, section_records: Vec<u32>, rail_groups: Vec<u32>| {
        assign(groups, &[], operation, section_records, rail_groups)
    };
    let assign = |operation, sections, rails| assign_of(&groups, operation, sections, rails);
    assert_eq!(
        assign(DesignExtrudeOperation::Cut, vec![701, 703], vec![705]),
        Ok((2, 1))
    );
    // A join with a state that has no body names no existing-body group.
    assert_eq!(
        assign_of(
            &groups[1..],
            DesignExtrudeOperation::Join,
            vec![701, 703],
            vec![705]
        ),
        Ok((2, 1))
    );
    for (operation, sections, rails, reason) in [
        (
            DesignExtrudeOperation::Cut,
            vec![701],
            vec![704, 705],
            "the section list names fewer than two sections",
        ),
        (
            DesignExtrudeOperation::Cut,
            vec![701, 703],
            vec![704, 705],
            "two list entries name one group",
        ),
        (
            DesignExtrudeOperation::Cut,
            vec![701, 710],
            vec![705],
            "a section-list entry names no construction-operand group of the scope",
        ),
        (
            DesignExtrudeOperation::Cut,
            vec![701, 704],
            Vec::new(),
            "a section group has a role outside the section roles",
        ),
        (
            DesignExtrudeOperation::Cut,
            vec![703, 701],
            vec![702],
            "a rail or centerline group has a role outside the rail roles",
        ),
        (
            DesignExtrudeOperation::NewBody,
            vec![701, 703],
            vec![705],
            "the groups that neither list names are not the existing-body group of the operation",
        ),
    ] {
        assert_eq!(assign(operation, sections, rails), Err(reason));
    }
}
