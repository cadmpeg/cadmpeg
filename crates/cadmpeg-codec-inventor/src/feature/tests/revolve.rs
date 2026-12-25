// SPDX-License-Identifier: Apache-2.0
//! Revolves and the work axes they turn about.

use super::*;
use crate::feature::maps::ProfileRead;
use crate::feature::operation::{BodyBoolean, Operation};
use crate::feature::result::FeatureResult;
use crate::feature::{REVOLVE_CLASS_ID, REVOLVE_EXTENT_FULL};
use cadmpeg_core::serde_erase::json;

fn revolve_signature(
    operation: &Operation,
) -> (
    &ProfileRead,
    cadmpeg_ir::units::FinitePoint3,
    cadmpeg_ir::units::NonzeroVector3,
    cadmpeg_ir::scalar::PositiveAngle,
    BodyBoolean,
) {
    let Operation::Revolve {
        profile,
        origin,
        direction,
        angle,
        op,
        ..
    } = operation
    else {
        panic!("revolve")
    };
    (profile, *origin, *direction, *angle, *op)
}

/// A revolve of one profile selection about a work axis through
/// (0.5, 0, 0) cm along the sketch v axis, with extent value `extent`.
fn generated_revolve(extent: u16) -> Option<Result<(Operation, FeatureResult), CodecError>> {
    generated_revolve_with(extent, |_, _, _, _| {})
}

fn generated_revolve_with(
    extent: u16,
    configure: impl FnOnce(
        &mut PmDcFeature,
        &mut Vec<PmDcFeatureProperty>,
        &mut Vec<ReadParameter>,
        &mut Vec<crate::feature::revolve::Dimension>,
    ),
) -> Option<Result<(Operation, FeatureResult), CodecError>> {
    generated_revolve_with_losses(extent, configure, &mut Vec::new())
}

