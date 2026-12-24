// SPDX-License-Identifier: Apache-2.0

use super::extrude_fallbacks::profile_group;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignLoftConstruction;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

fn loft_groups_with_roles(
    groups: &[(u32, DesignOperandRole)],
) -> Vec<crate::records::topology::construction::DesignConstructionOperandGroup> {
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
        crate::design::feature_project::sweep_loft::loft_groups(
            &DesignLoftConstruction {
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
            },
            groups,
        )
        .map(|assigned| (assigned.sections.len(), assigned.rails.len()))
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
