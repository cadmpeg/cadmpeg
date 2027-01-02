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

/// A 336-byte record of `record_index` whose marked reference at offset 45
/// starts with `marker`.
fn push_frame_record(bytes: &mut Vec<u8>, record_index: u32, marker: u8) {
    let start = bytes.len();
    crate::test_support::indexed_header(bytes, *b"301", record_index);
    bytes.resize(start + 336, 0);
    bytes[start + 45] = marker;
    bytes[start + 46..start + 50].copy_from_slice(&7_u32.to_le_bytes());
    for (lane, value) in translation(1.0, 2.0, 3.0).iter().flatten().enumerate() {
        let at = start + 60 + lane * 8;
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    crate::test_support::indexed_header(bytes, *b"259", record_index);
}

#[test]
fn a_record_without_the_marked_reference_leaves_the_other_joint_origin_frame() {
    for markers in [[1, 0], [0, 1]] {
        let mut bytes = Vec::new();
        for (record_index, marker) in [11, 12].into_iter().zip(markers) {
            push_frame_record(&mut bytes, record_index, marker);
        }
        let mut scope = scope(DesignFeatureKind::JointOrigin, ORIGIN);
        scope
            .try_edit(|draft| {
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![11, 12]);
                draft.layout_fixture_frame();
            })
            .unwrap();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let frame = super::super::work_geometry::exact_joint_origin_frame(&bytes, &records, &scope);
        assert!(frame.is_some(), "{markers:?}");
    }
}
