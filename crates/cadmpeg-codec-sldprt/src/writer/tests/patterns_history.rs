// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::history::resolved_features_payload;
use crate::test_support::history::resolved_features_payload_with_names;
use crate::test_support::history::sldprt_with_body_and_history;
use crate::test_support::history::sldprt_with_body_and_resolved_features;
use crate::test_support::native::sldprt_native;
use crate::test_support::native::update_sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::pmi::pmi_semantic_payload_record;
use crate::SldprtCodec;

const EPS_PATTERN_ANGLE: f64 = 1.0e-12;

fn decoded_object_names(payload: &[u8], parent: &str) -> Vec<crate::records::FeatureInputName> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(payload, &arena, &policy)
        .expect("test context");
    crate::resolved_features::names::object_names(&ctx, payload, parent)
        .expect("compute the object names")
}

/// Writes `ir` and asserts that the record that fails validation with
/// `finding` is written from the canonical side and named.
fn named_invalid(ir: &cadmpeg_ir::CadIr, fidelity: &cadmpeg_ir::SourceFidelity, finding: &str) {
    let report = crate::test_support::plan_fixture_with_native_envelope(
        cadmpeg_ir::codec::write::EncodeInput::new(ir, Some(fidelity)),
        cadmpeg_ir::codec::write::target::TargetRequest::Unnamed,
    )
    .unwrap()
    .write_to(&mut Vec::new())
    .unwrap();
    assert!(
        report.losses.iter().any(
            |loss| loss.code.local_code() == "record.invalid" && loss.message.contains(finding)
        ),
        "{:?}",
        report.losses
    );
}

#[test]
fn semantic_writer_round_trips_all_pattern_forms() {
    use cadmpeg_ir::features::{
        patterns::{PatternKind, PatternTransform},
        FeatureDefinition, FeatureOperation,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords>
            <Feature Name="Seed" Type="NativeSeed" id="7"/>
            <Pattern Name="Rows" Type="LinearPattern" id="18" Seeds="7" Direction="1,0,0"><Dimension Name="Count">3</Dimension><Dimension Name="Spacing">10mm</Dimension></Pattern>
            <Pattern Name="Ring" Type="CircularPattern" id="19" Seeds="7" AxisOrigin="0mm,0mm,0mm" AxisDirection="0,0,1"><Dimension Name="Count">4</Dimension><Dimension Name="Angle">360deg</Dimension></Pattern>
            <Mirror Name="Reflect" Type="Mirror" id="20" Seeds="7" PlaneOrigin="5mm,0mm,0mm" PlaneNormal="1,0,0"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let seed = decoded.ir().model.features[0].id.clone();
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Pattern {
            seeds,
            pattern: admitted_pattern,
        }) if matches!(admitted_pattern.definition(), PatternTransform::Linear {
                direction: Some(actual_direction),
                spacing: actual_spacing,
                count: 3,
                second: None,
                omitted_instances, ..
            } if omitted_instances.is_empty() && *actual_direction == Vector3::new(1.0, 0.0, 0.0)
                && (seeds == &[cadmpeg_ir::features::patterns::PatternSeed::Feature(seed.clone())]) && actual_spacing.get() == 10.0)
    ));
    assert!(matches!(
        decoded.ir().model.features[2].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Pattern {
            pattern: admitted_pattern,
            ..
        }) if matches!(admitted_pattern.definition(), PatternTransform::Circular {
                axis_origin,
                axis_dir,
                angle: value,
                count: 4,
            } if *axis_origin == Point3::new(0.0, 0.0, 0.0)
                && *axis_dir == Vector3::new(0.0, 0.0, 1.0)
                && (value.get() - std::f64::consts::TAU).abs() < EPS_PATTERN_ANGLE)
    ));
    assert!(matches!(
        decoded.ir().model.features[3].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Pattern {
            pattern: admitted_pattern,
            ..
        }) if matches!(admitted_pattern.definition(), PatternTransform::Mirror {
                plane_origin,
                plane_normal,
            } if *plane_origin == Point3::new(5.0, 0.0, 0.0)
                && *plane_normal == Vector3::new(1.0, 0.0, 0.0))
    ));

    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[1].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
            &mut updated_ir_edit_definition
        else {
            panic!("linear pattern");
        };
        let mut transform = pattern.definition().clone();
        let PatternTransform::Linear {
            direction,
            spacing,
            count,
            ..
        } = &mut transform
        else {
            panic!("pattern form");
        };
        *direction = Some(
            cadmpeg_ir::features::geometry::FeatureDirection3::new(Vector3::new(0.0, 1.0, 0.0))
                .unwrap(),
        );
        *spacing = cadmpeg_ir::scalar::PositiveLength::new(12.0).unwrap();
        *count = 5;
        *pattern = PatternKind::new(transform).unwrap();
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[2].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
            &mut updated_ir_edit_definition
        else {
            panic!("circular pattern");
        };
        let mut transform = pattern.definition().clone();
        let PatternTransform::Circular {
            axis_origin,
            angle,
            count,
            ..
        } = &mut transform
        else {
            panic!("pattern form");
        };
        *axis_origin =
            cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap();
        *angle = cadmpeg_ir::scalar::PositiveAngle::new(std::f64::consts::PI).unwrap();
        *count = 6;
        *pattern = PatternKind::new(transform).unwrap();
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[3].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
            &mut updated_ir_edit_definition
        else {
            panic!("mirror pattern");
        };
        let mut transform = pattern.definition().clone();
        let PatternTransform::Mirror {
            plane_origin,
            plane_normal,
        } = &mut transform
        else {
            panic!("pattern form");
        };
        *plane_origin =
            cadmpeg_ir::features::geometry::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0)).unwrap();
        *plane_normal =
            cadmpeg_ir::features::geometry::FeatureDirection3::new(Vector3::new(0.0, 1.0, 0.0))
                .unwrap();
        *pattern = PatternKind::new(transform).unwrap();
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
    }

    let mut inconsistent = decoded.ir().clone();
    inconsistent.model.features[1].dependencies.clear();
    named_invalid(
        &inconsistent,
        decoded.source_fidelity(),
        "pattern omits seed feature",
    );

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let features = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(features[1].properties["Seeds"], "7");
    assert_eq!(features[1].properties["Direction"], "0,1,0");
    assert_eq!(features[1].parameters["Spacing"], "12mm");
    assert_eq!(features[1].parameters["Count"], "5");
    assert_eq!(features[2].properties["AxisOrigin"], "1mm,2mm,3mm");
    assert_eq!(features[2].parameters["Count"], "6");
    assert_eq!(features[3].properties["PlaneOrigin"], "2mm,0mm,0mm");
    assert_eq!(features[3].properties["PlaneNormal"], "0,1,0");
}

