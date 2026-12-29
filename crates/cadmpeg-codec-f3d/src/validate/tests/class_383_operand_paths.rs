// SPDX-License-Identifier: Apache-2.0
//! Validation of class-383/258 Assemble operand paths.

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
    DesignAssemblyOperandPath, DesignAssemblyOperandPathLink, DesignAssemblyOperandQualifier,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::{Located, ReferenceRun};
use cadmpeg_f3d_native::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

use crate::layout::{
    assembly_class_383_258_frame_359_identity as class_383_identity,
    assembly_class_383_258_frame_378_carrier as class_383_carrier,
    assembly_class_383_258_scope_1011 as class_383_scope,
};
use crate::validate::parameter_scopes::validate_parameter_scopes;

fn header(record_index: u32, class_tag: &str, byte_offset: u64) -> DesignRecordHeader {
    DesignRecordHeader {
        id: format!("f3d:Design/BulkStream.dat:design-record-header#{record_index}"),
        record_index,
        class_tag: class_tag.to_owned().try_into().unwrap(),
        byte_offset,
    }
}

fn operand(
    scope_offset: u64,
    ref_offset: usize,
    matrix_offset: usize,
    carrier_index: u32,
    carrier_offset: u64,
    wrapper_index: u32,
    wrapper_offset: u64,
) -> (DesignAssemblyOperandFrame, DesignAssemblyOperandQualifier) {
    let tag = |s: &str| DesignClassTag::try_from(s.to_owned()).unwrap();
    let frame = DesignAssemblyOperandFrame {
        reference_record_index: carrier_index,
        reference_offset: scope_offset + u64_from_index(ref_offset) + 1,
        transform: SketchPlacementMatrix::IDENTITY,
        transform_offset: scope_offset + u64_from_index(matrix_offset),
    };
    let occ_guid_offset = wrapper_offset + u64_from_index(class_383_identity::OCCURRENCE_GUID) + 4;
    let id_guid_offset = wrapper_offset + u64_from_index(class_383_identity::IDENTITY_GUID) + 4;
    let path = DesignAssemblyOperandPath::try_new(
        DesignAssemblyOperandPathLink {
            locator_reference_offset: frame.reference_offset,
            locator_record_index: carrier_index,
            locator_class_tag: tag("378"),
            locator_byte_offset: carrier_offset,
            locator_scope_reference_offset: carrier_offset
                + u64_from_index(class_383_carrier::SCOPE_REFERENCE)
                + 1,
            wrapper_record_index: wrapper_index,
            wrapper_reference_offset: wrapper_offset - 100,
            wrapper_class_tag: tag("359"),
            wrapper_byte_offset: wrapper_offset,
            path_reference_offset: occ_guid_offset,
        },
        wrapper_index,
        tag("359"),
        wrapper_offset,
        vec![Located {
            value: "00000000-0000-0000-0000-000000000001"
                .to_owned()
                .try_into()
                .unwrap(),
            offset: occ_guid_offset,
        }],
        vec![Located {
            value: "00000000-0000-0000-0000-000000000002"
                .to_owned()
                .try_into()
                .unwrap(),
            offset: id_guid_offset,
        }],
    )
    .unwrap();
    (
        frame,
        DesignAssemblyOperandQualifier::OccurrencePath { path },
    )
}

