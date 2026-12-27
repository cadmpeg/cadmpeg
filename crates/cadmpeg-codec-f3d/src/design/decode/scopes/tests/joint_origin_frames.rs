// SPDX-License-Identifier: Apache-2.0
//! The frames that assemblies store for a `JointOrigin`.

use super::super::axial_assembly::bind_joint_origin_frames_from_assemblies;
use crate::loss::F3dLossCode;
use crate::test_support::translation;
use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use std::collections::HashSet;

const ORIGIN: u32 = 90;

fn scope(kind: DesignFeatureKind, record: u32) -> DesignParameterScope {
    DesignParameterScope::try_empty(
        &format!("f3d:Design/BulkStream.dat:scope#{record}"),
        kind,
        record,
    )
    .unwrap()
}

fn assembly(record: u32, x: f64) -> DesignParameterScope {
    let frame = |reference_record_index, x| DesignAssemblyOperandFrame {
        reference_record_index,
        reference_offset: 1,
        transform: translation(x, 0.0, 0.0).try_into().unwrap(),
        transform_offset: 40,
    };
    let mut scope = scope(DesignFeatureKind::Assemble, record);
    let DesignScopePayloadMut::Assemble(slot) = scope.payload_mut() else {
        panic!("an Assemble scope")
    };
    *slot = Some(
        DesignAssemblyAlignment::try_new(
            0.0,
            [0.0; 3],
            Vec::new(),
            Some(DesignAssemblyAlignmentForm::Frames {
                frames: [frame(ORIGIN, x), frame(record + 1, 0.0)],
            }),
        )
        .unwrap(),
    );
    scope
}

#[test]
fn assemblies_that_store_different_frames_of_a_joint_origin_are_one_loss() {
    for (second, bound) in [(1.0, true), (2.0, false)] {
        let mut scopes = [
            assembly(10, 1.0),
            assembly(20, second),
            scope(DesignFeatureKind::JointOrigin, ORIGIN),
        ];
        let mut losses = Vec::new();
        bind_joint_origin_frames_from_assemblies(&[], &mut scopes, &HashSet::new(), &mut losses);
        assert_eq!(scopes[2].joint_origin_frame().is_some(), bound);
        let expected = (!bound).then(|| F3dLossCode::AssemblyJointOriginFramesDisagree.kind());
        assert_eq!(
            losses.iter().map(|loss| &loss.code).collect::<Vec<_>>(),
            expected.iter().collect::<Vec<_>>()
        );
    }
}