#[test]
fn semantic_writer_round_trips_sparse_curve_driven_pattern() {
    use cadmpeg_ir::features::parameters::ParameterValue;
    use cadmpeg_ir::features::patterns::{PatternKind, PatternTransform};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="Curve Pattern1" Type="CrvPattern" id="169"><Dimension Name="D3">397.6</Dimension><Dimension Name="D1">16</Dimension></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Pattern {
            seeds,
            pattern: admitted_pattern,
        }) if matches!(admitted_pattern.definition(), PatternTransform::CurveDriven {
                path: None,
                spacing: actual_spacing,
                count: 16,
            } if (seeds.is_empty()) && actual_spacing.get() == 397.6)
    ));
    assert_eq!(
        decoded.ir().model.parameters[0].value,
        Some(ParameterValue::Length(Length::new(397.6).unwrap()))
    );
    assert_eq!(
        decoded.ir().model.parameters[1].value,
        Some(ParameterValue::Integer(16))
    );

    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[0].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
            &mut updated_ir_edit_definition
        else {
            panic!("curve-driven pattern");
        };
        let mut transform = pattern.definition().clone();
        let PatternTransform::CurveDriven { spacing, count, .. } = &mut transform else {
            panic!("pattern form");
        };
        *spacing = cadmpeg_ir::scalar::PositiveLength::new(250.0).unwrap();
        *count = 8;
        *pattern = PatternKind::new(transform).unwrap();
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.kind, "CrvPattern");
    assert_eq!(native.parameters["D3"], "250");
    assert_eq!(native.parameters["D1"], "8");
    assert!(!native.parameters.contains_key("Spacing"));
    assert!(!native.parameters.contains_key("Count"));
    assert!(!native.properties.contains_key("Seeds"));
    assert!(!native.properties.contains_key("Path"));
    assert!(
        matches!(&(regenerated.ir().model.features[0].evaluation.definition()),
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                pattern: admitted_pattern,
                ..
            }) if matches!(admitted_pattern.definition(), PatternTransform::CurveDriven {
                    path: None,
                    spacing: actual_spacing,
                    count: 8,
                } if actual_spacing.get() == 250.0)
        )
    );
}

#[test]
fn semantic_writer_round_trips_sparse_localized_linear_pattern() {
    use cadmpeg_ir::features::parameters::ParameterValue;
    use cadmpeg_ir::features::patterns::{PatternKind, PatternTransform};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Length;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="MatrizL1" Type="MatrizL" id="132"><Dimension Name="D1">15</Dimension><Dimension Name="D3">2.54</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moLPattern_c", "MatrizL1", 132)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Pattern {
            seeds,
            pattern: admitted_pattern,
        }) if matches!(admitted_pattern.definition(), PatternTransform::Linear {
                direction: None,
                spacing: actual_spacing,
                count: 15,
                second: None,
                omitted_instances, ..
            } if omitted_instances.is_empty() && (seeds.is_empty()) && actual_spacing.get() == 2.54)
    ));
    assert_eq!(
        decoded.ir().model.parameters[0].value,
        Some(ParameterValue::Integer(15))
    );
    assert_eq!(
        decoded.ir().model.parameters[1].value,
        Some(ParameterValue::Length(Length::new(2.54).unwrap()))
    );

    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[0].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
            &mut updated_ir_edit_definition
        else {
            panic!("localized linear pattern");
        };
        let mut transform = pattern.definition().clone();
        let PatternTransform::Linear { spacing, count, .. } = &mut transform else {
            panic!("pattern form");
        };
        *spacing = cadmpeg_ir::scalar::PositiveLength::new(3.5).unwrap();
        *count = 12;
        *pattern = PatternKind::new(transform).unwrap();
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.kind, "MatrizL");
    assert_eq!(native.input_class.as_deref(), Some("moLPattern_c"));
    assert_eq!(native.parameters["D1"], "12");
    assert_eq!(native.parameters["D3"], "3.5");
    assert!(!native.parameters.contains_key("Count"));
    assert!(!native.parameters.contains_key("Spacing"));
    assert!(!native.properties.contains_key("Seeds"));
    assert!(!native.properties.contains_key("Direction"));
    assert!(
        matches!(&(regenerated.ir().model.features[0].evaluation.definition()),
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                pattern: admitted_pattern,
                ..
            }) if matches!(admitted_pattern.definition(), PatternTransform::Linear {
                    direction: None,
                    spacing: actual_spacing,
                    count: 12,
                    second: None,
                    omitted_instances, ..
                } if omitted_instances.is_empty() && actual_spacing.get() == 3.5)
        )
    );
}

#[test]
fn semantic_writer_round_trips_pattern_count_pmi() {
    use cadmpeg_ir::features::parameters::{ParameterValue, PmiDimensionSubtype};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="MatrizL1" Type="MatrizL" id="132"><Dimension Name="D1">15</Dimension><Dimension Name="D3">2.54</Dimension></Feature></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moLPattern_c", "MatrizL1", 132)]),
    ));
    source.extend(make_block(
        0x0021_0049,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload_record(
            "D1@MatrizL1",
            "01234567-89ab-cdef-0123-456789abcdef",
            "",
            15.0,
            "<DIM>",
        ),
    ));
    source.extend(make_block(
        0x0021_004a,
        "Contents/PMISemanticDataDB",
        &pmi_semantic_payload_record(
            "D2@MatrizL1",
            "fedcba98-7654-3210-fedc-ba9876543210",
            "",
            1.0,
            "<DIM>",
        ),
    ));

    let pmi_dates: Vec<_> = crate::test_support::container::scan(&source)
        .blocks
        .iter()
        .filter(|block| block.section.name() == Some("Contents/PMISemanticDataDB"))
        .map(|block| block.type_id)
        .collect();
    assert_eq!(pmi_dates, [0x0021_0049, 0x0021_004a]);

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let parameter_index = decoded
        .ir()
        .model
        .parameters
        .iter()
        .position(|parameter| parameter.name == "D1")
        .expect("pattern count parameter");
    let parameter = &decoded.ir().model.parameters[parameter_index];
    assert_eq!(parameter.value, Some(ParameterValue::Integer(15)));
    assert_eq!(
        parameter.pmi.as_ref().map(|pmi| &pmi.subtype),
        Some(&PmiDimensionSubtype::Count)
    );
    let secondary = decoded
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "D2")
        .expect("secondary pattern count parameter");
    assert_eq!(secondary.value, Some(ParameterValue::Integer(1)));
    assert_eq!(
        secondary.pmi.as_ref().map(|pmi| &pmi.subtype),
        Some(&PmiDimensionSubtype::Count)
    );
    assert_eq!(
        decoded.ir().model.configurations[0].parameter_values.len(),
        decoded.ir().model.parameters.len()
    );
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.message
            .contains("lack a complete evaluated parameter snapshot")
    }));
    decoded.ir_mut().model.parameters[parameter_index].expression = "12".into();
    decoded.ir_mut().model.parameters[parameter_index].value = Some(ParameterValue::Integer(12));

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        regenerated
            .ir()
            .model
            .parameters
            .iter()
            .find(|parameter| parameter.name == "D1")
            .and_then(|parameter| parameter.value.as_ref()),
        Some(&ParameterValue::Integer(12))
    );
    assert_eq!(
        sldprt_native(regenerated.ir()).pmi_dimensions[0]
            .value
            .get(),
        12.0
    );
}