fn generated_revolve_with_losses(
    extent: u16,
    configure: impl FnOnce(
        &mut PmDcFeature,
        &mut Vec<PmDcFeatureProperty>,
        &mut Vec<ReadParameter>,
        &mut Vec<crate::feature::revolve::Dimension>,
    ),
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<(Operation, FeatureResult), CodecError>> {
    generated_revolve_projection(extent, configure, losses, false)
}

fn generated_revolve_projection(
    extent: u16,
    configure: impl FnOnce(
        &mut PmDcFeature,
        &mut Vec<PmDcFeatureProperty>,
        &mut Vec<ReadParameter>,
        &mut Vec<crate::feature::revolve::Dimension>,
    ),
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    charge_refusal: bool,
) -> Option<Result<(Operation, FeatureResult), CodecError>> {
    let raw_sketch = Located::new(
        crate::sketch::PmDcSketchPayload {
            save_version_major: 16,
            header: test_header(),
            state: 0,
            count_value: 0,
            entities: PmDcReferenceList::new(8, None, Vec::new()).expect("empty entity list"),
            transform: reference(0),
            direction: reference(0),
            values: [0; 2],
            auxiliary: None,
        },
        crate::record_identity::RecordTypeId::try_from(
            "114d8790d011f8d10008cabc0663dc09".to_owned(),
        )
        .expect("test GUID"),
        segment().clone(),
        50,
    );
    let neutral_sketch = test_sketch(&raw_sketch);
    let entity_link = Located::new(
        PmDcEntityStyleLinkPayload {
            save_version_major: 16,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                owner: reference(0),
                parent: reference(0),
                next: reference(0),
                flags_extension: None,
            },
            value: 0,
            associative_id: 1,
            entity_type: 1,
        },
        crate::record_identity::RecordTypeId::from_bytes(ENTITY_STYLE_LINK_TYPE),
        segment().clone(),
        51,
    );
    let real = |value: f64| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite");
    let mut properties = vec![
        test_property(
            1,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 2,
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BoundaryPatch,
                items: reference_list(&[4]),
            },
        ),
        test_property(
            3,
            PmDcFeaturePropertyKind::ProfileSelection {
                entity_link: reference(52),
                value: 0,
            },
        ),
        test_property(
            4,
            PmDcFeaturePropertyKind::WorkAxis {
                entity_flags: 0,
                values: vec![0, 0],
                references: reference_list(&[]),
                marker: false,
                origin: [real(0.5), real(0.0), real(0.0)],
                span: [real(0.0), real(2.0), real(0.0)],
                state: 1,
            },
        ),
        test_property(
            5,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Extent,
                type_value: 11,
                value: extent,
            },
        ),
        test_property(
            7,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[9]),
            },
        ),
        test_property(
            8,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(30),
            },
        ),
    ];
    properties.extend([
        test_property(
            9,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value: 3,
                value: 0,
            },
        ),
        test_property(
            10,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                items: reference_list(&[81]),
            },
        ),
        test_property(
            11,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value: 4,
                value: 0,
            },
        ),
        test_property(
            12,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        ),
        test_property(
            13,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
        ),
    ]);
    let raw_parameters = [raw_parameter(70)];
    let mut parameters = vec![neutral_parameter(
        &raw_parameters[0],
        ParameterValue::Angle(Angle::new(1.25).expect("angle")),
    )];
    let mut dimensions = vec![Located::new(
        crate::feature::revolve::DimensionPayload {
            parameter: reference(71),
            ..Default::default()
        },
        crate::record_identity::RecordTypeId::from_bytes(crate::feature::revolve::DIMENSION_TYPE),
        segment().clone(),
        80,
    )];
    let mut feature = test_feature(
        101,
        20,
        &[
            (0, 1),
            (1, 2),
            (2, 4),
            (3, 5),
            (4, 70),
            (5, 9),
            (7, 10),
            (9, 11),
            (10, 12),
            (11, 2),
            (12, 13),
            (16, 13),
            (17, 7),
        ],
    );
    configure(
        &mut feature,
        &mut properties,
        &mut parameters,
        &mut dimensions,
    );
    properties = properties
        .into_iter()
        .map(|record| {
            use crate::feature::{
                AUXILIARY_ENUM_TYPE, BOOLEAN_TYPE, BOUNDARY_PATCH_TYPE, EXTENT_TYPE,
                FEATURE_DIMENSIONS_TYPE, OBJECT_COLLECTION_TYPE, PART_OPERATION_TYPE,
                PROFILE_SELECTION_TYPE, SURFACE_BODY_TYPE, WORK_AXIS_TYPE,
            };
            let type_id = match &record.kind {
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::PartOperation,
                    ..
                } => PART_OPERATION_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Extent,
                    ..
                } => EXTENT_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    type_value: 3,
                    ..
                } => crate::feature::revolve::CONTROL_TYPE,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    ..
                } => AUXILIARY_ENUM_TYPE,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::BoundaryPatch,
                    ..
                } => BOUNDARY_PATCH_TYPE,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::FeatureDimensions,
                    ..
                } => FEATURE_DIMENSIONS_TYPE,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    ..
                } => OBJECT_COLLECTION_TYPE,
                PmDcFeaturePropertyKind::Boolean { .. } => BOOLEAN_TYPE,
                PmDcFeaturePropertyKind::WorkAxis { .. } => WORK_AXIS_TYPE,
                PmDcFeaturePropertyKind::SurfaceBody { .. } => SURFACE_BODY_TYPE,
                PmDcFeaturePropertyKind::ProfileSelection { .. } => PROFILE_SELECTION_TYPE,
                _ => panic!("unexpected revolve fixture property"),
            };
            Located::new(
                (*record).clone(),
                crate::record_identity::RecordTypeId::from_bytes(type_id),
                record.identity.segment_token.clone(),
                record.identity.record_ordinal,
            )
        })
        .collect();
    let label = test_label(101, 6, REVOLVE_CLASS_ID, &[51]);
    let mut index = test_projection_index(
        &properties,
        &raw_parameters,
        &parameters,
        std::slice::from_ref(&raw_sketch),
        std::slice::from_ref(&neutral_sketch),
        &[],
        &[],
        std::slice::from_ref(&entity_link),
    );
    index.dimensions = cadmpeg_core::decode::unique_index(dimensions.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("projection context");
    let Some(result) = crate::feature::project_revolve(&ctx, &feature, &label, &index, losses)
    else {
        if charge_refusal {
            if let Err(reason) = crate::feature::revolve::indexed_operands(&feature, &index) {
                losses.push(reason.note());
            }
        }
        return None;
    };
    Some(result.map(|result| {
        (
            index
                .operations
                .borrow()
                .get(&feature.id())
                .expect("operation")
                .clone(),
            result,
        )
    }))
}

