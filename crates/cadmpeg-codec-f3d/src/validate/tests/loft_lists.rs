// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignLoftConstruction;
use crate::records::feature::scope::DesignScopePayload;
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// The findings for a new-body loft with two profile groups and no unclosed
/// section.
fn loft_findings(section_records: Vec<u32>) -> usize {
    loft_findings_with_unclosed(
        DesignExtrudeOperation::NewBody,
        section_records,
        Some(DesignOperandRole::PROFILE),
        Vec::new(),
    )
}

#[test]
fn loft_lists_that_partition_the_groups_validate() {
    assert_eq!(loft_findings(vec![99, 101]), 0);
}

#[test]
fn loft_lists_that_do_not_partition_the_groups_give_one_finding() {
    assert_eq!(loft_findings(vec![99, 99]), 1);
}

#[test]
fn a_loft_without_lists_validates() {
    assert_eq!(loft_findings(Vec::new()), 0);
}

fn loft_findings_with_unclosed(
    operation: DesignExtrudeOperation,
    section_records: Vec<u32>,
    second_role: Option<DesignOperandRole>,
    unclosed: Vec<u32>,
) -> usize {
    let mut native = super::construction_group::native(true, false);
    native.design_parameter_scopes[0]
        .try_edit(|draft| {
            draft.payload = DesignScopePayload::Loft(Some(DesignLoftConstruction {
                operation,
                operation_offset: 25,
                reference_target: None,
                section_records,
                rail_groups: Vec::new(),
                closed_flag: None,
                solid_flag: None,
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            }));
            draft.unclosed_construction_operand_groups = unclosed;
        })
        .unwrap();
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    if let Some(role) = second_role {
        let mut second = native.design_construction_operand_groups[0].clone();
        second.id = "f3d:Design/BulkStream.dat:design-construction-operand-group#102".to_owned();
        second.record_index = 102;
        second.operand_role = DesignConstructionOperandRole::Other(role);
        native.design_construction_operand_groups.push(second);
    }
    super::findings_of(
        &native,
        super::super::path_features::validate_path_feature_operand_roles,
    )
    .len()
}

#[test]
fn a_loft_section_that_names_an_unclosed_member_validates() {
    let new_body = DesignExtrudeOperation::NewBody;
    let profile = Some(DesignOperandRole::PROFILE);
    let findings = loft_findings_with_unclosed;
    assert_eq!(
        findings(new_body, vec![99, 101, 103], profile, vec![104]),
        0
    );
    assert_eq!(
        findings(new_body, vec![99, 101, 103], profile, Vec::new()),
        1
    );
    assert_eq!(findings(new_body, vec![99, 103], profile, vec![104]), 1);
    assert_eq!(findings(new_body, vec![99, 99, 103], profile, vec![104]), 1);
    assert_eq!(findings(new_body, vec![99, 103], None, vec![104]), 0);
    assert_eq!(findings(new_body, vec![99], None, vec![104]), 1);
    assert_eq!(findings(new_body, vec![99, 99], None, vec![104]), 1);
    assert_eq!(
        findings(
            new_body,
            vec![99, 101, 103],
            Some(DesignOperandRole::FACES),
            vec![104]
        ),
        1
    );
}

/// The reader takes a Boolean loft without an existing-body group, so an
/// unclosed group that a list names does not have to be that group too.
#[test]
fn only_a_boolean_loft_has_a_body_group_beside_its_unclosed_sections() {
    let join = DesignExtrudeOperation::Join;
    let findings = loft_findings_with_unclosed;
    assert_eq!(findings(join, vec![99, 101], None, vec![102]), 0);
    assert_eq!(findings(join, vec![99, 101], None, vec![102, 104]), 0);
    for (operation, expected) in [(join, 0), (DesignExtrudeOperation::NewBody, 1)] {
        assert_eq!(
            findings(
                operation,
                vec![99, 103],
                Some(DesignOperandRole::BODIES_A),
                vec![104]
            ),
            expected
        );
    }
}