#[test]
fn semantic_writer_retains_unresolved_native_pattern_construction() {
    use cadmpeg_ir::features::{patterns::PatternTransform, FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="Unknown pattern" Type="Custom" id="132"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moLPattern_c", "Unknown pattern", 132)]),
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Pattern {
            seeds,
            pattern: admitted_pattern,
        }) if matches!(
            admitted_pattern.definition(),
            PatternTransform::Unresolved {
                form: Some(cadmpeg_ir::features::patterns::PatternForm::Linear)
            }
                if seeds.is_empty()
        )
    ));
    decoded.ir_mut().model.features[0].name = Some("Renamed pattern".into());

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.name, "Renamed pattern");
    assert!(!native.properties.contains_key("Seeds"));
    assert!(!native.properties.contains_key("Direction"));
    assert!(!native.parameters.contains_key("Count"));
    assert!(!native.parameters.contains_key("Spacing"));
    assert!(
        matches!(&(regenerated.ir().model.features[0].evaluation.definition()),
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                pattern: admitted_pattern,
                ..
            }) if matches!(admitted_pattern.definition(), PatternTransform::Unresolved { form: Some(cadmpeg_ir::features::patterns::PatternForm::Linear) })
        )
    );
}

#[test]
fn semantic_writer_round_trips_generic_pattern_type() {
    use cadmpeg_ir::features::{
        patterns::{PatternKind, PatternTransform},
        FeatureDefinition, FeatureOperation,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="Seed" Type="NativeSeed" id="61"/><Pattern Name="Rows" Type="CustomPattern" id="62" PatternType="Linear" Seeds="61" Direction="1,0,0"><Dimension Name="Count">2</Dimension><Dimension Name="Spacing">4mm</Dimension></Pattern></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[1].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
            &mut updated_ir_edit_definition
        else {
            panic!("generic linear pattern");
        };
        let mut transform = pattern.definition().clone();
        let PatternTransform::Linear { spacing, count, .. } = &mut transform else {
            panic!("pattern form");
        };
        *spacing = cadmpeg_ir::scalar::PositiveLength::new(6.0).unwrap();
        *count = 3;
        *pattern = PatternKind::new(transform).unwrap();
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[1];
    assert_eq!(feature.kind, "CustomPattern");
    assert_eq!(feature.properties["PatternType"], "Linear");
    assert_eq!(feature.parameters["Spacing"], "6mm");
    assert_eq!(feature.parameters["Count"], "3");
}

#[test]
fn semantic_writer_round_trips_typed_sweep() {
    use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::scalar::Angle;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords>
            <Sketch Name="ProfileA" Type="Sketch" id="21"/>
            <Sketch Name="Path" Type="Sketch" id="22"/>
            <Sketch Name="ProfileB" Type="Sketch" id="23"/>
            <Sweep Name="Pipe" Type="Sweep" id="24" Profile="21" Path="22" Operation="NewBody"><Dimension Name="Scale">1.5</Dimension><Dimension Name="Twist">90deg</Dimension></Sweep>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let profile_a = decoded.ir().model.features[0].id.clone();
    let path = decoded.ir().model.features[1].native_ref.clone().unwrap();
    let profile_b = decoded.ir().model.features[2].id.clone();
    assert!(matches!(
        decoded.ir().model.features[3].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Sweep {
            shape,
            path: Some(PathRef::Native(path_ref)),
            twist: Some(twist),
            scale: Some(scale),
            ..
        }) if matches!(
            (shape.referenced_profile(), shape.mode(),),
            (
                Some(PlanarProfileRef::Feature(profile)),
                cadmpeg_ir::features::sweeps::SweepMode::Solid {
                    op: cadmpeg_ir::features::sweeps::SolidSweepOperation::NewBody
                },
            )
                if scale.get() == 1.5 && profile == &profile_a
            && path_ref == &path
            && (twist.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12)));

    {
        let mut ir_edit = decoded.ir_mut();
        ir_edit.model.features[3].evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Sweep {
                shape,
                twist,
                scale,
                ..
            }) = definition
            else {
                panic!("typed sweep");
            };
            shape.set_referenced_profile(
                cadmpeg_ir::features::profiles::PlanarProfileRef::Feature(profile_b.clone()),
            );
            let (section, sections) = std::mem::replace(
                shape,
                cadmpeg_ir::features::sweeps::SweepShape::unresolved(),
            )
            .into_sections();
            *shape = cadmpeg_ir::features::sweeps::SweepShape::solid_sections(
                cadmpeg_ir::features::sweeps::SolidSweepOperation::Join,
                section,
                sections,
            );
            *twist = Some(Angle::new(std::f64::consts::PI).unwrap());
            *scale = Some(cadmpeg_ir::scalar::PositiveReal::new(2.0).unwrap());
        });
        ir_edit.model.features[3]
            .dependencies
            .retain(|dependency| dependency != &profile_a);
        let mut dependencies = ir_edit.model.features[3].dependencies.to_vec();
        dependencies.insert(0, profile_b);
        ir_edit.model.features[3].dependencies =
            cadmpeg_ir::features::selections::DistinctMembers::try_from(dependencies).unwrap();
    }

    let mut inconsistent = decoded.ir().clone();
    let mut dependencies = inconsistent.model.features[3].dependencies.to_vec();
    dependencies.remove(0);
    inconsistent.model.features[3].dependencies =
        cadmpeg_ir::features::selections::DistinctMembers::try_from(dependencies).unwrap();
    named_invalid(
        &inconsistent,
        decoded.source_fidelity(),
        "profile feature is not a preceding dependency",
    );

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[3];
    assert_eq!(feature.properties["Profile"], "23");
    assert_eq!(feature.properties["Path"], "22");
    assert_eq!(feature.properties["Operation"], "Join");
    assert_eq!(feature.parameters["Scale"], "2");
    assert_eq!(
        feature.parameters["Twist"],
        format!("{}rad", std::f64::consts::PI)
    );
}

