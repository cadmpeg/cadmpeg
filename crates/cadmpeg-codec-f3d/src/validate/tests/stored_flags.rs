// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{
    DesignLoftConstruction, DesignLoftEndCondition, DesignStoredFlag, DesignSweepConstruction,
    DesignSweepOrientation, DesignSweepProfileScaling,
};
use crate::records::feature::scope::{DesignScopePayload, DesignSweepScope};
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

const fn flag(offset: u64) -> DesignStoredFlag {
    DesignStoredFlag { value: 1, offset }
}

/// Length of the scope body and of the scope frame in the validator
/// fixtures.
const BODY: u64 = 100;
const FRAME: u64 = 220;

/// The path-feature findings of a Loft whose operation is `operation` bytes
/// after its scope header, whose flags are at those offsets from it, and
/// whose section list names its two groups when `listed`.
fn loft_findings(operation: u64, closed: Option<u64>, solid: Option<u64>, listed: bool) -> usize {
    edited_loft_findings(operation, listed, |loft, start| {
        loft.closed_flag = closed.map(|offset| flag(start + offset));
        loft.solid_flag = solid.map(|offset| flag(start + offset));
    })
}

/// The path-feature findings of a Loft whose operation is `operation` bytes
/// after its scope header, after `edit` with the offset of that header.
fn edited_loft_findings(
    operation: u64,
    listed: bool,
    edit: impl FnOnce(&mut DesignLoftConstruction, u64),
) -> usize {
    let mut native = super::construction_group::native(true, false);
    let mut second = native.design_construction_operand_groups[0].clone();
    second.id = "f3d:Design/BulkStream.dat:design-construction-operand-group#102".to_owned();
    second.record_index = 102;
    native.design_construction_operand_groups.push(second);
    let sections = native
        .design_construction_operand_groups
        .iter()
        .map(|group| group.record_index - 1)
        .collect::<Vec<_>>();
    let start = native.design_parameter_scopes[0].byte_offset();
    native.design_parameter_scopes[0]
        .try_edit(|draft| {
            draft.reference_count_offset = draft.byte_offset + BODY;
            draft.layout_fixture_references();
            draft.frame_length = FRAME;
            draft.paired_byte_offset = draft.byte_offset + FRAME;
            let mut loft = DesignLoftConstruction {
                operation: DesignExtrudeOperation::NewBody,
                operation_offset: start + operation,
                reference_target: None,
                section_records: if listed { sections } else { Vec::new() },
                rail_groups: Vec::new(),
                closed_flag: None,
                solid_flag: None,
                merge_flag: None,
                first_condition: None,
                last_condition: None,
            };
            edit(&mut loft, start);
            draft.payload = DesignScopePayload::Loft(Some(loft));
            draft.layout_fixture_tail();
        })
        .unwrap();
    for group in &mut native.design_construction_operand_groups {
        group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
    }
    super::findings_of(
        &native,
        super::super::path_features::validate_path_feature_operand_roles,
    )
    .len()
}

#[test]
fn loft_flags_validate_as_an_adjacent_pair_after_a_four_flag_operation() {
    assert_eq!(loft_findings(29, None, None, true), 0);
    assert_eq!(loft_findings(29, None, None, false), 0);
    assert_eq!(loft_findings(29, Some(56), Some(57), true), 0);
    assert_eq!(loft_findings(25, Some(80), Some(81), true), 0);
}

#[test]
fn loft_flags_out_of_their_form_give_one_finding() {
    for (operation, closed, solid) in [
        (29, Some(56), None),
        (29, None, Some(57)),
        (29, Some(56), Some(58)),
        (29, Some(20), Some(21)),
        (29, Some(30), Some(31)),
        (29, Some(51), Some(52)),
        (29, Some(99), Some(100)),
        (29, Some(110), Some(111)),
        (24, Some(56), Some(57)),
        (26, Some(56), Some(57)),
        (28, Some(56), Some(57)),
    ] {
        assert_eq!(
            loft_findings(operation, closed, solid, true),
            1,
            "{operation} {closed:?} {solid:?}"
        );
    }
    assert_eq!(loft_findings(29, Some(56), Some(57), false), 1);
}

#[test]
fn a_loft_merge_flag_validates_only_as_the_fourth_flag_before_the_operation() {
    let findings = |operation, merge| {
        edited_loft_findings(operation, true, |loft, start| {
            loft.merge_flag = Some(flag(start + merge));
        })
    };
    assert_eq!(findings(29, 28), 0);
    assert_eq!(findings(25, 24), 0);
    assert_eq!(findings(29, 27), 1);
    assert_eq!(findings(28, 27), 1);
    assert_eq!(findings(24, 23), 1);
}

#[test]
fn loft_end_conditions_validate_in_body_order_with_listed_owners() {
    let findings = |first: Option<u64>, last: Option<u64>, owner: Option<u32>| {
        edited_loft_findings(29, true, |loft, start| {
            let condition = |offset| DesignLoftEndCondition {
                alignment: 0,
                value: 3,
                offset: start + offset,
                angle_owner: owner,
                weight_owner: owner,
            };
            loft.first_condition = first.map(condition);
            loft.last_condition = last.map(condition);
        })
    };
    assert_eq!(findings(Some(90), Some(47), None), 0);
    assert_eq!(findings(Some(90), None, Some(101)), 0);
    assert_eq!(findings(None, Some(47), None), 0);
    assert_eq!(findings(Some(47), Some(90), None), 1);
    assert_eq!(findings(Some(90), Some(29), None), 1);
    assert_eq!(findings(Some(100), Some(47), None), 1);
    assert_eq!(findings(Some(90), Some(47), Some(999)), 1);
}

