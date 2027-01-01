// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::ParameterValue;
use crate::feature::maps::BodyDecision;
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{Operation, PatternLaw, Seed};
use crate::feature::tests::{
    cache, neutral_parameter, raw_parameter, reference, reference_list, segment, test_header,
    test_projection_index, test_property,
};
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::test_fixtures::{content_at, parse as with_bytes};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::hex_array;
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::bytes::push_fields;

fn suppression(version: u8, pairs: &[[u32; 2]]) -> Vec<u8> {
    let stamps: &[i32] = match version {
        0..=22 => &[],
        23..=24 => &[-1],
        _ => &[-1, 0],
    };
    let mut bytes = content_at(1, version, stamps);
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000u16.to_le_bytes());
    bytes.extend_from_slice(
        &u32::try_from(pairs.len())
            .expect("valid synthetic pattern fixture")
            .to_le_bytes(),
    );
    if !pairs.is_empty() {
        bytes.extend_from_slice(&[0; 8]);
    }
    for pair in pairs {
        for value in pair {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn suppression_coordinates_and_header_stamps_are_bounded() {
    for version in [19, 23, 25, 28, 29, 30, 31] {
        let bytes = suppression(version, &[[2, 3], [4, 1]]);
        let operand = with_bytes(&bytes, |ctx, source| {
            parse(ctx, SUPPRESSION_TYPE, source, version)
        })
        .expect("valid synthetic pattern fixture");
        assert!(matches!(operand, Operand::Suppression { pairs } if pairs == [[2, 3], [4, 1]]));
        for end in 0..bytes.len() {
            assert!(with_bytes(&bytes[..end], |ctx, source| parse(
                ctx,
                SUPPRESSION_TYPE,
                source,
                version
            ))
            .is_err());
        }
        let mut extra = bytes;
        extra.push(0);
        assert!(with_bytes(&extra, |ctx, source| parse(
            ctx,
            SUPPRESSION_TYPE,
            source,
            version
        ))
        .is_err());
    }
    let mut oversized = suppression(19, &[]);
    oversized.extend_from_slice(&[0; 8]);
    oversized[26..30].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(with_bytes(&oversized, |ctx, source| parse(
        ctx,
        SUPPRESSION_TYPE,
        source,
        19
    ))
    .is_err());
}

fn cached_line(type_id: [u8; 16], version: u8, span: [f64; 3]) -> Vec<u8> {
    let mut bytes = cached_selection_prefix(version, -1, 1, 0, 23);
    for value in [0.0; 3].into_iter().chain(span).chain([0.0; 3]) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend_from_slice(&93u32.to_le_bytes());
    if type_id == EDGE_DIRECTION_TYPE {
        bytes.extend_from_slice(&94u32.to_le_bytes());
    }
    bytes
}

fn cached_selection_prefix(
    version: u8,
    state: i32,
    value: u32,
    zero: u16,
    curve_form: u32,
) -> Vec<u8> {
    let mut bytes = content_at(2, version, &[]);
    bytes.extend_from_slice(&state.to_le_bytes());
    for reference in [91u32, 92] {
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes.extend_from_slice(&zero.to_le_bytes());
    bytes.extend_from_slice(&curve_form.to_le_bytes());
    bytes
}

#[test]
fn cached_line_span_has_no_stamps_and_rejects_invalid_geometry() {
    for version in [19, 25, 28] {
        for type_id in [EDGE_DIRECTION_TYPE, LINE_DIRECTION_TYPE] {
            let bytes = cached_line(type_id, version, [0.0, 8.0, 0.0]);
            let operand = with_bytes(&bytes, |ctx, source| parse(ctx, type_id, source, version))
                .expect("valid synthetic pattern fixture");
            assert!(
                matches!(operand, Operand::Line { span, .. } if span == Vector3::new(0.0, 8.0, 0.0))
            );
            for end in 0..bytes.len() {
                assert!(with_bytes(&bytes[..end], |ctx, source| parse(
                    ctx, type_id, source, version
                ))
                .is_err());
            }
            for span in [[0.0; 3], [f64::NAN, 1.0, 0.0], [f64::INFINITY, 1.0, 0.0]] {
                let bytes = cached_line(type_id, version, span);
                assert!(
                    with_bytes(&bytes, |ctx, source| parse(ctx, type_id, source, version)).is_err()
                );
            }
        }
    }
}

fn pattern(version: u8, second: bool) -> PmDcPatternFeature {
    let base = if version >= 21 { 18 } else { 12 };
    let mut slots = vec![reference(0); base + 14];
    for (slot, index) in [
        (0, 81),
        (1, 82),
        (2, 83),
        (4, 84),
        (5, 85),
        (6, 91),
        (9, 86),
        (11, 91),
        (base, 87),
        (base + 2, 71),
        (base + 4, 88),
        (base + 6, 91),
        (base + 8, 91),
        (base + 10, 91),
        (base + 12, 91),
    ] {
        slots[slot] = reference(index);
    }
    if second {
        for (slot, index) in [
            (base + 1, 89),
            (base + 3, 72),
            (base + 5, 90),
            (base + 7, 91),
            (base + 9, 91),
            (base + 11, 91),
            (base + 13, 91),
        ] {
            slots[slot] = reference(index);
        }
    }
    Located::new(
        super::super::PmDcPatternFeaturePayload {
            save_version_major: version,
            header: crate::pmdc::PmDcContentHeader {
                flags_extension: (version >= 28).then_some(0),
                ..test_header()
            },
            state: -1,
            outline_value: 0,
            properties: reference_list(&[]),
            value: 0,
            participants: reference_list(&[3, 8]),
            family: PmDcPatternFamily::Rectangular,
            property_slots: slots,
            control: 0,
            extension_values: match version {
                29.. => {
                    let mut values = vec![0; if version == 29 { 8 } else { 14 }];
                    values[5] = if second { 6 } else { 3 };
                    values
                }
                _ => Vec::new(),
            },
        },
        RecordTypeId::from_bytes(super::super::RECTANGULAR_PATTERN_FEATURE_TYPE),
        segment(),
        20,
    )
}

fn raw_records(operands: &Operands) -> Vec<crate::native::RseRecordRecord> {
    operands
        .raw
        .iter()
        .filter_map(|((token, ordinal), type_id)| {
            let type_id = type_id.as_ref()?;
            Some(
                json::from_value(cadmpeg_core::json!({
                    "id": format!("inventor:rse:record#{token}-{ordinal}"),
                    "token": token, "ordinal": ordinal, "selector": 0, "type_index": 0,
                    "type_id": crate::pmdc::type_id_string(*type_id),
                    "payload_offset": 0, "payload_len": operands.lengths.get(&(token.clone(), *ordinal)).copied().unwrap_or(0), "payload_sha256": "0".repeat(64),
                    "trailing_payload_len": 0, "trailer_len": 0, "trailer_sha256": "0".repeat(64)
                }))
                .expect("synthetic raw record"),
            )
        })
        .collect()
}

fn pattern_signature(operation: &Operation) -> serde_json::Value {
    let Operation::Pattern {
        seeds,
        law:
            PatternLaw::Linear {
                direction,
                spacing,
                count,
                symmetric,
                second,
                omitted,
                ..
            },
    } = operation
    else {
        panic!("linear pattern")
    };
    let seeds = seeds
        .iter()
        .map(|seed| match seed {
            Seed::Feature(id) => cadmpeg_core::json!(["feature", id.as_str()]),
            Seed::Bodies(bodies) => match &bodies.decision {
                BodyDecision::Local { native, names } => {
                    cadmpeg_core::json!(["local", native, names])
                }
                _ => panic!("local seed"),
            },
        })
        .collect::<Vec<_>>();
    let second = second.as_ref().map(|axis| cadmpeg_core::json!({
        "direction": axis.direction.get(), "spacing": axis.spacing.get(), "count": axis.count, "symmetric": axis.symmetric,
        "whole_length": axis.whole_length, "count_parameter": axis.count_parameter.as_ref().map(cadmpeg_ir::design::ids::ParameterId::as_str)
    }));
    cadmpeg_core::json!({ "seeds": seeds, "direction": direction.map(cadmpeg_ir::scalar::NonzeroVector3::get),
        "spacing": spacing.get(), "count": count, "symmetric": symmetric, "second": second, "omitted": omitted })
}

fn spacing_parameters(
    spacings: [f64; 2],
) -> [(crate::design::PmDcParameter, crate::design::ReadParameter); 2] {
    [(70, spacings[0]), (71, spacings[1])].map(|(ordinal, spacing)| {
        let raw = raw_parameter(ordinal);
        let read = neutral_parameter(
            &raw,
            ParameterValue::Length(Length::new(spacing).expect("valid synthetic pattern fixture")),
        );
        (raw, read)
    })
}

fn project_fixture(
    source: &PmDcPatternFeature,
    change: impl FnOnce(&mut Operands, &mut history::History, &mut Vec<PmDcFeatureProperty>),
) -> Option<Operation> {
    project_fixture_with_spacings(source, [6.0, 4.0], change)
}

fn project_fixture_with_spacings(
    source: &PmDcPatternFeature,
    spacings: [f64; 2],
    change: impl FnOnce(&mut Operands, &mut history::History, &mut Vec<PmDcFeatureProperty>),
) -> Option<Operation> {
    let mut properties = vec![
        test_property(
            82,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: 0,
                model_value: 0,
            },
        ),
        test_property(
            84,
            PmDcFeaturePropertyKind::References {
                family: super::super::PmDcFeatureReferenceFamily::FeatureDimensions,
                items: reference_list(&[]),
            },
        ),
        test_property(
            85,
            PmDcFeaturePropertyKind::References {
                family: super::super::PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(&[96]),
            },
        ),
        test_property(
            86,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: 3,
                model_value: 3,
            },
        ),
        test_property(
            88,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: 2,
                model_value: 2,
            },
        ),
        test_property(
            90,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            },
        ),
        test_property(
            95,
            PmDcFeaturePropertyKind::SurfaceBody {
                body: reference(97),
            },
        ),
    ];
    let (raw, neutral): (Vec<_>, Vec<_>) = spacing_parameters(spacings).into_iter().unzip();
    let transform = Located::new(
        crate::sketch::PmDcTransformPayload {
            save_version_major: source.save_version_major,
            header: test_header(),
            prefix_present: false,
            matrix: crate::compact_matrix::CompactMatrix::try_from_rows(
                0x8421,
                0x7bde,
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            )
            .expect("valid synthetic pattern fixture"),
        },
        RecordTypeId::from_bytes(crate::pmdc::inventor_id(0x9087_4d18)),
        segment(),
        80,
    );
    let mut operands = Operands::default();
    for (ordinal, type_id) in [
        (81, SUPPRESSION_TYPE),
        (83, SELECTION_CONTROL_TYPE),
        (87, LINE_DIRECTION_TYPE),
        (89, LINE_DIRECTION_TYPE),
    ] {
        operands.note_record("generated", ordinal, type_id);
    }
    operands.records.insert(
        ("generated".into(), 81),
        Some(Operand::Suppression { pairs: Vec::new() }),
    );
    operands.records.insert(
        ("generated".into(), 83),
        Some(Operand::SelectionControl {
            references: [reference(0); 2],
            value: 0,
        }),
    );
    for (ordinal, span) in [
        (87, Vector3::new(5.0, 0.0, 0.0)),
        (89, Vector3::new(0.0, -2.0, 0.0)),
    ] {
        operands.records.insert(
            ("generated".into(), ordinal),
            Some(Operand::Line {
                state: -1,
                reverse: reference(91),
                geometry: reference(92),
                links: vec![reference(93)],
                span,
                segments: 1,
            }),
        );
    }
    for ordinal in [2, 7] {
        operands.note_record("generated", ordinal, super::super::FEATURE_TYPE);
    }
    operands.note_record("generated", 91, crate::pmdc::inventor_id(0xce52_df3e));
    operands.note_record("generated", 92, crate::pmdc::inventor_id(0x9087_4d15));
    let mut history = history::History::default();
    for (record, ordinal) in [(2, 2), (7, 5), (20, 7)] {
        history.placements.insert(
            record,
            history::HistoryPlacement {
                ordinal,
                kind: history::HistoryNodeKind::Feature,
                below_end_of_part: false,
                model_history: true,
                model_root: 0,
                holder: crate::feature::history::WorkGeometryHolder::User,
            },
        );
    }
    change(&mut operands, &mut history, &mut properties);
    for (key, operand) in &operands.records {
        if let (Some(operand), Some(Some(type_id))) = (operand, operands.raw.get(key)) {
            if let Some(len) = operand_length(source.save_version_major, *type_id, operand) {
                operands.lengths.insert(key.clone(), len);
            }
        }
    }
    let transforms = [transform];
    let index = test_projection_index(&properties, &raw, &neutral, &[], &[], &[], &transforms, &[]);
    let projected = with_bytes(&[], |ctx, _| {
        super::project(ctx, source, &index, &operands, &history)
    });
    let Some(projected) = projected else {
        let losses = native_losses(std::iter::once(source), Nodes::EMPTY, &properties);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.rectangular-pattern-operands-native"
        );
        return None;
    };
    let result = projected.expect("synthetic pattern projection succeeds");
    let feature = index
        .operations
        .borrow()
        .get(&source.id())
        .cloned()
        .expect("pattern operation");
    let signature = pattern_signature(&feature);
    let reads = |source: &PmDcPatternFeature, index: &ProjectionIndex<'_>, operands: &Operands| {
        with_bytes(&[], |ctx, _| {
            super::project(ctx, source, index, operands, &history)
        })
        .and_then(Result::ok)
        .is_some_and(|read_result| {
            index
                .operations
                .borrow()
                .get(&source.id())
                .is_some_and(|read| pattern_signature(read) == signature)
                && read_result == result
        })
    };
    assert!(reads(source, &index, &operands));
    if let Operation::Pattern { seeds, .. } = &feature {
        if let [Seed::Bodies(source_selection)] = seeds.as_slice() {
            let BodyDecision::Local { names, native } = &source_selection.decision else {
                panic!("local body seed")
            };
            assert_eq!(&result.native_ref, native);
            assert_eq!(
                result
                    .bodies
                    .iter()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    .collect::<Vec<_>>(),
                names.iter().map(String::as_str).collect::<Vec<_>>()
            );
        }
    }
    let native = operands.native_records().expect("native operands");
    let wire = json::to_value(&native).expect("serialize operands");
    let restored: Vec<NativeOperand> = json::from_value(wire).expect("restore operands");
    let raw_records = raw_records(&operands);
    for number in [81, 83, 87, 89] {
        if number == 89
            && source.property_slots[if source.save_version_major >= 21 {
                19
            } else {
                13
            }]
            .index()
                == 0
        {
            continue;
        }
        let mut wrong_length = raw_records.clone();
        let record = wrong_length
            .iter_mut()
            .find(|record| record.ordinal == number)
            .expect("raw operand");
        let mut wire = json::to_value(&*record).expect("serialize raw operand");
        wire["payload_len"] = cadmpeg_core::json!(record.payload_len() + 1);
        *record = json::from_value(wire).expect("alter raw operand length");
        let changed = Operands::from_native(&native, &wrong_length);
        assert!(!reads(source, &index, &changed), "operand length {number}");
    }

    let restored = Operands::from_native(&restored, &raw_records);
    assert!(reads(source, &index, &restored));
    assert!(native.iter().all(|record| restored.matches_record(record)));
    for (position, record) in native.iter().enumerate() {
        if !matches!(**record, Operand::Line { .. })
            || !source
                .property_slots
                .iter()
                .any(|reference| reference.record_ordinal() == Some(record.identity.record_ordinal))
        {
            continue;
        }
        let mut unresolved = native.clone();
        unresolved[position] = Located::new(
            Operand::Unresolved,
            record.identity.type_id.clone(),
            record.identity.segment_token.clone(),
            record.identity.record_ordinal,
        );
        assert!(!reads(
            source,
            &index,
            &Operands::from_native(&unresolved, &raw_records)
        ));
        for state in [-1, 0, 1, 2, 3] {
            let mut changed = native.clone();
            let mut payload = (**record).clone();
            let Operand::Line { state: value, .. } = &mut payload else {
                panic!("unexpected branch");
            };
            *value = state;
            changed[position] = Located::new(
                payload,
                record.identity.type_id.clone(),
                record.identity.segment_token.clone(),
                record.identity.record_ordinal,
            );
            let admitted = match hex_array::<16>(record.identity.type_id.as_str().as_bytes()) {
                Some(LINE_DIRECTION_TYPE) => state == -1,
                Some(EDGE_DIRECTION_TYPE) => matches!(state, 1 | 2),
                _ => false,
            };
            assert_eq!(
                reads(
                    source,
                    &index,
                    &Operands::from_native(&changed, &raw_records)
                ),
                admitted
            );
        }
    }
    let mut conflicting = native.clone();
    let mut wrong_type = native
        .iter()
        .find(|record| record.identity.record_ordinal == 81)
        .expect("suppression operand")
        .clone();
    wrong_type.identity.type_id = RecordTypeId::from_bytes(LINE_DIRECTION_TYPE);
    conflicting.push(wrong_type);
    let conflicting = Operands::from_native(&conflicting, &raw_records);
    assert!(!reads(source, &index, &conflicting));

    assert!(!reads(source, &index, &Operands::from_native(&native, &[])));
    let mut duplicate = native.clone();
    duplicate.extend(native.iter().cloned());
    assert!(!reads(
        source,
        &index,
        &Operands::from_native(&duplicate, &raw_records)
    ));
    for index_of_extension in 0..source.extension_values.len() {
        let mut payload = (**source).clone();
        payload.extension_values[index_of_extension] += 1;
        let altered = Located::new(
            payload,
            source.identity.type_id.clone(),
            segment(),
            source.identity.record_ordinal,
        );
        assert!(!reads(&altered, &index, &operands));
    }

    assert!(native_losses(
        std::iter::once(source),
        Nodes {
            nodes: &[Node::feature(&source.identity, source.id(), 0, None).expect("node")],
            operations: &std::collections::BTreeMap::from([(source.id(), feature.clone())])
        },
        &properties,
    )
    .is_empty());
    for number in 0..source.property_slots.len() {
        let mut payload = (**source).clone();
        payload.property_slots[number] =
            reference(if payload.property_slots[number].index() == 0 {
                999
            } else {
                0
            });
        let altered = Located::new(
            payload,
            source.identity.type_id.clone(),
            segment(),
            source.identity.record_ordinal,
        );
        assert!(!reads(&altered, &index, &operands), "slot {number}");
    }
    let base = if source.save_version_major >= 21 {
        18
    } else {
        12
    };
    let axes = if source.property_slots[base + 1].index() == 0 {
        1
    } else {
        2
    };
    for number in [2, 5]
        .into_iter()
        .chain((0..axes).flat_map(|axis| [8, 10, 12].map(|offset| base + offset + axis)))
    {
        let mut payload = (**source).clone();
        payload.property_slots[number] = reference(99);
        let changed_source = Located::new(
            payload,
            source.identity.type_id.clone(),
            segment(),
            source.identity.record_ordinal,
        );
        let mut changed_properties = properties.clone();
        changed_properties.push(test_property(
            98,
            PmDcFeaturePropertyKind::Boolean {
                name: String::new(),
                name_value: 0,
                value: true,
            },
        ));
        assert!(!reads(
            &changed_source,
            &test_projection_index(
                &changed_properties,
                &raw,
                &neutral,
                &[],
                &[],
                &[],
                &transforms,
                &[]
            ),
            &operands
        ));
    }
    assert!(!reads(
        source,
        &test_projection_index(&properties, &raw, &neutral, &[], &[], &[], &[], &[]),
        &operands
    ));
    for axis in 0..axes {
        for spacing in [0.0, -1.0] {
            let mut altered = neutral.clone();
            cache(
                &mut altered[axis],
                Some(ParameterValue::Length(
                    Length::new(spacing).expect("finite spacing"),
                )),
            );
            let altered_index =
                test_projection_index(&properties, &raw, &altered, &[], &[], &[], &transforms, &[]);
            assert!(!reads(source, &altered_index, &operands));
        }
    }
    for ordinal in [82, 86, 88] {
        if ordinal == 88 && axes == 1 {
            continue;
        }
        let mut altered = properties.clone();
        let record = altered
            .iter_mut()
            .find(|record| record.identity.record_ordinal == ordinal)
            .expect("integer variable");
        let mut payload = (**record).clone();
        let PmDcFeaturePropertyKind::RdxVariable { nominal_value, .. } = &mut payload.kind else {
            panic!("integer variable");
        };
        *nominal_value += 1;
        *record = Located::new(payload, record.identity.type_id.clone(), segment(), ordinal);
        let altered_index =
            test_projection_index(&altered, &raw, &neutral, &[], &[], &[], &transforms, &[]);
        assert!(!reads(source, &altered_index, &operands));
    }
    let mut shifted_payload = (*transforms[0]).clone();
    shifted_payload.matrix = crate::compact_matrix::CompactMatrix::try_from_rows(
        0,
        0,
        [
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    )
    .expect("finite translated matrix");
    let shifted = [Located::new(
        shifted_payload,
        transforms[0].identity.type_id.clone(),
        segment(),
        80,
    )];
    let shifted_index =
        test_projection_index(&properties, &raw, &neutral, &[], &[], &[], &shifted, &[]);
    assert!(!reads(source, &shifted_index, &operands));
    assert!(with_bytes(&[], |ctx, _| super::project(
        ctx,
        source,
        &shifted_index,
        &operands,
        &history
    ))
    .is_none());
    let losses = native_losses(std::iter::once(source), Nodes::EMPTY, &properties);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.rectangular-pattern-operands-native"
    );
    Some(feature)
}

