// SPDX-License-Identifier: Apache-2.0
//! Thread annotations and native face selections.

use super::*;
use crate::feature::operation::Operation;
use crate::feature::{FACE_COLLECTION_TYPE, THREAD_CLASS_ID};
use crate::pmdc::class_offsets::FACE_ITEM_TYPE;
use cadmpeg_core::serde_erase::json;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn thread_property(ordinal: u32, kind: PmDcFeaturePropertyKind) -> TestResult<PmDcFeatureProperty> {
    let type_id = match &kind {
        PmDcFeaturePropertyKind::FaceItem { .. } => FACE_ITEM_TYPE,
        PmDcFeaturePropertyKind::Boolean { .. } => BOOLEAN_TYPE,
        PmDcFeaturePropertyKind::EdgeItem { .. } => crate::pmdc::class_offsets::EDGE_ITEM_TYPE,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            ..
        } => FACE_COLLECTION_TYPE,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            ..
        } => crate::feature::EDGE_COLLECTION_TYPE,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FeatureDimensions,
            ..
        } => crate::pmdc::class_offsets::FEATURE_DIMENSIONS_TYPE,
        PmDcFeaturePropertyKind::RdxVariable { .. } => {
            crate::pmdc::class_offsets::RDX_VARIABLE_TYPE
        }
        _ => return Err("unsupported Thread fixture property".into()),
    };
    let property = test_property(ordinal, kind);
    Ok(Located::new(
        (*property).clone(),
        crate::record_identity::RecordTypeId::from_bytes(type_id),
        segment(),
        ordinal,
    ))
}

fn thread_fixture() -> TestResult<(PmDcFeature, PmDcFeatureLabel, Vec<PmDcFeatureProperty>)> {
    let source = test_feature(
        0,
        9,
        &[
            (0, 10),
            (1, 11),
            (2, 12),
            (3, 20),
            (4, 21),
            (5, 15),
            (6, 16),
            (7, 30),
            (8, 18),
        ],
    );
    let label = test_label(0, 1, THREAD_CLASS_ID, &[]);
    let mut properties = vec![
        thread_property(
            10,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[20]),
            },
        )?,
        thread_property(
            19,
            PmDcFeaturePropertyKind::FaceItem {
                index_references: PmDcU32List::new(
                    2,
                    Some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                    vec![0x8000_0001],
                )
                .ok_or("invalid face-item fixture list")?,
            },
        )?,
        thread_property(
            15,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                items: reference_list(&[]),
            },
        )?,
        thread_property(
            18,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                items: reference_list(&[21, 22]),
            },
        )?,
        thread_property(
            30,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: 0,
                model_value: 0,
            },
        )?,
    ];
    for (ordinal, value) in [(11, true), (12, false), (16, false)] {
        properties.push(thread_property(
            ordinal,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value,
            },
        )?);
    }
    Ok((source, label, properties))
}

#[test]
fn thread_refuses_open_selections_and_propagates_entity_limits() -> TestResult {
    let (source, label, properties) = thread_fixture()?;
    let parameters = [raw_parameter(20), raw_parameter(21)];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())?;
    {
        let index = test_projection_index(&properties, &parameters, &[], &[], &[], &[], &[], &[]);
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (limited, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
        assert!(
            matches!(crate::feature::project_thread(&limited, &source, &label, &index),
            Some(Err(CodecError::ResourceLimit(limit)))
                if limit.operation == "project Inventor thread annotation")
        );
        let index =
            test_projection_index(&properties, &parameters[..1], &[], &[], &[], &[], &[], &[]);
        assert!(crate::feature::project_thread(&ctx, &source, &label, &index).is_none());
    }
    let mut empty = properties.clone();
    empty[1] = thread_property(
        19,
        PmDcFeaturePropertyKind::FaceItem {
            index_references: PmDcU32List::new(2, None, Vec::new())
                .ok_or("invalid empty face list")?,
        },
    )?;
    let index = test_projection_index(&empty, &parameters, &[], &[], &[], &[], &[], &[]);
    assert!(crate::feature::project_thread(&ctx, &source, &label, &index).is_none());
    let mut wrong_kind = properties.clone();
    wrong_kind[1] = thread_property(
        19,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    )?;
    let index = test_projection_index(&wrong_kind, &parameters, &[], &[], &[], &[], &[], &[]);
    assert!(crate::feature::project_thread(&ctx, &source, &label, &index).is_none());
    for items in [
        reference_list(&[]),
        reference_list(&[0]),
        reference_list(&[100]),
    ] {
        let mut candidate = properties.clone();
        candidate[0] = thread_property(
            10,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items,
            },
        )?;
        let index = test_projection_index(&candidate, &parameters, &[], &[], &[], &[], &[], &[]);
        assert!(crate::feature::project_thread(&ctx, &source, &label, &index).is_none());
    }
    Ok(())
}