#[test]
fn semantic_writer_round_trips_sparse_surface_sweep() {
    use cadmpeg_ir::{
        features::{FeatureDefinition, FeatureOperation},
        scalar::Angle,
    };

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="Surface-Sweep1" Type="Surface-Sweep" id="137"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moSweep_c", "Surface-Sweep1", 137)]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Sweep {
            shape,
            path: None,
            twist: None,
            scale: None,
            ..
        }) if shape.section_is_unresolved()
            && matches!((shape.mode(),), (cadmpeg_ir::features::sweeps::SweepMode::Surface {},))));

    {
        let mut ir_edit = decoded.ir_mut();
        ir_edit.model.features[0].evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Sweep { twist, .. }) = definition
            else {
                panic!("surface sweep");
            };
            *twist = Some(Angle::new(0.5).unwrap());
        });
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.kind, "Surface-Sweep");
    assert_eq!(native.parameters["Twist"], "0.5rad");
    assert!(!native.properties.contains_key("Profile"));
    assert!(!native.properties.contains_key("Path"));
    assert!(!native.properties.contains_key("Operation"));
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Sweep {
            shape,
            path: None,
            twist: Some(actual_twist),
            scale: None,
            ..
        }) if shape.section_is_unresolved()
            && matches!((shape.mode(),), (cadmpeg_ir::features::sweeps::SweepMode::Surface {},) if actual_twist.get() == 0.5)));
}

#[test]
fn semantic_writer_retains_native_solid_sweep_with_unresolved_operation() {
    use cadmpeg_ir::features::sweeps::SweepMode;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Feature Name="Operacion1" Type="Personalizado" id="137"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moSweep_c", "Operacion1", 137)]),
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Sweep {
            shape,
            path: None,
            twist: None,
            scale: None,
            ..
        }) if shape.section_is_unresolved()
            && matches!((shape.mode(),), (SweepMode::Unresolved {},))));
    decoded.ir_mut().model.features[0].name = Some("Renamed sweep".into());

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Sweep {
            shape,
            ..
        }) if matches!((shape.mode(),), (SweepMode::Unresolved {},))));
}

#[test]
fn semantic_writer_round_trips_typed_loft() {
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords>
            <Sketch Name="SectionA" Type="Sketch" id="31"/>
            <Sketch Name="SectionB" Type="Sketch" id="32"/>
            <Sketch Name="SectionC" Type="Sketch" id="33"/>
            <Sketch Name="GuideA" Type="Sketch" id="34"/>
            <Sketch Name="GuideB" Type="Sketch" id="36"/>
            <Loft Name="Transition" Type="Loft" id="35" Profiles="31,32,33" Guides="34" Operation="NewBody" Closed="false"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let native_refs = decoded.ir().model.features[..5]
        .iter()
        .map(|feature| feature.native_ref.clone().unwrap())
        .collect::<Vec<_>>();
    let feature_refs = decoded.ir().model.features[..5]
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    assert!(matches!(
        decoded.ir().model.features[5].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Loft {
            sections,
            guidance: cadmpeg_ir::features::LoftGuidance::Guides(guides),
            op: BooleanOp::NewBody,
            closed: false,
            ..
        }) if sections == &vec![
            cadmpeg_ir::features::profiles::LoftSection::Profile(ProfileRef::Planar(PlanarProfileRef::Feature(feature_refs[0].clone()))),
            cadmpeg_ir::features::profiles::LoftSection::Profile(ProfileRef::Planar(PlanarProfileRef::Feature(feature_refs[1].clone()))),
            cadmpeg_ir::features::profiles::LoftSection::Profile(ProfileRef::Planar(PlanarProfileRef::Feature(feature_refs[2].clone()))),
        ] && guides == &vec![PathRef::Native(native_refs[3].clone())]
    ));

    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[5].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Loft {
            sections,
            guidance,
            op,
            closed,
            ..
        }) = &mut updated_ir_edit_definition
        else {
            panic!("typed loft");
        };
        sections.swap(0, 2);
        *guidance = cadmpeg_ir::features::LoftGuidance::Guides(vec![PathRef::Native(
            native_refs[4].clone(),
        )]);
        *op = BooleanOp::Join;
        *closed = true;
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
        ir_edit.model.features[5].dependencies =
            cadmpeg_ir::features::selections::DistinctMembers::try_from(vec![
                feature_refs[2].clone(),
                feature_refs[1].clone(),
                feature_refs[0].clone(),
                feature_refs[4].clone(),
            ])
            .unwrap();
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[5];
    assert_eq!(feature.properties["Profiles"], "33,32,31");
    assert_eq!(feature.properties["Guides"], "36");
    assert_eq!(feature.properties["Operation"], "Join");
    assert_eq!(feature.properties["Closed"], "true");
}

#[test]
fn semantic_writer_retains_unresolved_native_loft_construction() {
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Loft Name="Unknown loft" Type="Custom" id="151"/></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Loft {
            ref sections,
            guidance: cadmpeg_ir::features::LoftGuidance::Guides(ref guides),
            op: BooleanOp::Unresolved,
            closed: false,
            ..
        }) if sections.is_empty() && guides.is_empty()
    ));
    decoded.ir_mut().model.features[0].name = Some("Renamed loft".into());

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert!(!native.properties.contains_key("Profiles"));
    assert!(!native.properties.contains_key("Operation"));
    assert!(!native.properties.contains_key("Closed"));
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Loft {
            op: BooleanOp::Unresolved,
            ..
        })
    ));
}