#[test]
fn rectangular_patterns_keep_exact_seeds_and_both_directions() {
    for version in [19, 23, 25, 29, 30] {
        for second in [false, true] {
            let feature = project_fixture(&pattern(version, second), |_, _, _| {})
                .expect("valid synthetic pattern fixture");
            let Operation::Pattern {
                seeds,
                law:
                    PatternLaw::Linear {
                        direction,
                        spacing,
                        count,
                        second: actual,
                        omitted,
                        ..
                    },
            } = feature
            else {
                panic!("linear pattern")
            };
            assert!(
                matches!(seeds.as_slice(), [Seed::Feature(first), Seed::Feature(second)] if first.as_str() == "inventor:design:feature#generated-2" && second.as_str() == "inventor:design:feature#generated-7")
            );
            assert!(omitted.is_empty());
            assert_eq!(count, 3);
            assert_eq!(spacing.get(), 6.0);
            assert_eq!(
                direction.expect("direction").get(),
                Vector3::new(1.0, 0.0, 0.0)
            );
            assert_eq!(actual.is_some(), second);
            if let Some(actual) = actual {
                assert_eq!(actual.count, 2);
                assert_eq!(actual.spacing.get(), 4.0);
                assert_eq!(actual.direction.get(), Vector3::new(0.0, -1.0, 0.0));
            }
        }
    }
}

