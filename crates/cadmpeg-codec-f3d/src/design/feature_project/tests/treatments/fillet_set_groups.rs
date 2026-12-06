// SPDX-License-Identifier: Apache-2.0

use super::{
    localized_fillet_group, localized_fillet_group_with_role, localized_fillet_owner,
    localized_fillet_scope_without_owners, named_fillet_parameter,
};
use crate::design::decode::operands::fillets::decode_fillet_radius_groups;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::ReferenceRun;
use crate::records::parameters::{DesignParameter, DesignParameterOwner};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::fillet::DesignFilletRadiusLaw;

fn scope_with_references(references: &[u32]) -> DesignParameterScope {
    let mut scope = localized_fillet_scope_without_owners();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(references.to_vec());
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .expect("the scope fixture admits its reference table");
    scope
}

fn group_at(
    references: &[u32],
    record_index: u32,
    members: Vec<u32>,
    role: DesignOperandRole,
) -> DesignConstructionOperandGroup {
    let ordinal = references
        .iter()
        .position(|value| *value == record_index)
        .and_then(|position| u32::try_from(position).ok())
        .expect("the reference table names the group");
    if role == DesignOperandRole::BODIES_B {
        localized_fillet_group(record_index, ordinal, members)
    } else {
        localized_fillet_group_with_role(record_index, ordinal, members, role)
    }
}

/// A `TangencyWeight` owner at each given record index and a `Radius` owner
/// ten records after it, in owner-local order.
fn set_parameters(sets: &[(u32, f64)]) -> (Vec<DesignParameter>, Vec<DesignParameterOwner>) {
    let mut parameters = Vec::new();
    let mut owners = Vec::new();
    for (local, (weight_owner, radius)) in (0_u32..).step_by(2).zip(sets.iter().copied()) {
        let radius_owner = weight_owner + 10;
        parameters.push(named_fillet_parameter(
            weight_owner,
            weight_owner + 1,
            "TangencyWeight",
            None,
            1.0,
        ));
        parameters.push(named_fillet_parameter(
            radius_owner,
            radius_owner + 1,
            "Radius",
            Some("mm"),
            radius,
        ));
        owners.push(localized_fillet_owner(
            weight_owner,
            weight_owner + 1,
            local,
        ));
        owners.push(localized_fillet_owner(
            radius_owner,
            radius_owner + 1,
            local + 1,
        ));
    }
    (parameters, owners)
}

fn assignments_of(
    scope: &DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    owners: &[DesignParameterOwner],
    parameters: &[DesignParameter],
) -> Vec<(u32, u32, u32, Option<u32>)> {
    decode_fillet_radius_groups(std::slice::from_ref(scope), groups, owners, parameters)
        .into_iter()
        .map(|assignment| {
            let DesignFilletRadiusLaw::Constant {
                radius_parameter_record_index,
            } = assignment.law
            else {
                panic!("a constant-radius set assigns a constant law");
            };
            (
                assignment.group_ordinal,
                assignment.group_record_index,
                radius_parameter_record_index,
                assignment.tangency_weight_parameter_record_index,
            )
        })
        .collect()
}

#[test]
fn a_group_after_the_last_radius_keeps_the_edge_group_pairing() {
    let references = [100, 200, 10, 20, 102, 203, 30, 40, 101, 201, 202];
    let scope = scope_with_references(&references);
    let groups = [
        group_at(&references, 100, vec![200], DesignOperandRole::BODIES_B),
        group_at(
            &references,
            101,
            vec![201, 202],
            DesignOperandRole::ROLE_0X10,
        ),
        group_at(&references, 102, vec![203], DesignOperandRole::BODIES_B),
    ];
    let (parameters, owners) = set_parameters(&[(10, 0.1), (30, 0.3)]);
    assert_eq!(
        assignments_of(&scope, &groups, &owners, &parameters),
        [(0, 100, 21, Some(11)), (1, 102, 41, Some(31))]
    );
}

#[test]
fn the_reference_order_of_the_sets_decides_over_the_owner_local_order() {
    // Owner-local order lists the second set first.
    let references = [100, 200, 30, 40, 101, 201, 10, 20];
    let scope = scope_with_references(&references);
    let groups = [
        group_at(&references, 100, vec![200], DesignOperandRole::BODIES_B),
        group_at(&references, 101, vec![201], DesignOperandRole::BODIES_B),
    ];
    let (parameters, owners) = set_parameters(&[(10, 0.1), (30, 0.3)]);
    assert_eq!(
        assignments_of(&scope, &groups, &owners, &parameters),
        [(0, 100, 41, Some(31)), (1, 101, 21, Some(11))]
    );
}

#[test]
fn an_owner_without_its_parameter_record_assigns_no_set() {
    let references = [100, 200, 101, 201, 202, 10, 20, 102, 203, 30, 40];
    let scope = scope_with_references(&references);
    let groups = [
        group_at(&references, 100, vec![200], DesignOperandRole::BODIES_B),
        group_at(
            &references,
            101,
            vec![201, 202],
            DesignOperandRole::ROLE_0X10,
        ),
        group_at(&references, 102, vec![203], DesignOperandRole::BODIES_B),
    ];
    let (mut parameters, owners) = set_parameters(&[(10, 0.1), (30, 0.3)]);
    parameters.retain(|parameter| parameter.record_index != 11);
    assert!(assignments_of(&scope, &groups, &owners, &parameters).is_empty());
}
