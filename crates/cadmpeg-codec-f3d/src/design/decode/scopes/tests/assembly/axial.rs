// SPDX-License-Identifier: Apache-2.0

use super::{
    append_axial_test_component_operand, axial_test_alignment, axial_test_component_scope,
};
use crate::design::decode::scopes::axial_assembly::bind_axial_assembly_operand_targets;
use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAxialOperandTarget;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

/// The targets of the two operands of `scope`, where both are axial.
fn axial_targets(scope: &DesignParameterScope) -> Option<[DesignAssemblyAxialOperandTarget; 2]> {
    let cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyAlignmentForm::Qualified(
        operands,
    ) = scope.assembly_alignment()?.form.as_ref()?
    else {
        return None;
    };
    let [first, second] = operands.each_ref().map(|operand| match &operand.qualifier {
        cadmpeg_f3d_native::records::feature::assembly::DesignAssemblyOperandQualifier::AxialTarget {
            target,
        } => Some(target.clone()),
        _ => None,
    });
    Some([first?, second?])
}

/// A joint of the insert of the role `role` with a joint origin of the document
/// root, the bytes of its operand, and its scopes.
fn joint_with_a_root_origin(role: &str) -> (Vec<u8>, [DesignParameterScope; 2]) {
    let first_transform =
        cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY.rows();
    let mut second_transform =
        cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY.rows();
    second_transform[1][3] = 2.5;
    let mut bytes = vec![0; 705];
    let members = append_axial_test_component_operand(
        &mut bytes,
        70,
        [10, 30],
        first_transform,
        7_001,
        role,
        false,
    );
    let mut assembly = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:assembly#500",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Assemble,
        500,
    )
    .unwrap();
    assembly
        .try_edit(|draft| {
            draft.frame_length = 705;
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                    members.into_iter().chain([90, 91]).collect(),
                );
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Assemble(slot)
    | cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::AsBuilt(slot) =
        assembly.payload_mut()
    {
        *slot = Some(axial_test_alignment([first_transform, second_transform]));
    }
    let mut origin = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:joint-origin#80",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::JointOrigin,
        80,
    )
    .unwrap();
    origin.with_joint_origin_transform(second_transform.try_into().unwrap());
    (bytes, [assembly, origin])
}

/// The relation of the insert `insert`, whose item has the state flags `flags`.
fn relation(bytes: &mut Vec<u8>, insert: u32, flags: [u8; 2]) {
    let reference = |bytes: &mut Vec<u8>, target: u32| {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(target).to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
    };
    indexed_header(bytes, *b"325", insert + 1);
    bytes.extend_from_slice(&[0; 10]);
    reference(bytes, insert + 2);
    bytes.extend_from_slice(&flags);
    reference(bytes, insert + 3);
    bytes.push(0);
    reference(bytes, insert);
}

/// Two inserts of one design carry one role. The operand takes the one whose
/// relation has clear state flags.
#[test]
fn an_axial_operand_takes_the_active_one_of_several_inserts_of_its_role() {
    let role = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let (operand, [assembly, origin]) = joint_with_a_root_origin(role);
    let inserts = [200, 300].map(|record| {
        let mut scope = axial_test_component_scope(record, role);
        scope
            .try_edit(|draft| {
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                        record + 1,
                    ]);
                draft.layout_fixture_references();
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    });
    for (flags, expected) in [
        ([[0, 0], [1, 0]], Some(200)),
        ([[0, 1], [0, 0]], Some(300)),
        ([[0, 0], [0, 0]], None),
        ([[1, 0], [1, 0]], None),
    ] {
        let mut bytes = operand.clone();
        for (insert, flags) in [200, 300].into_iter().zip(flags) {
            relation(&mut bytes, insert, flags);
        }
        indexed_header(&mut bytes, *b"261", 301);
        let [first, second] = inserts.clone();
        let mut scopes = vec![assembly.clone(), first, second, origin.clone()];
        let mut losses = Vec::new();
        bind_axial_assembly_operand_targets(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &mut scopes,
            &mut losses,
        )
        .unwrap();
        let selected = axial_targets(&scopes[0]).map(|[target, _]| match target {
            DesignAssemblyAxialOperandTarget::ComponentInsertOccurrence {
                component_insert_scope_record_index,
                ..
            } => component_insert_scope_record_index,
            DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin { .. } => {
                panic!("the first operand must select a component insertion")
            }
        });
        assert_eq!(selected, expected, "{flags:?}");
        let assumed = crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed.kind();
        assert_eq!(losses.len(), usize::from(expected.is_some()));
        assert!(losses.iter().all(|loss| loss.code == assumed));
    }
}