#[test]
fn semantic_writer_round_trips_boundary_boss_as_loft() {
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords>
            <Sketch Name="SectionA" Type="Sketch" id="41"/>
            <Sketch Name="SectionB" Type="Sketch" id="42"/>
            <Boundary Name="Blend" Type="BoundaryBoss" id="43" Profiles="41,42"/>
            <Boundary Name="Pocket" Type="BoundaryCut" id="44" Profiles="41,42"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let refs = decoded.ir().model.features[..2]
        .iter()
        .map(|feature| feature.id.clone())
        .collect::<Vec<_>>();
    assert!(matches!(
        decoded.ir().model.features[2].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Loft {
            sections,
            guidance: cadmpeg_ir::features::LoftGuidance::Guides(guides),
            op: BooleanOp::Join,
            closed: false,
            ..
        }) if sections == &vec![
            cadmpeg_ir::features::profiles::LoftSection::Profile(ProfileRef::Planar(PlanarProfileRef::Feature(refs[0].clone()))),
            cadmpeg_ir::features::profiles::LoftSection::Profile(ProfileRef::Planar(PlanarProfileRef::Feature(refs[1].clone()))),
        ] && guides.is_empty()
    ));
    assert!(matches!(
        decoded.ir().model.features[3].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Loft {
            op: BooleanOp::Cut,
            closed: false,
            ..
        })
    ));

    {
        let mut ir_edit = decoded.ir_mut();
        let updated_ir_edit_evaluation = &mut ir_edit.model.features[2].evaluation;
        let mut updated_ir_edit_definition = updated_ir_edit_evaluation.definition().clone();
        let FeatureDefinition::Operation(FeatureOperation::Loft {
            sections, closed, ..
        }) = &mut updated_ir_edit_definition
        else {
            panic!("typed boundary loft");
        };
        sections.reverse();
        *closed = true;
        updated_ir_edit_evaluation.set_definition(updated_ir_edit_definition);
        let mut dependencies = ir_edit.model.features[2].dependencies.to_vec();
        dependencies.reverse();
        ir_edit.model.features[2].dependencies =
            cadmpeg_ir::features::selections::DistinctMembers::try_from(dependencies).unwrap();
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[2];
    assert_eq!(feature.xml_tag, "Boundary");
    assert_eq!(feature.kind, "BoundaryBoss");
    assert_eq!(feature.properties["Profiles"], "42,41");
    assert_eq!(feature.properties["Operation"], "Join");
    assert_eq!(feature.properties["Closed"], "true");
    assert!(matches!(
        regenerated.ir().model.features[3].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Loft {
            op: BooleanOp::Cut,
            ..
        })
    ));
}

#[test]
fn semantic_writer_retains_partial_native_rib_construction() {
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::revolve::RibDraft;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::math::Vector3;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Rib Name="Unknown web" Type="Rib" id="42" Direction="0,1,0"><Dimension Name="Thickness">NaNmm</Dimension><Dimension Name="Draft">NaNrad</Dimension></Rib></Keywords>"#,
    ));

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    assert!(matches!(
       decoded.ir().model.features[0].evaluation.definition(),
       FeatureDefinition::Operation(FeatureOperation::Rib {
           construction: cadmpeg_ir::features::revolve::RibConstruction {
               profile: None,
               direction: Some(
                   geometry_1
               ),
               thickness: None,
               side: None,
               draft: RibDraft::Unresolved,
           },
           op: BooleanOp::Unresolved,
       })
    if matches!(geometry_1.get(), Vector3 {
                       x: 0.0,
                       y: 1.0,
                       z: 0.0
                   })));
    let mut detached = decoded.ir().clone();
    detached.model.features[0].native_ref = None;
    let error = crate::test_support::plan_fixture_write_with_native_envelope_declined(
        &detached,
        decoded.source_fidelity(),
    );
    assert!(error.contains("unresolved rib construction"));

    decoded.ir_mut().model.features[0].name = Some("Renamed web".into());
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(native.name, "Renamed web");
    assert_eq!(native.properties["Direction"], "0,1,0");
    assert!(!native.properties.contains_key("Profile"));
    assert!(!native.properties.contains_key("BothSides"));
    assert!(!native.properties.contains_key("Operation"));
    assert_eq!(native.parameters["Thickness"], "NaNmm");
    assert_eq!(native.parameters["Draft"], "NaNrad");
}

#[test]
fn semantic_writer_round_trips_typed_rib() {
    use cadmpeg_ir::features::operation_settings::BooleanOp;
    use cadmpeg_ir::features::revolve::{RibDraft, RibSide};
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::math::Vector3;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Sketch Name="RibProfile" Type="Sketch" id="41"/><Rib Name="Web" Type="Rib" id="42" Profile="41" Direction="0,1,0" BothSides="false" Operation="Join"><Dimension Name="Thickness">2mm</Dimension><Dimension Name="Draft">5deg</Dimension></Rib></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let profile_ref = decoded.ir().model.features[0].id.clone();
    assert!(matches!(
    decoded.ir().model.features[1].evaluation.definition(), FeatureDefinition::Operation(FeatureOperation::Rib {
        construction: cadmpeg_ir::features::revolve::RibConstruction {
            profile,
            direction: Some(geometry_1),
            thickness: Some(actual_thickness),
            side: Some(RibSide::OneSided),
            draft: RibDraft::Angle(value),
        },
        op: BooleanOp::Join,
    }) if matches!(
        (profile.as_ref(),),
        (Some(cadmpeg_ir::features::profiles::PlanarProfileRef::Feature(profile)),)
            if (
                (profile == &profile_ref && (value.get() - 5f64.to_radians()).abs() < 1.0e-12)
                && actual_thickness.get() == 2.0
            )
            && matches!(geometry_1.get(), Vector3 { x: 0.0, y: 1.0, z: 0.0 })
    )));

    {
        let mut ir_edit = decoded.ir_mut();
        ir_edit.model.features[1].evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Rib { construction, op }) =
                definition
            else {
                panic!("typed rib");
            };
            construction.direction = Some(
                cadmpeg_ir::features::geometry::FeatureDirection3::new(Vector3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            );
            construction.thickness = Some(cadmpeg_ir::scalar::PositiveLength::new(3.0).unwrap());
            construction.side = Some(RibSide::Centered);
            construction.draft = RibDraft::None;
            *op = BooleanOp::NewBody;
        });
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[1];
    assert_eq!(feature.properties["Profile"], "41");
    assert_eq!(feature.properties["Direction"], "1,0,0");
    assert_eq!(feature.properties["BothSides"], "true");
    assert_eq!(feature.properties["Operation"], "NewBody");
    assert_eq!(feature.parameters["Thickness"], "3mm");
    assert!(!feature.parameters.contains_key("Draft"));
}

