// SPDX-License-Identifier: Apache-2.0

use crate::records::entity_header::{DesignEntityHeader, DesignEntityRegistration};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use crate::records::references::DesignClassTag;

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
const OWNER: u32 = 70;
const SKETCH_ENTITY: u32 = 201;

fn parameter(owner: Option<u32>, source_kind: &str, byte_offset: u64) -> DesignParameter {
    crate::records::parameters::DesignParameterDraft {
        id: format!(
            "{}:design-parameter#{byte_offset}",
            crate::ids::native_scope(STREAM)
        ),
        byte_offset,
        class_tag: "304".to_owned().try_into().unwrap(),
        record_index: 71,
        source_ordinal: 0,
        source: crate::records::parameters::DesignParameterSource::new(
            source_kind.to_owned(),
            owner,
            None,
        )
        .unwrap(),
        expression: "1 mm".to_owned(),
        expression_offset: byte_offset + 1,
        source_kind_offset: byte_offset + 2,
        unit: None,
        name: "p".to_owned(),
        name_offset: byte_offset + 3,
        evaluated_value: 0.1,
        evaluated_value_offset: byte_offset + 4,
    }
    .try_into()
    .unwrap()
}

#[test]
fn annotation_after_parameter_uses_its_physical_interval() {
    let dimension = parameter(Some(OWNER), "Linear Dimension-2", 500 + 10);
    let owner = DesignParameterOwner::from_parts(DesignParameterOwnerWire {
        id: crate::ids::native_design_parameter_owner_id(STREAM, 500),
        byte_offset: 500,
        frame_length: 104,
        class_tag: DesignClassTag::try_from("447".to_owned()).unwrap(),
        record_index: OWNER,
        scope_record_index: 9,
        local_ordinal: 0,
        evaluated_value: cadmpeg_ir::scalar::FiniteReal::try_from(0.1).unwrap(),
        evaluated_value_offset: 500 + 40,
        parameter_record_index: dimension.record_index,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: 72,
    })
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!(
            "{}:parameter-companion#72",
            crate::ids::native_scope(STREAM)
        ),
        500 + 20,
        DesignClassTag::try_from("408".to_owned()).unwrap(),
        72,
        OWNER,
        std::num::NonZeroU64::MIN,
        500 + 30,
    );
    let entity = DesignEntityHeader {
        id: format!(
            "{}:entity#{SKETCH_ENTITY}",
            crate::ids::native_scope(STREAM)
        ),
        byte_offset: 0,
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{SKETCH_ENTITY}"))
            .unwrap(),
        class_tag: DesignClassTag::try_from("269".to_owned()).unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(crate::records::entity_header::DESIGN_MODULE_SKETCH.to_owned()),
            None,
            crate::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    };

    let frame = crate::records::dimensions::DesignDimensionAnnotationFrame::try_new(
        crate::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!(
                "{}:design-dimension-annotation-frame#100",
                crate::ids::native_scope(STREAM)
            ),
            companion_record_index: None,
            governing_companion_record_index: 72,
            byte_offset: 100,
            class_tag: "298".to_owned().try_into().unwrap(),
            record_index: 388,
            frame_length: 59,
            operands: vec![
                crate::records::dimensions::DesignDimensionAnnotationOperand {
                    geometry_record_index: None,
                    geometry_reference_offset: 125,
                    role: 9,
                    role_offset: 135,
                },
            ],
            entity_genesis: None,
            metadata_absent: true,
            annotation_bytes: vec![],
            annotation_byte_offset: 140,
            governing_owner_record_index: OWNER,
            governing_owner_reference_offset: 141,
            return_members: vec![],
            paired_class_tag: "287".to_owned().try_into().unwrap(),
            paired_byte_offset: 159,
            owner_reference: SKETCH_ENTITY,
            owner_reference_offset: 179,
        },
    )
    .unwrap();
    let mut later_scope = DesignParameterScope::empty(
        &format!(
            "{}:design-parameter-scope#800",
            crate::ids::native_scope(STREAM)
        ),
        DesignFeatureKind::Sketch,
        9,
    );
    later_scope
        .try_edit(|draft| {
            draft.byte_offset += 800;
            draft.kind_offset += 800;
            draft.feature_ordinal_offset += 800;
            draft.reference_count_offset += 800;
            draft.reference_members = crate::records::identity::ReferenceRun::located(vec![
                crate::records::identity::Located {
                    value: 9,
                    offset: 814,
                },
            ]);
            draft.paired_byte_offset += 800;
        })
        .unwrap();
    for (source, parameter_offset, has_later_scope, expected) in [
        ("User Parameter", 0, false, 0),
        ("Linear Dimension-2", 0, false, 0),
        ("User Parameter", 150, false, 1),
        ("User Parameter", 200, false, 1),
        ("User Parameter", 0, true, 0),
        ("Linear Dimension-2", 0, true, 0),
        ("User Parameter", 150, true, 1),
        ("User Parameter", 200, true, 1),
    ] {
        let preceding_owner = (source != "User Parameter").then_some(90);
        let mut preceding = parameter(preceding_owner, source, parameter_offset);
        preceding.record_index = 5;
        let native = crate::native::F3dNative {
            design_parameters: vec![preceding, dimension.clone()],
            design_parameter_scopes: has_later_scope
                .then(|| later_scope.clone())
                .into_iter()
                .collect(),
            design_parameter_owners: vec![owner.clone()],
            design_parameter_companions: vec![companion.clone()],
            design_entity_headers: vec![entity.clone()],
            design_dimension_annotation_frames: vec![frame.clone()],
            ..Default::default()
        };
        crate::test_support::with_decode_context(|decode| {
            let ir = cadmpeg_ir::CadIr::empty();
            let ctx = crate::validate::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::validate_dimension_annotation_frames(&ctx, &mut findings);
            assert_eq!(
                findings.len(),
                expected,
                "{source} at {parameter_offset}, later scope: {has_later_scope}"
            );
        });
    }

    // The frame ends before the owner, and no parameter or scope precedes it.
    let unscoped = crate::design::test_support::typed_dimension_frame::unscoped_owner(
        OWNER,
        500,
        dimension.record_index,
        72,
    );
    for (owner, expected) in [(owner, 1), (unscoped, 0)] {
        let native = crate::native::F3dNative {
            design_parameters: vec![dimension.clone()],
            design_parameter_owners: vec![owner],
            design_parameter_companions: vec![companion.clone()],
            design_entity_headers: vec![entity.clone()],
            design_dimension_annotation_frames: vec![frame.clone()],
            ..Default::default()
        };
        crate::test_support::with_decode_context(|decode| {
            let ir = cadmpeg_ir::CadIr::empty();
            let ctx = crate::validate::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::validate_dimension_annotation_frames(&ctx, &mut findings);
            assert_eq!(findings.len(), expected);
        });
    }
}