#[test]
fn thread_projects_parsed_metric_and_inch_sizes_with_native_polarities() -> TestResult {
    use crate::test_support::thread::definition_bytes;
    for (version, nominal, designation, standard, form, pitch, expected_diameter, expected_pitch) in [
        (
            19,
            "6",
            "M6x1",
            "ANSI Metric M Profile",
            0x00ca,
            "1",
            6.0,
            1.0,
        ),
        (
            19,
            "6",
            "M6x1",
            "ANSI Metric M Profile",
            0x10ca,
            "1",
            6.0,
            1.0,
        ),
        (
            19,
            "6",
            "M6x0.75",
            "ANSI Metric M Profile",
            0x10ce,
            "0.75",
            6.0,
            0.75,
        ),
        (
            19,
            "6",
            "M6x1",
            "ANSI Metric M Profile",
            0x10ea,
            "1",
            6.0,
            1.0,
        ),
        (19, "6", "M6x1", "ISO Metric profile", 0x00ca, "1", 6.0, 1.0),
        (
            19,
            "6",
            "M6x0.75",
            "ANSI Metric M Profile",
            0x10ee,
            "0.75",
            6.0,
            0.75,
        ),
        (
            19,
            "6",
            "M6x0.75",
            "ISO Metric profile",
            0x10ee,
            "0.75",
            6.0,
            0.75,
        ),
        (
            19,
            "0.25",
            "1/4-20 UNC",
            "ANSI Unified Screw Threads",
            0x18f2,
            "20",
            6.35,
            1.27,
        ),
        (
            19,
            "0.25",
            "1/4-28 UNF",
            "ANSI Unified Screw Threads",
            0x18f2,
            "28",
            6.35,
            25.4 / 28.0,
        ),
        (
            19,
            "1",
            "1-8 UNC",
            "ANSI Unified Screw Threads",
            0x18f2,
            "8",
            25.4,
            3.175,
        ),
        (
            21,
            "6",
            "M6x1",
            "ANSI Metric M Profile",
            0x10ea,
            "1",
            6.0,
            1.0,
        ),
        (
            21,
            "6",
            "M6x0.75",
            "ANSI Metric M Profile",
            0x10ee,
            "0.75",
            6.0,
            0.75,
        ),
    ] {
        let (mut source, mut label, mut properties) = thread_fixture()?;
        source.edit(|value| value.save_version_major = version);
        label.edit(|value| {
            value.save_version_major = version;
            value.header.owner = crate::pmdc::PmDcReference::from_packed(0x8000_0001);
        });
        let parameters = [raw_parameter(20), raw_parameter(21)];
        let bytes = definition_bytes(
            1,
            label.identity.record_ordinal + 1,
            nominal,
            designation,
            standard,
            form,
            pitch,
        );
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())?;
        let definition = crate::record_identity::Located::new(
            crate::feature::thread::parse(&ctx, view, version)?,
            crate::record_identity::RecordTypeId::from_bytes(crate::feature::thread::TYPE),
            segment(),
            2000,
        );
        let definitions = [definition];
        for polarity in [false, true] {
            for ordinal in [11, 12, 16] {
                let property = properties
                    .iter_mut()
                    .find(|property| property.identity.record_ordinal == ordinal)
                    .ok_or("missing Boolean fixture")?;
                property.edit(|property| {
                    if let PmDcFeaturePropertyKind::Boolean { value, .. } = &mut property.kind {
                        *value = polarity;
                    }
                });
            }
            let mut index =
                test_projection_index(&properties, &parameters, &[], &[], &[], &[], &[], &[]);
            index.thread_definitions = &definitions;
            crate::feature::project_thread(&ctx, &source, &label, &index)
                .ok_or("missing thread")??;
            let operation = index
                .operations
                .borrow()
                .get(&source.id())
                .cloned()
                .ok_or("missing operation")?;
            let Operation::Thread {
                diameter: Some(diameter),
                pitch: Some(pitch),
                ..
            } = operation
            else {
                return Err("missing resolved sizing".into());
            };
            assert_eq!(diameter.get(), expected_diameter);
            assert_eq!(pitch.get(), expected_pitch);
            let mut invalid = json::to_value(&definitions[0])?;
            invalid["controls_prefix"][1] = cadmpeg_core::json!(0xffff);
            let invalid = [json::from_value(invalid)?];
            index.thread_definitions = &invalid;
            crate::feature::project_thread(&ctx, &source, &label, &index)
                .ok_or("missing native-sizing annotation")??;
            let fallback = index
                .operations
                .borrow()
                .get(&source.id())
                .cloned()
                .ok_or("missing operation")?;
            assert!(matches!(fallback, Operation::Thread {
                diameter: None, pitch: None,
                standard: Some(actual_standard), designation: Some(actual_designation), ..
            } if actual_standard.as_str() == standard && actual_designation.as_str() == designation));
            assert_eq!(
                crate::feature::thread::partial_loss(1)
                    .ok_or("missing native-sizing loss")?
                    .code
                    .local_code(),
                "feature.thread-definition-partial"
            );
        }
    }
    Ok(())
}

#[test]
fn malformed_thread_definition_records_issue_with_ordinal_and_detail() {
    use crate::container::InventorContainer;
    use crate::test_support::test_fixtures::primary_envelope_fixture_with_design_version;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let bytes = primary_envelope_fixture_with_design_version(
        &[],
        &[(crate::feature::thread::TYPE, vec![0_u8; 4])],
        22,
    );
    let arena = DecodeArena::new();
    let (ctx, source) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let container = InventorContainer::open(&ctx, source).expect("container");
    let framing = std::cell::OnceCell::new();
    let history =
        crate::feature::history_states::History::new(&container.rse.active_carrier, &framing);
    let found = crate::feature::inventory(&ctx, &container.rse, &history).expect("feature inv");
    assert_eq!(found.thread_definition_layout_native, 1);
    assert_eq!(
        found.issues.len(),
        1,
        "expected a RecordIssue for malformed thread definition"
    );
    assert_eq!(found.issues[0].record_ordinal, 0);
    assert!(
        !found.issues[0].detail.is_empty(),
        "expected parse error detail in RecordIssue"
    );
}