#[test]
fn cached_work_axes_use_the_shared_grammar_and_direct_axes_stay_native() {
    let mut bytes = content_at(7, 25, &[-1, 3]);
    for value in [0u32; 4] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    push_fields(&mut bytes, "u16:2 u16:0x3000 u32:0");
    for value in [0.0, 0.0, 0.0, 0.0, 0.0, -4.0] {
        bytes.extend_from_slice(&f64::to_le_bytes(value));
    }
    bytes.push(0);
    let axis = with_bytes(&bytes, |ctx, source| {
        super::super::parse_work_axis(ctx, source, 25)
    })
    .expect("valid synthetic pattern fixture");
    let properties = [Located::new(
        axis,
        RecordTypeId::from_bytes(WORK_AXIS_TYPE),
        segment(),
        87,
    )];
    let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
    let source = pattern(25, false);
    let mut operands = Operands::default();
    assert!(direction(&source, 22, &index, &operands).is_none());
    operands.note_record("generated", 87, WORK_AXIS_TYPE);
    let actual = NonzeroVector3::from(
        axis_direction(&properties[0], 25).expect("valid synthetic work axis"),
    );
    assert_eq!(actual, Vector3::new(0.0, 0.0, -1.0));
    assert!(direction(&source, 22, &index, &operands).is_none());
    assert!(project_fixture(&source, |operands, _, target_properties| {
        operands
            .raw
            .insert(("generated".into(), 87), Some(WORK_AXIS_TYPE));
        operands.records.remove(&("generated".into(), 87));
        target_properties.push(properties[0].clone());
    })
    .is_none());
    operands.note_record("generated", 87, WORK_AXIS_TYPE);
    assert!(direction(&source, 22, &index, &operands).is_none());
    let mut cached_axis = properties[0].clone();
    cached_axis.identity.record_ordinal = 91;
    let feature = project_fixture(&source, |operands, _, properties| {
        operands
            .raw
            .insert(("generated".into(), 91), Some(WORK_AXIS_TYPE));
        if let Some(Some(Operand::Line { span, .. })) =
            operands.records.get_mut(&("generated".into(), 87))
        {
            *span = Vector3::new(0.0, 0.0, -4.0);
        }
        properties.push(cached_axis);
    })
    .expect("valid synthetic pattern fixture");
    let Operation::Pattern {
        law: PatternLaw::Linear { direction, .. },
        ..
    } = feature
    else {
        panic!("linear")
    };
    assert_eq!(
        direction.expect("direction").get(),
        Vector3::new(0.0, 0.0, -1.0)
    );
}