#[test]
fn semantic_writer_preserves_parametric_history() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_histories[0].features[0]
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("Depth"), "15mm".into());
    });

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    let native = sldprt_native(regenerated.ir());
    let history = &native.feature_histories[0];
    assert_eq!(history.part_name.as_deref(), Some("Bracket"));
    assert_eq!(history.configurations[0].name, "Default");
    assert_eq!(history.configurations[0].material.as_deref(), Some("Steel"));
    assert_eq!(history.features.len(), 2);
    assert_eq!(history.features[0].kind, "BossExtrude");
    assert_eq!(history.features[0].parameters["Depth"], "15mm");
    assert_eq!(
        history.features[1].parent_source_id(),
        crate::records::FeatureSource::from_value(7)
    );
}

#[test]
fn semantic_writer_applies_neutral_feature_edits() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let moved = ir_edit.geometry.points[0].position().get();
        ir_edit.geometry.points[0].set_position(
            cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                moved.x,
                moved.y,
                moved.z + 1.0,
            ))
            .expect("a finite position is a point"),
        );
        ir_edit.model.features[0].evaluation.edit(|definition, _| {
            let cadmpeg_ir::features::FeatureDefinition::Operation(
                cadmpeg_ir::features::FeatureOperation::Extrude { extent, .. },
            ) = definition
            else {
                panic!("typed extrusion feature");
            };
            *extent = cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(18.0).unwrap(),
                    },
                    draft: None,
                },
            };
        });
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "18mm"
    );
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        cadmpeg_ir::features::FeatureDefinition::Operation(cadmpeg_ir::features::FeatureOperation::Extrude {
            extent: cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: actual_length,
                    },
                    ..
                }
            },
            ..
        }) if actual_length.get() == 18.0
    ));
}

#[test]
fn semantic_writer_writes_neutral_feature_over_conflicting_native_edit() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        ir_edit.model.features[0].evaluation.edit(|definition, _| {
            let cadmpeg_ir::features::FeatureDefinition::Operation(
                cadmpeg_ir::features::FeatureOperation::Extrude { extent, .. },
            ) = definition
            else {
                panic!("typed extrusion feature");
            };
            *extent = cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(18.0).unwrap(),
                    },
                    draft: None,
                },
            };
        });
        update_sldprt_native(&mut ir_edit, |native| {
            native.feature_histories[0].features[0]
                .parameters
                .insert(cadmpeg_core::nonblank_literal!("Depth"), "20mm".into());
        });
    }

    let native_id = sldprt_native(decoded.ir()).feature_histories[0].features[0]
        .id
        .clone();
    let mut output = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        cadmpeg_ir::codec::write::EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
        cadmpeg_ir::codec::write::target::TargetRequest::Unnamed,
    )
    .unwrap()
    .write_to(&mut output)
    .unwrap();
    let written = SldprtCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        sldprt_native(written.ir()).feature_histories[0].features[0].parameters["Depth"],
        "18mm"
    );
    assert!(
        report.losses.iter().any(|loss| {
            loss.code.local_code() == "edit.dropped" && loss.message.contains(&native_id)
        }),
        "{:#?}",
        report.losses
    );
}

#[test]
fn semantic_writer_writes_unchanged_neutral_feature_over_native_edit() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let expected = decoded.ir().model.features[0].name.clone();
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_histories[0].features[0].name = "Native".into();
    });
    let native_id = sldprt_native(decoded.ir()).feature_histories[0].features[0]
        .id
        .clone();
    let mut output = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        cadmpeg_ir::codec::write::EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
        cadmpeg_ir::codec::write::target::TargetRequest::Unnamed,
    )
    .unwrap()
    .write_to(&mut output)
    .unwrap();
    let written = SldprtCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    assert_eq!(written.ir().model.features[0].name, expected);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code.local_code() == "edit.dropped" && loss.message.contains(&native_id)
        }),
        "{:#?}",
        report.losses
    );
}

#[test]
fn semantic_writer_writes_neutral_suppression_over_native_edit() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let expected = decoded.ir().model.features[0].suppressed;
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_histories[0].features[0].suppressed = !expected.unwrap_or(false);
    });
    let native_id = sldprt_native(decoded.ir()).feature_histories[0].features[0]
        .id
        .clone();
    let mut output = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        cadmpeg_ir::codec::write::EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
        cadmpeg_ir::codec::write::target::TargetRequest::Unnamed,
    )
    .unwrap()
    .write_to(&mut output)
    .unwrap();
    let written = SldprtCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    assert_eq!(written.ir().model.features[0].suppressed, expected);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code.local_code() == "edit.dropped" && loss.message.contains(&native_id)
        }),
        "{:#?}",
        report.losses
    );
}

#[test]
fn semantic_writer_keeps_matching_suppression_without_a_loss() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_history(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir = decoded.ir_mut();
        ir.model.features[0].suppressed = Some(true);
        update_sldprt_native(&mut ir, |native| {
            native.feature_histories[0].features[0].suppressed = true;
        });
    }
    let native_id = sldprt_native(decoded.ir()).feature_histories[0].features[0]
        .id
        .clone();
    let mut output = Vec::new();
    let report = crate::test_support::plan_fixture_with_native_envelope(
        cadmpeg_ir::codec::write::EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())),
        cadmpeg_ir::codec::write::target::TargetRequest::Unnamed,
    )
    .unwrap()
    .write_to(&mut output)
    .unwrap();
    let written = SldprtCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    assert_eq!(written.ir().model.features[0].suppressed, Some(true));
    assert!(
        !report.losses.iter().any(|loss| {
            loss.code.local_code() == "edit.dropped" && loss.message.contains(&native_id)
        }),
        "{:#?}",
        report.losses
    );
}

