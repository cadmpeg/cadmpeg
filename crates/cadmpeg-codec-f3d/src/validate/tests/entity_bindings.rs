// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

fn validation_entity_header(
    references: Vec<cadmpeg_f3d_native::records::identity::Located<u32>>,
) -> cadmpeg_f3d_native::records::entity_header::DesignEntityHeader {
    use cadmpeg_f3d_native::records::entity_header::{
        DesignEntityHeader, DesignEntityRegistration, SketchHeaderReferences,
    };
    use cadmpeg_f3d_native::records::identity::{DesignEntityId, ReferenceRun};
    DesignEntityHeader {
        id: "f3d:Design/BulkStream.dat:entity-header#1".into(),
        byte_offset: 10,
        entity_id: DesignEntityId::from_parts("sketch", 1),
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "112".to_owned(),
        )
        .unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH.into()),
            (!references.is_empty()).then_some(SketchHeaderReferences {
                record_reference: None,
                record_reference_offset: 10,
                references,
            }),
            ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    }
}

fn validation_placement(
    scope_record_index: Option<u32>,
    ordinal: Option<u32>,
    member: bool,
) -> cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement {
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement, DesignSketchVisibility,
    };
    DesignSketchPlacement {
        id: "f3d:Design/BulkStream.dat:sketch-placement#1".into(),
        scope_record_index,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::from_parts("sketch", 1),
        visibility: ordinal.map(|ordinal| {
            let mut visibility =
                DesignSketchVisibility::new(std::num::NonZeroU32::new(ordinal).unwrap(), 100, true)
                    .unwrap();
            visibility.ordinal_collection = std::num::NonZeroU64::new(100);
            visibility
        }),
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "112".to_owned(),
        )
        .unwrap(),
        record_index: 1,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "112".to_owned(),
        )
        .unwrap(),
        frame: DesignSketchFrame::new(
            10,
            if member {
                DesignSketchFrameForm::MemberCompact {
                    paired_byte_offset: 20,
                }
            } else {
                DesignSketchFrameForm::ScopeCompact
            },
        )
        .unwrap(),
    }
}

fn placement_native(
    placement: cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement,
) -> cadmpeg_f3d_native::native::F3dNative {
    let mut native = cadmpeg_f3d_native::native::F3dNative::default();
    if placement.visibility.is_some() {
        add_ordinal_collection_types(&mut native);
        native
            .design_entity_headers
            .push(validation_entity_header(Vec::new()));
    }
    native.design_sketch_placements.push(placement);
    native
}

fn add_ordinal_collection_types(native: &mut cadmpeg_f3d_native::native::F3dNative) {
    use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    native.design_types.push(
        SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".into(),
            SegmentTypeData {
                byte_offset: 0,
                type_guid: "5275CBA4-3D7D-40DC-A651-1DFF3FC8AFBF"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                type_guid_offset: 4,
                base_type_guid: BaseTypeGuid::Guid {
                    value: "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    offset: 44,
                },
                version: 4,
                version_offset: 80,
                module: "Geometry".into(),
                entities: cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(vec![
                    100, 200,
                ]),
            },
        )
        .unwrap(),
    );
}

#[test]
fn null_reference_compact_placement_validator_and_wire_admission_agree() {
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    let mut placement = validation_placement(None, None, true);
    placement.frame = DesignSketchFrame::new(
        10,
        DesignSketchFrameForm::MemberNullCompact {
            paired_byte_offset: 20,
        },
    )
    .unwrap();
    let mut wire = json::to_value(&placement).unwrap();
    assert_eq!(wire["frame_length"], 24);
    assert_eq!(
        json::from_value::<DesignSketchPlacement>(wire.clone()).unwrap(),
        placement
    );
    wire["transform"][0][3] = 1.0.into();
    assert!(json::from_value::<DesignSketchPlacement>(wire.clone()).is_err());
    wire["transform"][0][3] = 0.0.into();
    wire["frame_length"] = 23.into();
    assert!(json::from_value::<DesignSketchPlacement>(wire).is_err());
    crate::test_support::with_decode_context(|ctx| {
        let ir = cadmpeg_ir::document::CadIr::empty();
        let native = placement_native(placement);
        let ctx = super::validation_ctx(&ir, &native, ctx);
        let mut findings = Vec::new();
        super::super::sketches::validate_sketch_placements(&ctx, &mut findings);
        assert!(findings.is_empty());
    });
}

#[test]
fn typed_profile_compact_placement_validator_and_wire_admission_agree() {
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    let mut placement = validation_placement(None, None, true);
    placement.frame = DesignSketchFrame::new(
        10,
        DesignSketchFrameForm::MemberTypedCompact {
            paired_byte_offset: 20,
        },
    )
    .unwrap();
    let mut wire = json::to_value(&placement).unwrap();
    assert_eq!(wire["frame_length"], 74);
    assert!(json::from_value::<DesignSketchPlacement>(wire.clone()).is_ok());
    wire["transform"][0][3] = 1.0.into();
    assert!(json::from_value::<DesignSketchPlacement>(wire.clone()).is_err());
    wire["transform"][0][3] = 0.0.into();
    wire["frame_length"] = 73.into();
    assert!(json::from_value::<DesignSketchPlacement>(wire).is_err());
    crate::test_support::with_decode_context(|ctx| {
        let ir = cadmpeg_ir::document::CadIr::empty();
        let native = placement_native(placement);
        let ctx = super::validation_ctx(&ir, &native, ctx);
        let mut findings = Vec::new();
        super::super::sketches::validate_sketch_placements(&ctx, &mut findings);
        assert!(findings.is_empty());
    });
}