#[test]
fn suppression_coordinates_reject_zero_seed_and_repetition() {
    for pairs in [vec![[0, 2]], vec![[1, 1]], vec![[2, 1], [2, 1]]] {
        let bytes = suppression(19, &pairs);
        assert!(with_bytes(&bytes, |ctx, source| parse(
            ctx,
            SUPPRESSION_TYPE,
            source,
            19
        ))
        .is_err());
    }
}

#[test]
fn both_pattern_directions_apply_each_reversal_independently() {
    for reversed_first in [false, true] {
        for reversed_second in [false, true] {
            let feature = project_fixture(&pattern(19, true), |operands, _, properties| {
                for (ordinal, reference_index, value) in
                    [(87, 98, reversed_first), (89, 99, reversed_second)]
                {
                    let Some(Some(Operand::Line { reverse, .. })) =
                        operands.records.get_mut(&("generated".into(), ordinal))
                    else {
                        panic!("line");
                    };
                    *reverse = reference(reference_index);
                    properties.push(test_property(
                        reference_index - 1,
                        PmDcFeaturePropertyKind::Boolean {
                            name: String::new(),
                            name_value: 0,
                            value,
                        },
                    ));
                }
            })
            .expect("two directions");
            let Operation::Pattern {
                law:
                    PatternLaw::Linear {
                        direction: Some(first),
                        second: Some(second),
                        ..
                    },
                ..
            } = feature
            else {
                panic!("two directions")
            };
            assert_eq!(
                first.get(),
                Vector3::new(if reversed_first { -1.0 } else { 1.0 }, 0.0, 0.0)
            );
            assert_eq!(
                second.direction.get(),
                Vector3::new(0.0, if reversed_second { 1.0 } else { -1.0 }, 0.0)
            );
        }
    }
}