#[test]
fn class_383_assemble_scope_with_class_378_locators_is_valid() {
    let stream = "f3d:Design/BulkStream.dat";
    let scope_index = 100;
    let scope_offset = 10_000u64;
    let frame_length = u64_from_index(class_383_scope::LEN);
    let scope_id = format!("{stream}:design-parameter-scope#{scope_index}");
    let mut scope =
        DesignParameterScope::try_empty(&scope_id, DesignFeatureKind::Assemble, scope_index)
            .unwrap();
    scope.class_tag = "383".to_owned().try_into().unwrap();
    scope.paired_class_tag = "258".to_owned().try_into().unwrap();

    let members: Vec<u32> = (101..139).collect();
    let mut headers = vec![header(scope_index, "383", scope_offset)];
    let mut next_offset = 1_000u64;
    for &index in &members {
        headers.push(header(index, "284", next_offset));
        next_offset += 100;
    }

    let first_carrier = members[24];
    let first_wrapper = members[13];
    let first_wrapper_offset = 2_000u64;
    let first_carrier_offset = 3_000u64;
    let second_carrier = members[37];
    let second_wrapper = members[26];
    let second_wrapper_offset = 4_000u64;
    let second_carrier_offset = 5_000u64;

    let (first_frame, first_qualifier) = operand(
        scope_offset,
        class_383_scope::FIRST_OPERAND_REFERENCE,
        40,
        first_carrier,
        first_carrier_offset,
        first_wrapper,
        first_wrapper_offset,
    );
    let (second_frame, second_qualifier) = operand(
        scope_offset,
        class_383_scope::SECOND_OPERAND_REFERENCE,
        180,
        second_carrier,
        second_carrier_offset,
        second_wrapper,
        second_wrapper_offset,
    );

    let owner_ordinals = [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 20, 21, 22, 23, 33, 34, 35, 36,
    ];
    let owners = owner_ordinals
        .iter()
        .enumerate()
        .map(|(ordinal, &ref_ordinal)| {
            let ordinal_u64 = u64_from_index(ordinal);
            let ordinal_u32 = u32::try_from(ordinal).unwrap();
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                id: format!("{stream}:design-parameter-owner#{}", members[ref_ordinal]),
                byte_offset: 100 + ordinal_u64 * 10,
                frame_length: 103,
                class_tag: "284".to_owned().try_into().unwrap(),
                record_index: members[ref_ordinal],
                scope_record_index: scope_index,
                local_ordinal: ordinal_u32,
                evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap(),
                evaluated_value_offset: 140 + ordinal_u64 * 10,
                parameter_record_index: members[ref_ordinal] + 1,
                owned_ordinal: 0,
                variant: None,
                companion_record_index: members[ref_ordinal] + 2,
            })
            .unwrap()
        })
        .collect::<Vec<_>>();

    let alignment_owner_ids: Vec<u32> = members[8..12].to_vec();
    scope
        .try_edit(|draft| {
            draft.byte_offset = scope_offset;
            draft.frame_length = frame_length;
            draft.paired_byte_offset = scope_offset + frame_length;
            draft.reference_count_offset = scope_offset + 9;
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
            if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayload::Assemble(
                payload,
            ) = &mut draft.payload
            {
                let alignment_owners = alignment_owner_ids
                    .iter()
                    .enumerate()
                    .map(|(i, &value)| Located {
                        value,
                        offset: 220 + u64_from_index(i) * 10,
                    })
                    .collect();
                let alignment = DesignAssemblyAlignment::try_new(
                    0.0,
                    [0.0, 0.0, 0.0],
                    alignment_owners,
                    Some(DesignAssemblyAlignmentForm::qualified(
                        [first_frame, second_frame],
                        [first_qualifier, second_qualifier],
                    )),
                )
                .unwrap();
                *payload = Some(alignment);
            }
        })
        .unwrap();

    let DesignScopePayloadMut::Assemble(_) = scope.payload_mut() else {
        panic!("Assemble scope");
    };

    let native = F3dNative {
        design_record_headers: headers,
        design_parameter_scopes: vec![scope],
        design_parameter_owners: owners,
        ..Default::default()
    };
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut findings = Vec::new();
    crate::test_support::with_decode_context(|service_ctx| {
        let ctx = super::super::Ctx::new(
            &ir,
            &native,
            service_ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        validate_parameter_scopes(&ctx, &mut findings).unwrap();
    });
    assert!(findings.is_empty(), "unexpected findings: {findings:?}");
}