#[test]
fn semantic_writer_accepts_matching_resolved_feature_edits() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        ir_edit.model.features[0].evaluation.edit(|definition, _| {
            let cadmpeg_ir::features::FeatureDefinition::Operation(
                cadmpeg_ir::features::FeatureOperation::Extrude { extent, .. },
            ) = definition
            else {
                panic!("typed extrusion feature");
            };
            *extent = cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(50.0).unwrap(),
                    },
                    draft: None,
                },
            };
        });
        update_sldprt_native(&mut ir_edit, |native| {
            native.feature_histories[0].part_name = Some("Edited".into());
            let scalar = &mut native.feature_input_lanes[0].scalars[0];
            scalar.value = cadmpeg_ir::scalar::FiniteReal::new(0.05).expect("finite test scalar");
            let offset = usize::try_from(scalar.offset).unwrap();
            native.feature_input_lanes[0].native_payload[offset..offset + 8]
                .copy_from_slice(&0.05f64.to_le_bytes());
        });
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        cadmpeg_ir::features::FeatureDefinition::Operation(cadmpeg_ir::features::FeatureOperation::Extrude {
            extent: cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: actual_length,
                    },
                    ..
                }
            },
            ..
        }) if actual_length.get() == 50.0
    ));
}

#[test]
fn semantic_writer_patches_resolved_feature_sketch_types() {
    use crate::records::{FeatureInputClassRole, SketchInputKind};

    assert_eq!(
        serde_json::from_str::<SketchInputKind>(r#""curve""#).unwrap(),
        SketchInputKind::LineOrCircle
    );
    assert_eq!(
        json::to_string(&SketchInputKind::LineOrCircle).unwrap(),
        r#""line_or_circle""#
    );

    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0, 1, 2, 3, 9]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    let native = sldprt_native(decoded.ir());
    assert_eq!(native.feature_input_lanes.len(), 1);
    let lane = &native.feature_input_lanes[0];
    assert_eq!(lane.configuration.as_deref(), Some("0"));
    assert_eq!(
        lane.classes
            .iter()
            .map(|class| class.name.as_str())
            .collect::<Vec<_>>(),
        [
            "sgPointHandle",
            "sgLineHandle",
            "sgArcHandle",
            "sgPntPntDist"
        ]
    );
    assert!(lane.classes[..3]
        .iter()
        .all(|class| class.role() == FeatureInputClassRole::SketchEntity));
    assert_eq!(
        lane.classes[3].role(),
        FeatureInputClassRole::SketchConstraint
    );
    assert_eq!(
        lane.names
            .iter()
            .map(|name| name.value.as_str())
            .collect::<Vec<_>>(),
        ["Sketch1", "Boss-Extrude1", "D1"]
    );
    assert_eq!(lane.scalars.len(), 1);
    assert_eq!(lane.scalars[0].name, lane.names[2].id);
    assert_eq!(lane.scalars[0].value.get(), 0.025);
    assert_eq!(lane.scalars[0].object_id, 1);
    assert_eq!(lane.scalars[0].entity_indices(), [0, 2]);
    assert_eq!(lane.references.len(), 2);
    assert_eq!(lane.references[0].object_index, 0);
    assert_eq!(lane.references[1].object_index, 2);
    assert!(lane
        .references
        .iter()
        .all(|reference| reference.kind == crate::records::FeatureInputOperandKind::D6));
    assert_eq!(lane.scalars[0].operands.len(), 2);
    assert_eq!(lane.scalars[0].operands[0].entity_index, 0);
    assert_eq!(lane.scalars[0].operands[1].entity_index, 2);
    assert_eq!(
        lane.scalars[0].operands[0].reference_ref,
        lane.references[0].id
    );
    assert_eq!(
        lane.scalars[0].operands[1].reference_ref,
        lane.references[1].id
    );
    assert!(lane.scalars[0]
        .operands
        .iter()
        .all(|operand| operand.kind == crate::records::FeatureInputOperandKind::D6));
    assert_eq!(lane.relation_bindings.len(), 1);
    assert_eq!(
        lane.relation_bindings[0].family,
        crate::records::FeatureInputRelationFamily::PointPointDistance
    );
    assert_eq!(lane.relation_bindings[0].class_ref, lane.classes[3].id);
    assert_eq!(lane.relation_bindings[0].scalar_ref, lane.scalars[0].id);
    assert_eq!(lane.relation_bindings[0].feature_ref, None);
    assert_eq!(
        lane.scalars[0].role,
        crate::records::FeatureInputScalarRole::Driving
    );
    assert!(
        lane.classes
            .iter()
            .enumerate()
            .all(|(ordinal, class)| class.ordinal
                == u32::try_from(ordinal).expect("ordinal fits u32"))
    );
    assert!(lane
        .sketch_entities
        .windows(2)
        .all(|entities| entities[0].offset() < entities[1].offset()));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(|(ordinal, entity)| entity.ordinal()
            == u32::try_from(ordinal).expect("ordinal fits u32")));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(|(ordinal, entity)| entity.local_id()
            == Some(u32::try_from(ordinal).expect("ordinal fits u32") + 1)));
    assert!(lane
        .sketch_entities
        .iter()
        .enumerate()
        .all(
            |(ordinal, entity)| entity.state_value.map(cadmpeg_ir::scalar::FiniteReal::get)
                == Some(
                    cadmpeg_core::convert::f64_from_index(ordinal).expect("ordinal is exact") + 1.0
                )
        ));
    let by_ordinal = |ordinal| {
        lane.sketch_entities
            .iter()
            .find(|entity| entity.ordinal() == ordinal)
            .unwrap()
    };
    assert_eq!(by_ordinal(0).kind(), SketchInputKind::Point);
    assert_eq!(
        by_ordinal(1).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Distance)
    );
    assert_eq!(
        by_ordinal(2).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Angle)
    );
    assert_eq!(
        by_ordinal(3).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Radius)
    );
    assert_eq!(
        by_ordinal(4).kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Coincident)
    );
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        let entity = native.feature_input_lanes[0]
            .sketch_entities
            .iter_mut()
            .find(|entity| entity.ordinal() == 1)
            .unwrap();
        entity.reclassify(SketchInputKind::from_native_code(5));
        entity.state_value = cadmpeg_ir::scalar::FiniteReal::new(12.5);
    });

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&encoded);
    assert_eq!(
        scan.blocks
            .iter()
            .filter(|block| block.section.name() == Some("Contents/Config-0-ResolvedFeatures"))
            .count(),
        1
    );
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let entity = &sldprt_native(regenerated.ir()).feature_input_lanes[0].sketch_entities[1];
    assert_eq!(
        entity.kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Vertical)
    );
    assert_eq!(
        entity.state_value.map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(12.5)
    );
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_input_lanes[0]
            .sketch_entities
            .iter()
            .find(|entity| entity.ordinal() == 1)
            .unwrap()
            .kind(),
        SketchInputKind::Relation(crate::records::SketchRelationKind::Vertical)
    );
}