#[test]
fn cached_edge_directions_check_both_source_slots_and_their_frame_lengths() {
    for version in [19, 25, 29, 30, 31] {
        assert!(project_fixture(&pattern(version, true), |operands, _, _| {
            operands.note_record("generated", 93, crate::pmdc::class_offsets::FACE_ITEM_TYPE);
            for ordinal in [87, 89] {
                operands
                    .raw
                    .insert(("generated".into(), ordinal), Some(EDGE_DIRECTION_TYPE));
                let Some(Some(Operand::Line { state, links, .. })) =
                    operands.records.get_mut(&("generated".into(), ordinal))
                else {
                    panic!("line");
                };
                *state = 1;
                links.push(reference(94));
            }
        })
        .is_some());
        assert!(project_fixture(&pattern(version, true), |operands, _, _| {
            operands
                .raw
                .insert(("generated".into(), 89), Some(EDGE_DIRECTION_TYPE));
        })
        .is_none());
    }
}

fn computation_words(nominal: u32, model: u32) -> PmDcFeatureProperty {
    test_property(
        82,
        PmDcFeaturePropertyKind::RdxVariable {
            name: String::new(),
            name_value: 0,
            nominal_value: nominal,
            model_value: model,
        },
    )
}

fn computation_mode_property(mode: u32) -> PmDcFeatureProperty {
    computation_words(mode, mode)
}