/// The path-feature findings of a joining six-lane or two-lane Sweep whose
/// operation is `operation` bytes after its scope header, with the solid flag
/// at `solid` bytes after the operation.
fn sweep_findings(lanes: usize, operation: u64, solid: Option<u64>) -> usize {
    sweep_findings_with(lanes, operation, solid, None, None)
}

/// [`sweep_findings`] with an orientation of its stored value and its place
/// after the operation, and with a profile scaling.
fn sweep_findings_with(
    lanes: usize,
    operation: u64,
    solid: Option<u64>,
    orientation: Option<(u32, u64)>,
    profile_scaling: Option<DesignSweepProfileScaling>,
) -> usize {
    let mut native = super::construction_group::native(true, false);
    let start = native.design_parameter_scopes[0].byte_offset();
    native.design_parameter_scopes[0]
        .try_edit(|draft| {
            draft.reference_count_offset = draft.byte_offset + BODY;
            draft.layout_fixture_references();
            draft.frame_length = FRAME;
            draft.paired_byte_offset = draft.byte_offset + FRAME;
            draft.payload = DesignScopePayload::Sweep(Some(DesignSweepScope {
                construction: Some(DesignSweepConstruction {
                    profile_scaling,
                    operation: DesignExtrudeOperation::Join,
                    operation_offset: start + operation,
                    values: crate::test_support::reals([1.0, 1.0, 1.0, 1.0, 0.0, 0.0])[..lanes]
                        .to_vec(),
                    record_indexes: vec![211, 223, 227, 229, 233, 239][..lanes].to_vec(),
                    value_offsets: vec![311, 323, 327, 329, 333, 339][..lanes].to_vec(),
                    orientation: orientation.map(|(value, delta)| DesignSweepOrientation {
                        value,
                        offset: start + operation + delta,
                    }),
                    solid_flag: solid.map(|delta| flag(start + operation + delta)),
                }),
                sweep_profile: None,
            }));
            draft.layout_fixture_tail();
        })
        .unwrap();
    native.design_construction_operand_groups[0].operand_role =
        DesignConstructionOperandRole::Other(DesignOperandRole::BODIES_A);
    let template = native.design_construction_operand_groups[0].clone();
    for (index, role) in [DesignOperandRole::PROFILE, DesignOperandRole::ROLE_0X5]
        .into_iter()
        .enumerate()
    {
        let mut group = template.clone();
        group.id = format!(
            "f3d:Design/BulkStream.dat:design-construction-operand-group#{}",
            317 + index
        );
        group.record_index = 317 + u32::try_from(index).unwrap();
        group.operand_role = DesignConstructionOperandRole::Other(role);
        native.design_construction_operand_groups.push(group);
    }
    super::findings_of(
        &native,
        super::super::path_features::validate_path_feature_operand_roles,
    )
    .len()
}

#[test]
fn a_sweep_solid_flag_validates_only_eleven_bytes_after_a_six_lane_operation() {
    assert_eq!(sweep_findings(6, 25, None), 0);
    assert_eq!(sweep_findings(6, 40, None), 0);
    assert_eq!(sweep_findings(6, 25, Some(11)), 0);
    assert_eq!(sweep_findings(6, 21, Some(11)), 0);
    assert_eq!(sweep_findings(2, 21, None), 0);
    assert_eq!(sweep_findings(6, 25, Some(12)), 1);
    assert_eq!(sweep_findings(2, 21, Some(11)), 1);
    assert_eq!(sweep_findings(6, 40, Some(11)), 1);
}

#[test]
fn a_sweep_orientation_validates_only_where_its_scope_form_stores_it() {
    let scaled = Some(DesignSweepProfileScaling::Stretch);
    let findings =
        |lanes, orientation, scaling| sweep_findings_with(lanes, 25, None, orientation, scaling);
    for held in [
        findings(6, Some((1, 128)), None),
        findings(6, Some((2, 128)), None),
        findings(6, Some((3, 138)), scaled),
        findings(6, Some((4, 138)), scaled),
        findings(6, None, scaled),
        findings(2, Some((2, 88)), None),
    ] {
        assert_eq!(held, 0);
    }
    for refused in [
        findings(6, Some((2, 138)), None),
        findings(6, Some((3, 128)), scaled),
        findings(6, Some((5, 128)), None),
        findings(6, Some((2, 128)), scaled),
        findings(2, Some((3, 98)), None),
        findings(2, None, scaled),
    ] {
        assert_eq!(refused, 1);
    }
}

#[test]
fn a_sweep_solid_flag_and_orientation_validate_only_in_one_body_form() {
    let scaled = Some(DesignSweepProfileScaling::Stretch);
    for operation in [21, 25] {
        let findings = |solid, orientation, scaling| {
            sweep_findings_with(6, operation, Some(solid), orientation, scaling)
        };
        for held in [
            findings(7, None, None),
            findings(7, Some((1, 124)), None),
            findings(7, Some((2, 124)), None),
            findings(7, Some((4, 134)), scaled),
            findings(7, Some((2, 444)), None),
            findings(7, Some((4, 494)), scaled),
            findings(11, Some((2, 128)), None),
        ] {
            assert_eq!(held, 0);
        }
        for refused in [
            findings(7, Some((2, 128)), None),
            findings(11, Some((2, 124)), None),
            findings(11, Some((2, 444)), None),
            findings(7, Some((2, 134)), None),
            findings(7, Some((4, 124)), scaled),
        ] {
            assert_eq!(refused, 1);
        }
    }
}
