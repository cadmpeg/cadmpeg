// SPDX-License-Identifier: Apache-2.0

use super::{sketch_and_extrude_from, timeline_feature, typed_timeline};
use crate::loss::SldprtLossCode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;

#[test]
fn an_extrude_keeps_a_native_profile_and_explicit_direction() {
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_ir::design::selection::Picks;

    let (mut ir, native) = sketch_and_extrude_from(
        br#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">10mm</Dimension></Extrusion></Keywords>"#,
    );
    let definition = json::from_value(cadmpeg_core::json!({"kind": "operation", "value": {
        "kind": "extrude", "value": {
            "profile": {"kind": "planar", "value": {"kind": "native", "value": "profile"}},
            "direction": {"kind": "explicit", "vector": {"x": 0.0, "y": 0.0, "z": 2.0}},
            "start": {"kind": "profile_plane"},
            "extent": {"kind": "one_sided", "side": {"termination": {"kind": "blind", "length": 10.0}}},
            "op": "new_body", "solid": true
        }
    }})).unwrap();
    ir.model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap()
        .evaluation
        .edit(|current, _| *current = definition);
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let FeatureOperation::Extrude(extrude) =
        &timeline_feature(&timeline, "Boss").definition.operation
    else {
        panic!("expected typed extrude");
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert!(extrude.profile.native.is_some());
    let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction else {
        panic!("expected explicit direction");
    };
    assert_eq!(direction.resolved.unwrap().as_raw().z, 1.0);
    assert!(
        matches!(direction.inputs.as_slice(), [cadmpeg_ir::design::construction::ConstructionInput {
        role: None, reference: Some(cadmpeg_ir::design::construction::InputReference::Picks(selection)), ..
    }] if matches!(selection.picks, Picks::Unread))
    );
    assert_eq!(
        typed.direction_reference_unread.unwrap().code,
        SldprtLossCode::DesignExtrudeDirectionReferenceUnread.kind()
    );
}

#[test]
fn a_drafted_extrude_retains_its_angle_and_reports_the_unread_sense() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::features::extents::ExtrudeExtent;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation as OldOperation};
    use cadmpeg_ir::scalar::{Angle, SlopeAngle};

    let (mut ir, native) = sketch_and_extrude_from(
        br#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">10mm</Dimension><Dimension Name="Draft">10deg</Dimension></Extrusion></Keywords>"#,
    );
    let feature = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    feature.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Extrude {
            extent: ExtrudeExtent::OneSided { side },
            ..
        }) = definition
        else {
            panic!("expected extrusion")
        };
        side.draft =
            Some(SlopeAngle::try_from(Angle::new(10.0_f64.to_radians()).unwrap()).unwrap());
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Boss");
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("expected typed extrusion")
    };
    let parameter = entries.owned(&feature.id, "Draft").unwrap();
    assert_eq!(
        extrude
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:draft_angle")),
        Some(&NativeOption::Angle(Dimension::Parameter(
            parameter.clone()
        )))
    );
    assert!(extrude.draft.is_none());
    assert_eq!(
        typed.draft_sense_unread.unwrap().code,
        SldprtLossCode::DesignExtrudeDraftSenseUnread.kind()
    );
}

#[test]
fn an_offset_from_face_extrude_retains_its_offset_and_reports_the_unread_sense() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::features::extents::{ExtrudeExtent, LinearTermination};
    use cadmpeg_ir::features::selections::FaceSelection;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation as OldOperation};
    use cadmpeg_ir::scalar::PositiveLength;
    let (mut ir, native) = sketch_and_extrude_from(
        br#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">3mm</Dimension></Extrusion></Keywords>"#,
    );
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Extrude {
            extent: ExtrudeExtent::OneSided { side },
            ..
        }) = definition
        else {
            panic!("expected extrusion")
        };
        side.termination = LinearTermination::OffsetFromFace {
            face: FaceSelection::Native("face".into()),
            offset: PositiveLength::new(3.0).unwrap(),
        };
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Boss");
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("expected typed extrusion")
    };
    let parameter = entries.owned(&feature.id, "Depth").unwrap();
    assert_eq!(
        extrude
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:face_offset")),
        Some(&NativeOption::Length(Dimension::Parameter(
            parameter.clone()
        )))
    );
    assert_eq!(
        typed.offset_sense_unread.unwrap().code,
        SldprtLossCode::DesignExtrudeOffsetSenseUnread.kind()
    );
}

#[test]
fn a_through_next_extrude_retains_its_native_limit() {
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::features::extents::{ExtrudeExtent, LinearTermination};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation as OldOperation};
    let (mut ir, native) = sketch_and_extrude_from(
        br#"<Keywords Name="Block"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Extrusion Name="Boss" Type="BossExtrude" id="7"/></Keywords>"#,
    );
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Extrude {
            extent: ExtrudeExtent::OneSided { side },
            ..
        }) = definition
        else {
            panic!("expected extrusion")
        };
        side.termination = LinearTermination::ThroughNext {};
    });
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Boss");
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("expected typed extrusion")
    };
    assert!(
        matches!(&extrude.span, Some(Span::Between { end, .. }) if matches!(&**end, Limit::Native(name) if name.as_str() == "sldprt:ThroughNext"))
    );
    assert_eq!(
        typed.through_next_unmapped.unwrap().code,
        SldprtLossCode::DesignExtrudeThroughNextUnmapped.kind()
    );
}