fn set_computation_variable(properties: &mut [PmDcFeatureProperty], variable: PmDcFeatureProperty) {
    let record = properties
        .iter_mut()
        .find(|record| record.identity.record_ordinal == 82)
        .expect("computation-mode variable");
    *record = variable;
}

fn set_computation_mode(properties: &mut [PmDcFeatureProperty], mode: u32) {
    set_computation_variable(properties, computation_mode_property(mode));
}

#[test]
fn computation_modes_project_one_direction_with_adjust_and_optimized_assumed() {
    for version in [19, 20, 23, 29] {
        for mode in [0, 1, 2] {
            let source = pattern(version, false);
            let feature = project_fixture(&source, |_, _, properties| {
                set_computation_mode(properties, mode);
            })
            .expect("pattern with a known computation mode projects");
            let Operation::Pattern {
                seeds,
                law:
                    PatternLaw::Linear {
                        direction,
                        spacing,
                        count,
                        second,
                        omitted,
                        symmetric,
                        ..
                    },
            } = feature.clone()
            else {
                panic!("linear pattern")
            };
            assert!(
                matches!(seeds.as_slice(), [Seed::Feature(first), Seed::Feature(next)] if first.as_str() == "inventor:design:feature#generated-2" && next.as_str() == "inventor:design:feature#generated-7")
            );
            assert_eq!(
                direction.expect("direction").get(),
                Vector3::new(1.0, 0.0, 0.0)
            );
            assert_eq!(spacing.get(), 6.0);
            assert_eq!(count, 3);
            assert!(second.is_none());
            assert!(omitted.is_empty());
            assert!(!symmetric);
            let nodes = [Node::feature(&source.identity, source.id(), 0, None).expect("node")];
            let operations = std::collections::BTreeMap::from([(source.id(), feature.clone())]);
            assert!(native_losses(
                std::iter::once(&source),
                Nodes {
                    nodes: &nodes,
                    operations: &operations,
                },
                &[computation_mode_property(mode)],
            )
            .is_empty());
            let loss = computation_assumed_loss(&source, &[computation_mode_property(mode)]);
            if mode == 0 {
                assert!(loss.is_none());
            } else {
                let loss = loss.expect("computation loss");
                assert_eq!(
                    loss.code,
                    crate::loss::InventorLossCode::FeatureRectangularPatternComputationAssumed
                        .kind()
                );
                let option = if mode == 1 { "Adjust" } else { "Optimized" };
                assert!(loss.message.contains(option));
                assert!(loss.message.contains(&format!("computation mode {mode}")));
                assert!(loss
                    .message
                    .contains("instances are read as translated copies of the seeds"));
                assert!(!loss.message.contains("pitch"));
            }
        }
    }
    let source = pattern(19, false);
    let mut payload = (*source).clone();
    payload.family = PmDcPatternFamily::Mirror;
    let mirror = Located::new(payload, source.identity.type_id.clone(), segment(), 20);
    assert!(computation_assumed_loss(&mirror, &[computation_mode_property(2)]).is_none());
}

