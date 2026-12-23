// SPDX-License-Identifier: Apache-2.0
//! The placement parameters of a joint operand that is no timeline item.

use cadmpeg_ir::design::parameter::ParameterOwner;

use super::{scope, timeline, STREAM};
use crate::loss::F3dLossCode;
use crate::records::feature::assembly::{
    DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyOperandFrame,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayload};
use crate::records::parameters::{
    DesignParameter, DesignParameterDraft, DesignParameterOwner, DesignParameterOwnerWire,
    DesignParameterSource,
};
use crate::records::sketch_placement::SketchPlacementMatrix;

const JOINT: u32 = 10;
pub(in crate::design_v11) const ORIGIN: u32 = 20;

pub(in crate::design_v11) fn joint() -> DesignParameterScope {
    let frames = [ORIGIN, 30].map(|reference_record_index| DesignAssemblyOperandFrame {
        reference_record_index,
        reference_offset: 0,
        transform: SketchPlacementMatrix::IDENTITY,
        transform_offset: 0,
    });
    let form = DesignAssemblyAlignmentForm::Frames { frames };
    DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{JOINT}"),
        DesignScopePayload::Assemble(Some(
            DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), Some(form)).unwrap(),
        )),
        JOINT,
    )
}

/// The parameter record `record` of `role` and the owner record after it,
/// which `list` lists at `ordinal`.
fn owned(
    record: u32,
    role: &str,
    list: u32,
    ordinal: u32,
) -> (DesignParameter, DesignParameterOwner) {
    zero(record, role, "0.00 mm", list, ordinal)
}

/// As [`owned`], with the value zero of `expression`.
pub(in crate::design_v11) fn zero(
    record: u32,
    role: &str,
    expression: &str,
    list: u32,
    ordinal: u32,
) -> (DesignParameter, DesignParameterOwner) {
    let parameter = DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#{record}"),
        byte_offset: 0,
        class_tag: "301".to_owned().try_into().unwrap(),
        record_index: record,
        source_ordinal: record,
        source: DesignParameterSource::new(role.into(), Some(record + 1), None).unwrap(),
        expression: expression.into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(crate::records::identity::RecordedValue {
            value: "mm".to_owned(),
            offset: 70,
        }),
        name: format!("d{record}"),
        name_offset: 80,
        evaluated_value: 0.0,
        evaluated_value_offset: 90,
    })
    .unwrap();
    let owner = DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#{}", record + 1),
        byte_offset: 0,
        frame_length: 99,
        class_tag: "302".to_owned().try_into().unwrap(),
        record_index: record + 1,
        scope_record_index: list,
        local_ordinal: ordinal,
        evaluated_value: 0.0,
        evaluated_value_offset: 40,
        parameter_record_index: record,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: record + 2,
    })
    .unwrap();
    (parameter, owner)
}

/// The design states the parameters of the joint and those of its operand as
/// parameters of the joint feature, and omits none. The projection adds no
/// finding of the native validation.
#[test]
fn the_design_states_the_operand_parameters_of_a_joint_on_the_joint() {
    let mut scopes = [
        joint(),
        scope(STREAM, DesignFeatureKind::JointOrigin, ORIGIN),
    ];
    let (parameters, owners): (Vec<_>, Vec<_>) = [
        owned(100, "alignOffsetX", JOINT, 0),
        owned(110, "OffsetX", ORIGIN, 0),
        owned(120, "OffsetY", ORIGIN, 1),
    ]
    .into_iter()
    .unzip();
    crate::design::test_support::name_scope_references(&mut scopes[1], [111, 121]);
    let mut ir = cadmpeg_ir::CadIr::empty();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let mut losses = Vec::new();
    let stored = crate::test_support::with_decode_context(|ctx| {
        let native = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        native
            .set_arena(ctx, "design_parameter_scopes", &scopes)
            .unwrap();
        native
            .set_arena(ctx, "design_parameters", &parameters)
            .unwrap();
        native
            .set_arena(ctx, "design_parameter_owners", &owners)
            .unwrap();
        native
            .set_arena(
                ctx,
                "design_feature_timelines",
                &[timeline(STREAM, 0, &[u64::from(JOINT)])],
            )
            .unwrap();
        let stored = crate::validate::validate_native(ctx, &ir).unwrap();
        crate::design_v11::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
        stored
    });
    let joint = crate::record_ids::neutral_feature_id(&scopes[0]);
    let stated = ir
        .design
        .parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_ref().unwrap().as_str(),
                parameter.owner.clone(),
                parameter.position,
            )
        })
        .collect::<Vec<_>>();
    let owner = Some(ParameterOwner::Feature(joint));
    assert_eq!(
        stated,
        [
            ("d100", owner.clone(), Some(0)),
            ("d110", owner.clone(), None),
            ("d120", owner, None),
        ]
    );
    let [cadmpeg_ir::design::feature::Feature { definition, .. }] = &ir.design.features[..] else {
        panic!("one feature")
    };
    let (cadmpeg_ir::design::feature::FeatureOperation::Native { native_options, .. }
    | cadmpeg_ir::design::feature::FeatureOperation::Unresolved { native_options, .. }) =
        &definition.operation
    else {
        panic!("a native joint")
    };
    for parameter in &ir.design.parameters {
        let option = cadmpeg_ir::design::options::NativeOption::Length(
            cadmpeg_ir::design::dimension::Dimension::Parameter(parameter.id.clone()),
        );
        assert_eq!(
            native_options
                .values()
                .filter(|held| **held == option)
                .count(),
            1,
            "{native_options:?}"
        );
    }
    let codes = crate::test_support::loss_codes(&losses);
    assert!(codes.contains(&F3dLossCode::ParameterJointOriginOwnerAssumed.kind()));
    for omitted in [
        F3dLossCode::ParameterUnprojected,
        F3dLossCode::ParameterOwnerUnresolvedOmitted,
    ] {
        assert!(!codes.contains(&omitted.kind()), "{losses:?}");
    }
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "findings: {:?}", report.findings);
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).unwrap()
    });
    assert_eq!(findings, stored);
}