#[test]
fn semantic_writer_patch_declines_edited_feature_input_class_index() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_input_lanes[0].classes[0].name = "sgOtherHandle".into();
    });
    assert!(crate::resolved_features::validate::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        decoded.ir()
    )
    .unwrap()
    .iter()
    .any(|finding| finding.message.contains("class index does not match")));

    let error =
        crate::test_support::plan_inherited_write_declined(decoded.ir(), decoded.source_fidelity());
    assert!(error.contains("class index does not match"));
}

#[test]
fn semantic_writer_rewrites_feature_input_name_values() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    let lane = &native.feature_input_lanes[0];
    let scalars = lane.scalars.len();
    let rename = crate::history::write::features::FeatureInputRename {
        lane: lane.id.clone(),
        name_index: 1,
        value: cadmpeg_core::nonblank_literal!("Depth"),
    };

    let payload = crate::writer::resolved_feature_payload(
        lane,
        &native.feature_histories,
        std::slice::from_ref(&rename),
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap();

    let written = decoded_object_names(&payload, &lane.id);
    assert_eq!(written[1].value, "Depth");
    assert_eq!(written[0].value, lane.names[0].value);
    assert_eq!(written[2].value, lane.names[2].value);
    assert_eq!(
        crate::resolved_features::scalars::named_scalars(&payload, &lane.id, &written)
            .unwrap()
            .len(),
        scalars
    );
}

#[test]
fn semantic_writer_refuses_a_feature_input_name_value_that_disagrees_with_its_payload() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = sldprt_native(decoded.ir());
    let mut lane = native.feature_input_lanes[0].clone();
    lane.names[1].value = "Depth".into();

    let error = crate::writer::resolved_feature_payload(
        &lane,
        &native.feature_histories,
        &[],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("name value does not match its native payload"),
        "{error}"
    );
}

#[test]
fn semantic_writer_patch_declines_edited_feature_input_scalar_index() {
    let source = sldprt_with_body_and_resolved_features(&triangle_body(), &[0]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_input_lanes[0].scalars[0].value =
            cadmpeg_ir::scalar::FiniteReal::new(0.050).expect("finite test scalar");
    });
    assert!(crate::resolved_features::validate::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        decoded.ir()
    )
    .unwrap()
    .iter()
    .any(|finding| finding.message.contains("scalar index does not match")));

    let error =
        crate::test_support::plan_inherited_write_declined(decoded.ir(), decoded.source_fidelity());
    assert!(error.contains("scalar index does not match"));
}

#[test]
fn semantic_writer_updates_linked_resolved_feature_scalar() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let parameter = ir_edit
            .model
            .parameters
            .iter_mut()
            .find(|parameter| parameter.name == "D1")
            .expect("projected D1 parameter");
        parameter.expression = "50mm".into();
        parameter.value = Some(cadmpeg_ir::features::parameters::ParameterValue::Length(
            cadmpeg_ir::scalar::Length::new(50.0).unwrap(),
        ));
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let parameter = regenerated
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "D1")
        .expect("regenerated D1 parameter");
    assert_eq!(parameter.expression, "50mm");
    let native_ref = parameter.native_ref.as_deref().expect("linked scalar");
    let native = sldprt_native(regenerated.ir());
    let scalar = native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.scalars)
        .find(|scalar| scalar.id == native_ref)
        .expect("regenerated scalar");
    assert_eq!(scalar.value.get(), 0.05);
}

#[test]
fn semantic_writer_updates_resolved_scalar_from_feature_edit() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        ir_edit.model.features[0].evaluation.edit(|definition, _| {
            let cadmpeg_ir::features::FeatureDefinition::Operation(
                cadmpeg_ir::features::FeatureOperation::Extrude { extent, .. },
            ) = definition
            else {
                panic!("typed extrusion feature");
            };
            *extent = cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: cadmpeg_ir::scalar::NonZeroLength::new(50.0).unwrap(),
                    },
                    draft: None,
                },
            };
        });
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert!(matches!(
        regenerated.ir().model.features[0].evaluation.definition(),
        cadmpeg_ir::features::FeatureDefinition::Operation(cadmpeg_ir::features::FeatureOperation::Extrude {
            extent: cadmpeg_ir::features::extents::ExtrudeExtent::OneSided {
                side: cadmpeg_ir::features::extents::ExtrudeSide {
                    termination: cadmpeg_ir::features::extents::LinearTermination::Blind {
                        length: actual_length,
                    },
                    ..
                }
            },
            ..
        }) if actual_length.get() == 50.0
    ));
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_input_lanes[0].scalars[0]
            .value
            .get(),
        0.05
    );
}

#[test]
fn semantic_writer_types_resolved_relation_scalar() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "Contents/Keywords",
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0], &["Sketch1", "D1"]),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    {
        let mut ir_edit = decoded.ir_mut();
        let parameter = ir_edit
            .model
            .parameters
            .iter_mut()
            .find(|parameter| parameter.name == "D1")
            .expect("projected D1 parameter");
        parameter.expression = "0.5".into();
        parameter.value = Some(cadmpeg_ir::features::parameters::ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(0.5).unwrap(),
        ));
    }

    let mut encoded = Vec::new();
    crate::test_support::write_history_over_stale_solid(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let parameter = regenerated
        .ir()
        .model
        .parameters
        .iter()
        .find(|parameter| parameter.name == "D1")
        .expect("regenerated D1 parameter");
    assert_eq!(parameter.expression, "500mm");
    assert_eq!(
        parameter.value,
        Some(cadmpeg_ir::features::parameters::ParameterValue::Length(
            cadmpeg_ir::scalar::Length::new(500.0).unwrap()
        ))
    );
    let native_ref = parameter.native_ref.as_deref().expect("linked scalar");
    let native = sldprt_native(regenerated.ir());
    let scalar = native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.scalars)
        .find(|scalar| scalar.id == native_ref)
        .expect("regenerated scalar");
    assert_eq!(scalar.value.get(), 0.5);
}

mod renames;

mod omissions;
