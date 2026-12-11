// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{
    DesignLoftConstruction, DesignStoredFlag, DesignSweepConstruction,
};
use crate::records::feature::scope::{DesignScopePayload, DesignSweepScope};
use crate::records::topology::construction::DesignConstructionOperandRole;
use crate::records::topology::extrude_selection::DesignOperandRole;

const fn flag(offset: u64) -> DesignStoredFlag {
    DesignStoredFlag { value: 1, offset }
}

/// The path-feature findings of a Loft whose operation is `operation` bytes
/// after its scope header and whose flags are at those offsets from it.
fn loft_findings(operation: u64, closed: Option<u64>, solid: Option<u64>) -> usize {
    crate::test_support::with_decode_context(|decode| {
        let mut native = super::construction_group::native(true, false);
        let start = native.design_parameter_scopes[0].byte_offset();
        native.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.payload = DesignScopePayload::Loft(Some(DesignLoftConstruction {
                    operation: DesignExtrudeOperation::NewBody,
                    operation_offset: start + operation,
                    reference_target: None,
                    section_records: Vec::new(),
                    rail_groups: Vec::new(),
                    closed_flag: closed.map(|offset| flag(start + offset)),
                    solid_flag: solid.map(|offset| flag(start + offset)),
                }));
            })
            .unwrap();
        for group in &mut native.design_construction_operand_groups {
            group.operand_role = DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE);
        }
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::super::Ctx::new(&ir, &native, decode);
        let mut findings = Vec::new();
        super::super::path_features::validate_path_feature_operand_roles(&ctx, &mut findings);
        findings.len()
    })
}

#[test]
fn loft_flags_validate_as_an_adjacent_pair_after_a_four_flag_operation() {
    assert_eq!(loft_findings(29, None, None), 0);
    assert_eq!(loft_findings(29, Some(56), Some(57)), 0);
    assert_eq!(loft_findings(25, Some(80), Some(81)), 0);
}

#[test]
fn loft_flags_out_of_their_form_give_one_finding() {
    for (operation, closed, solid) in [
        (29, Some(56), None),
        (29, None, Some(57)),
        (29, Some(56), Some(58)),
        (29, Some(20), Some(21)),
        (24, Some(56), Some(57)),
        (28, Some(56), Some(57)),
    ] {
        assert_eq!(
            loft_findings(operation, closed, solid),
            1,
            "{operation} {closed:?} {solid:?}"
        );
    }
}

/// The path-feature findings of a joining six-lane or two-lane Sweep with
/// the solid flag at `solid` bytes after its operation.
fn sweep_findings(lanes: usize, solid: Option<u64>) -> usize {
    crate::test_support::with_decode_context(|decode| {
        let mut native = super::construction_group::native(true, false);
        native.design_parameter_scopes[0]
            .try_edit(|draft| {
                draft.payload = DesignScopePayload::Sweep(Some(DesignSweepScope {
                    construction: Some(DesignSweepConstruction {
                        operation: DesignExtrudeOperation::Join,
                        operation_offset: 31,
                        values: crate::test_support::reals([1.0, 1.0, 1.0, 1.0, 0.0, 0.0])[..lanes]
                            .to_vec(),
                        record_indexes: vec![211, 223, 227, 229, 233, 239][..lanes].to_vec(),
                        value_offsets: vec![311, 323, 327, 329, 333, 339][..lanes].to_vec(),
                        orientation: None,
                        solid_flag: solid.map(|delta| flag(31 + delta)),
                    }),
                    sweep_profile: None,
                }));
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
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = super::super::Ctx::new(&ir, &native, decode);
        let mut findings = Vec::new();
        super::super::path_features::validate_path_feature_operand_roles(&ctx, &mut findings);
        findings.len()
    })
}

#[test]
fn a_sweep_solid_flag_validates_only_eleven_bytes_after_a_six_lane_operation() {
    assert_eq!(sweep_findings(6, None), 0);
    assert_eq!(sweep_findings(6, Some(11)), 0);
    assert_eq!(sweep_findings(2, None), 0);
    assert_eq!(sweep_findings(6, Some(12)), 1);
    assert_eq!(sweep_findings(2, Some(11)), 1);
}
