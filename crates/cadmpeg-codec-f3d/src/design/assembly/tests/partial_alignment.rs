// SPDX-License-Identifier: Apache-2.0

use crate::design::components::ComponentInserts;
use crate::loss::F3dLossCode;
use crate::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignJointFrameSense,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_core::serde_erase::json;

const SCOPE: &str = "f3d:Design/BulkStream.dat:design-parameter-scope#3";

/// A scope with two operand frames, the stored `sense` of the frames, and no
/// operand path.
fn scope(kind: DesignFeatureKind, sense: Option<DesignJointFrameSense>) -> DesignParameterScope {
    let frame = |reference_record_index| DesignAssemblyOperandFrame {
        reference_record_index,
        reference_offset: 0,
        transform: json::from_value(cadmpeg_core::json!([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]))
        .unwrap(),
        transform_offset: 0,
    };
    let alignment = DesignAssemblyAlignment::try_new(
        0.0,
        [0.0; 3],
        Vec::new(),
        Some(DesignAssemblyAlignmentForm::Frames {
            frames: [frame(40), frame(41)],
        }),
    )
    .unwrap()
    .with_frame_sense(sense);
    let mut scope = DesignParameterScope::empty(SCOPE, kind, 3);
    let (DesignScopePayloadMut::Assemble(slot) | DesignScopePayloadMut::AsBuilt(slot)) =
        scope.payload_mut()
    else {
        panic!("assembly scope")
    };
    *slot = Some(alignment);
    scope
}

/// The number of joints and the texts of the partial-alignment losses.
fn project(scope: DesignParameterScope) -> (usize, Vec<String>) {
    let projection = crate::design::assembly::project_assembly_joints(
        &[scope],
        &[],
        &ComponentInserts::default(),
        &[],
    );
    let partial = projection
        .losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::AssemblyAlignmentPartial.kind())
        .map(|loss| loss.message)
        .collect();
    (projection.joints.len(), partial)
}

#[test]
fn an_as_built_scope_with_frames_and_a_sense_but_no_operand_path_is_partial() {
    let (joints, partial) = project(scope(
        DesignFeatureKind::AsBuilt,
        Some(DesignJointFrameSense::Opposed),
    ));
    assert_eq!(joints, 0);
    let [message] = partial.as_slice() else {
        panic!("expected one loss, got {partial:?}")
    };
    assert!(message.starts_with("1 Design assembly joint scope(s) were retained natively"));
}

#[test]
fn an_assemble_scope_with_frames_and_a_sense_projects_its_connectors() {
    let (joints, partial) = project(scope(
        DesignFeatureKind::Assemble,
        Some(DesignJointFrameSense::Opposed),
    ));
    assert_eq!(joints, 1);
    assert!(partial.is_empty());
}