fn replace_slot(source: &mut PmDcFeature, slot: usize, value: u32) {
    let mut json = json::to_value(&source).expect("feature JSON");
    json["properties"]["references"][slot] =
        json::to_value(reference(value)).expect("reference JSON");
    *source = json::from_value(json).expect("feature frame");
}

#[test]
fn a_quarter_turn_reaches_the_side_that_the_work_axis_span_selects() {
    use cadmpeg_test_support::revolve::swept_box;

    const EPS_SWEEP_MM: f64 = 1.0e-9;

    for (span, control, low_z, high_z) in [
        (2.0, 0, -20.0, 0.0),
        (-2.0, 0, 0.0, 20.0),
        (2.0, 1, 0.0, 20.0),
        (-2.0, 1, -20.0, 0.0),
    ] {
        let (feature, _) = generated_revolve_with(1, |_, properties, parameters, _| {
            cache(
                &mut parameters[0],
                Some(ParameterValue::Angle(
                    Angle::new(std::f64::consts::FRAC_PI_2).expect("angle"),
                )),
            );
            let mut json = json::to_value(&properties[3]).expect("axis JSON");
            json["kind"]["span"] = cadmpeg_core::json!([0.0, span, 0.0]);
            properties[3] = json::from_value(json).expect("axis");
            let record = properties
                .iter_mut()
                .find(|p| p.identity.record_ordinal == 9)
                .expect("control");
            *record = test_property(
                9,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    type_value: 3,
                    value: control,
                },
            );
        })
        .expect("candidate")
        .expect("partial revolve");
        let Operation::Revolve {
            origin,
            direction,
            angle,
            ..
        } = feature
        else {
            panic!("partial revolve")
        };
        let axis = cadmpeg_ir::design::construction::AxisValue {
            origin,
            direction: cadmpeg_ir::units::UnitVector3::normalized(direction.get())
                .expect("a nonzero axis direction"),
        };
        // A profile on the +X side of the axis, which passes through x = 5 mm.
        let profile = [Point3::new(15.0, 0.0, 0.0), Point3::new(25.0, 3.0, 0.0)];
        let (low, high) = swept_box(&profile, &axis, 0.0..=angle.get());
        assert!((low[2] - low_z).abs() <= EPS_SWEEP_MM, "{low:?}");
        assert!((high[2] - high_z).abs() <= EPS_SWEEP_MM, "{high:?}");
        assert!((low[0] - 5.0).abs() <= EPS_SWEEP_MM, "{low:?}");
        assert!((high[0] - 25.0).abs() <= EPS_SWEEP_MM, "{high:?}");
    }
}

#[test]
fn a_fixed_angle_of_one_full_turn_needs_no_direction() {
    let with_control = |control: u16, angle: f64| {
        generated_revolve_with(1, |_, properties, parameters, _| {
            cache(
                &mut parameters[0],
                Some(ParameterValue::Angle(Angle::new(angle).expect("angle"))),
            );
            let record = properties
                .iter_mut()
                .find(|p| p.identity.record_ordinal == 9)
                .expect("control");
            *record = test_property(
                9,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Auxiliary,
                    type_value: 3,
                    value: control,
                },
            );
        })
    };
    for control in [0, 1] {
        let (feature, _) = with_control(control, std::f64::consts::TAU)
            .expect("candidate")
            .expect("full turn");
        assert!(
            matches!(feature, Operation::Revolve { angle, direction, .. }
            if angle.get() == std::f64::consts::TAU && direction.get() == Vector3::new(0.0, 1.0, 0.0)),
            "control {control}"
        );
    }
    let (feature, _) = with_control(2, std::f64::consts::TAU)
        .expect("candidate")
        .expect("symmetric turn");
    assert!(
        matches!(feature, Operation::Revolve { symmetric: true, angle, .. }
        if angle.get() == std::f64::consts::TAU)
    );
    assert!(with_control(3, std::f64::consts::TAU).is_none());
    for angle in [std::f64::consts::TAU - 1.0e-6, std::f64::consts::PI] {
        let (feature, _) = with_control(1, angle)
            .expect("reverse candidate")
            .expect("reverse revolve");
        assert!(matches!(feature,
            Operation::Revolve { direction, .. }
            if direction.get() == Vector3::new(0.0, -1.0, 0.0)));
    }
}