#[test]
fn unread_computation_modes_keep_the_pattern_native_and_name_the_mode() {
    for mode in [3, 7, u32::MAX] {
        let source = pattern(19, false);
        assert!(project_fixture(&source, |_, _, properties| {
            set_computation_mode(properties, mode);
        })
        .is_none());
        let losses = native_losses(
            std::iter::once(&source),
            Nodes::EMPTY,
            &[computation_mode_property(mode)],
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            crate::loss::InventorLossCode::FeatureRectangularPatternOperandsNative.kind()
        );
        assert!(losses[0]
            .message
            .contains(&format!("computation mode {mode} has no construction rule")));
    }
    let source = pattern(19, false);
    for (nominal, model) in [(1, 2), (2, 1), (0, 1)] {
        assert!(project_fixture(&source, |_, _, properties| {
            set_computation_variable(properties, computation_words(nominal, model));
        })
        .is_none());
    }
    for properties in [
        vec![computation_mode_property(0)],
        vec![computation_words(1, 2)],
        vec![computation_words(3, 4)],
        Vec::new(),
    ] {
        let unresolved = native_losses(std::iter::once(&source), Nodes::EMPTY, &properties);
        assert_eq!(unresolved.len(), 1);
        assert_eq!(
            unresolved[0].code,
            crate::loss::InventorLossCode::FeatureRectangularPatternOperandsNative.kind()
        );
        assert!(unresolved[0]
            .message
            .contains("construction operands are unresolved"));
        assert!(!unresolved[0].message.contains("computation mode"));
    }
}

