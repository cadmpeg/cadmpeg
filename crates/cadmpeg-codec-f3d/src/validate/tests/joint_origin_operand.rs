// SPDX-License-Identifier: Apache-2.0
//! Assembly operand frames that name a `JointOrigin` scope.

use std::collections::HashMap;

use crate::layout::assembly_class_307_264_joint_origin_scope as class_307;
use crate::native::F3dNative;
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::assembly::{
    DesignAssemblyAxialOperandTarget, DesignAssemblyOperandFrame, DesignAssemblyOperandQualifier,
};
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginTransform, DesignParameterScope, DesignScopePayload,
};
use crate::records::feature::work_geometry::joint_origin::DesignJointOriginCarrierEvidence;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::validate::assembly::{
    valid_axial_assembly_targets, valid_class_307_joint_origin_qualifier,
};
use crate::validate::design_stream;
use cadmpeg_core::decode::u64_from_index;

const ORIGIN: u32 = 80;

/// A class-307 origin with the identity frame. `marker` is the identity marker
/// of its version-16 carrier.
fn origin(marker: Option<u8>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#80",
        DesignFeatureKind::JointOrigin,
        ORIGIN,
    );
    scope
        .try_edit(|draft| {
            draft.class_tag = "307".to_owned().try_into().unwrap();
            draft.paired_class_tag = "264".to_owned().try_into().unwrap();
            draft.byte_offset = 1_000;
            draft.frame_length = u64_from_index(class_307::LEN);
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
            draft.payload = DesignScopePayload::JointOrigin(Some(DesignJointOriginTransform {
                joint_origin_transform: SketchPlacementMatrix::IDENTITY,
                joint_origin_transform_offset: 0,
                reference: None,
                carrier: marker.map(|marker| {
                    let mut prefix = vec![0; 57];
                    prefix.push(marker);
                    DesignJointOriginCarrierEvidence {
                        frame_length: 260,
                        prefix: prefix.into(),
                        scope_backlink: [0; 11].into(),
                    }
                }),
            }));
        })
        .unwrap();
    scope
}

#[test]
fn an_origin_with_the_identity_marker_is_the_operand_of_each_stored_frame() {
    let mut moved = SketchPlacementMatrix::IDENTITY.rows();
    moved[1][3] = 2.5;
    let moved = SketchPlacementMatrix::try_from(moved).unwrap();
    for (transform, marker, valid) in [
        (SketchPlacementMatrix::IDENTITY, None, true),
        (SketchPlacementMatrix::IDENTITY, Some(1), true),
        (moved, None, false),
        (moved, Some(0), false),
        (moved, Some(1), true),
    ] {
        let scope = origin(marker);
        let stream = design_stream(&scope.id).to_owned();
        let header = DesignRecordHeader {
            id: format!("{stream}:design-record-header#{ORIGIN}"),
            record_index: ORIGIN,
            byte_offset: scope.byte_offset(),
            class_tag: scope.class_tag.clone(),
        };
        let headers = HashMap::from([((stream.as_str(), ORIGIN), &header)]);
        let qualifier = DesignAssemblyOperandQualifier::JointOrigin {
            scope_record_index: ORIGIN,
            class_tag: scope.class_tag.clone(),
            byte_offset: scope.byte_offset(),
            paired_class_tag: scope.paired_class_tag.clone(),
            paired_byte_offset: scope.paired_byte_offset(),
        };
        let native = F3dNative {
            design_parameter_scopes: vec![scope],
            ..Default::default()
        };
        let frame = DesignAssemblyOperandFrame {
            reference_record_index: ORIGIN,
            reference_offset: 0,
            transform,
            transform_offset: 0,
        };
        assert_eq!(
            valid_class_307_joint_origin_qualifier(&native, &headers, &stream, &frame, &qualifier),
            valid,
            "class 307, marker {marker:?}"
        );
        let target = DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
            scope_record_index: ORIGIN,
        };
        let assembly = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#3",
            DesignFeatureKind::Assemble,
            3,
        );
        assert_eq!(
            valid_axial_assembly_targets(
                &native,
                &headers,
                &stream,
                &assembly,
                &[frame.clone(), frame],
                &[&target, &target],
            ),
            valid,
            "axial, marker {marker:?}"
        );
    }
}