#[test]
fn slot16_projects_both_values_and_reports_only_the_true_control() {
    let (expected, expected_result) = generated_revolve(REVOLVE_EXTENT_FULL)
        .expect("candidate")
        .expect("revolve");
    for extent in [1, REVOLVE_EXTENT_FULL] {
        for value in [false, true] {
            let mut losses = Vec::new();
            let (projected, result) = generated_revolve_with_losses(
                extent,
                |source, properties, _, _| {
                    properties.push(test_property(
                        90,
                        PmDcFeaturePropertyKind::Boolean {
                            name: String::new(),
                            name_value: 0,
                            value,
                        },
                    ));
                    replace_slot(source, 16, 91);
                    let arena = DecodeArena::new();
                    let (ctx, _) =
                        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                            .expect("native arena context");
                    let mut ir = cadmpeg_ir::CadIr::empty();
                    let namespace = ir
                        .native
                        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"));
                    namespace
                        .set_arena(&ctx, "pm_dc_feature_properties", properties)
                        .expect("native properties");
                    let retained: Vec<PmDcFeatureProperty> = namespace
                        .arena_as_for_decode(&ctx, "pm_dc_feature_properties")
                        .expect("retained native properties");
                    assert_eq!(retained.len(), properties.len());
                    for property in properties.iter() {
                        assert!(retained.contains(property));
                    }
                    let control = retained
                        .iter()
                        .find(|property| property.identity.record_ordinal == 90)
                        .expect("slot-16 property");
                    assert!(matches!(control.kind,
                        PmDcFeaturePropertyKind::Boolean { value: actual, .. } if actual == value));
                },
                &mut losses,
            )
            .expect("candidate")
            .expect("revolve");
            if extent == REVOLVE_EXTENT_FULL {
                assert_eq!(revolve_signature(&projected), revolve_signature(&expected));
                assert_eq!(result, expected_result);
            }
            assert_eq!(losses.len(), usize::from(value));
            if value {
                let loss = &losses[0];
                assert_eq!(loss.code.namespace(), "inventor");
                assert_eq!(loss.code.local_code(), "feature.revolve-control-unresolved");
                assert!(loss.message.contains("slot-16"));
                assert!(loss
                    .message
                    .contains("retained natively with unresolved meaning"));
            }
        }
    }
}

#[test]
fn a_reverse_turn_within_the_full_turn_tolerance_keeps_its_axis() {
    let angle = std::f64::consts::TAU - 1.0e-13;
    let (feature, _) = generated_revolve_with(1, |_, properties, parameters, _| {
        cache(
            &mut parameters[0],
            Some(ParameterValue::Angle(Angle::new(angle).expect("angle"))),
        );
        let record = properties
            .iter_mut()
            .find(|p| p.identity.record_ordinal == 9)
            .expect("control");
        *record = test_property(
            9,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Auxiliary,
                type_value: 3,
                value: 1,
            },
        );
    })
    .expect("candidate")
    .expect("full turn");
    assert!(
        matches!(feature, Operation::Revolve { angle, direction, .. }
        if angle.get() == std::f64::consts::TAU && direction.get() == Vector3::new(0.0, 1.0, 0.0))
    );
}

#[test]
fn an_assumed_direction_reading_is_charged_outside_its_settled_form() {
    for (version, control, charged) in [
        (16, 0, false),
        (16, 1, false),
        (16, 2, true),
        (15, 0, false),
        (15, 1, true),
        (17, 1, true),
        (21, 1, true),
        (21, 2, true),
    ] {
        let mut losses = Vec::new();
        generated_revolve_with_losses(
            1,
            |source, properties, _, _| {
                source.edit(|payload| payload.save_version_major = version);
                let record = properties
                    .iter_mut()
                    .find(|p| p.identity.record_ordinal == 9)
                    .expect("control");
                *record = test_property(
                    9,
                    PmDcFeaturePropertyKind::Enumeration {
                        family: PmDcFeatureEnumFamily::Auxiliary,
                        type_value: 3,
                        value: control,
                    },
                );
            },
            &mut losses,
        )
        .expect("candidate")
        .expect("revolve");
        let count = losses
            .iter()
            .filter(|note| note.code.local_code() == "feature.revolve-direction-assumed")
            .count();
        assert_eq!(count, usize::from(charged), "{version} {control}");
    }
}