#[test]
fn cached_arc_edge_parses_valid_geometry_and_leaves_invalid_unresolved() {
    let arc = |version: u8,
               axis: [f64; 3],
               ref_dir: [f64; 3],
               radius: f64,
               start: f64,
               end: f64,
               pick: [f64; 3]| {
        let mut bytes = cached_selection_prefix(version, 2, 1, 0, ARC_CURVE_FORM_VALUE);
        for value in [1.0_f64, 2.0, 3.0]
            .into_iter()
            .chain(axis)
            .chain(ref_dir)
            .chain([radius, start, end])
            .chain(pick)
        {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(1);
        bytes.extend_from_slice(&93u32.to_le_bytes());
        bytes.extend_from_slice(&94u32.to_le_bytes());
        bytes
    };
    for version in [17, 19, 25, 28] {
        let bytes = arc(
            version,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            5.0,
            0.0,
            std::f64::consts::FRAC_PI_2,
            [1.0, 7.0, 3.0],
        );
        let operand = with_bytes(&bytes, |ctx, source| {
            parse(ctx, EDGE_DIRECTION_TYPE, source, version)
        })
        .expect("valid arc operand");
        assert!(matches!(
            operand,
            Operand::Arc { radius, links: [a, b], .. }
                if radius.to_bits() == 5.0_f64.to_bits() && a.index() == 93 && b.index() == 94
        ));
        assert_eq!(
            operand_length(version, EDGE_DIRECTION_TYPE, &operand),
            Some(cadmpeg_core::decode::u64_from_index(bytes.len()))
        );
        assert!(operand_type(&operand, EDGE_DIRECTION_TYPE));
        assert!(!operand_type(&operand, LINE_DIRECTION_TYPE));
        let wire = json::to_value(&operand).expect("serializable");
        let decoded: Operand = json::from_value(wire).expect("restorable");
        assert!(matches!(decoded, Operand::Arc { .. }));
    }
    // Non-positive radius, equal angles, non-unit/non-orthogonal frame, off-circle pick stay unresolved.
    let bad = [
        arc(
            17,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            0.0,
            0.0,
            1.0,
            [1.0, 2.0, 3.0],
        ),
        arc(
            17,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            5.0,
            1.0,
            1.0,
            [6.0, 2.0, 3.0],
        ),
        arc(
            17,
            [0.0, 0.0, 2.0],
            [1.0, 0.0, 0.0],
            5.0,
            0.0,
            1.0,
            [6.0, 2.0, 3.0],
        ),
        arc(
            17,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.1],
            5.0,
            0.0,
            1.0,
            [6.0, 2.0, 3.0],
        ),
        arc(
            17,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            5.0,
            0.0,
            1.0,
            [8.0, 2.0, 3.0],
        ),
    ];
    for bytes in bad {
        let operand = with_bytes(&bytes, |ctx, source| {
            parse(ctx, EDGE_DIRECTION_TYPE, source, 17)
        })
        .expect("framed unresolved");
        assert!(matches!(operand, Operand::Unresolved));
    }
}

#[test]
fn a_circular_pattern_seeds_a_rectangular_pattern() {
    assert!(project_fixture(&pattern(19, true), |operands, _, _| {
        operands.raw.insert(
            ("generated".into(), 2),
            Some(super::super::CIRCULAR_PATTERN_FEATURE_TYPE),
        );
    })
    .is_some());
}

#[test]
fn oblique_work_axis_scaled_by_seven_matches_cached_span() {
    let mut bytes = content_at(7, 25, &[-1, 3]);
    for value in [0u32; 4] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    push_fields(&mut bytes, "u16:2 u16:0x3000 u32:0");
    for value in [0.0, 0.0, 0.0, 0.7, 1.4, 2.1] {
        bytes.extend_from_slice(&f64::to_le_bytes(value));
    }
    bytes.push(0);
    let axis = with_bytes(&bytes, |ctx, source| {
        super::super::parse_work_axis(ctx, source, 25)
    })
    .expect("valid synthetic pattern fixture");
    let cached_axis = Located::new(
        axis,
        RecordTypeId::from_bytes(WORK_AXIS_TYPE),
        segment(),
        91,
    );
    let source = pattern(25, false);
    let feature = project_fixture(&source, |operands, _, properties| {
        operands
            .raw
            .insert(("generated".into(), 91), Some(WORK_AXIS_TYPE));
        if let Some(Some(Operand::Line { span, .. })) =
            operands.records.get_mut(&("generated".into(), 87))
        {
            *span = Vector3::new(0.1, 0.2, 0.3);
        }
        properties.push(cached_axis);
    });
    assert!(
        feature.is_some(),
        "oblique work axis scaled by 7 must match cached span"
    );
}

mod body_seeds;
mod count_bindings;
mod line_chains;
mod omissions;
mod whole_length;
