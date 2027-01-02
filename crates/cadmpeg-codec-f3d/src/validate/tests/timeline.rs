// SPDX-License-Identifier: Apache-2.0

fn design_type(
    id: &str,
    type_guid: &str,
    entities: &[u64],
) -> cadmpeg_f3d_native::records::entity_header::SegmentType {
    use cadmpeg_f3d_native::records::entity_header::{
        BaseTypeGuid, SegmentType, DESIGN_MODULE_FUSION,
    };
    let is_timeline = type_guid == crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID;
    SegmentType::try_new(
        id.into(),
        cadmpeg_f3d_native::records::entity_header::SegmentTypeData {
            byte_offset: id.rsplit_once('#').unwrap().1.parse().unwrap(),
            type_guid: type_guid.to_owned().try_into().unwrap(),
            type_guid_offset: 4,
            base_type_guid: if is_timeline {
                BaseTypeGuid::Guid {
                    value: crate::design::decode::meta::FEATURE_TIMELINE_BASE_TYPE_GUID
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    offset: 8,
                }
            } else {
                BaseTypeGuid::Absent
            },
            version: if is_timeline {
                crate::design::decode::meta::FEATURE_TIMELINE_TYPE_VERSIONS[1]
            } else {
                1
            },
            version_offset: 44,
            module: DESIGN_MODULE_FUSION.into(),
            entities: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                entities
                    .iter()
                    .map(|value| cadmpeg_f3d_native::records::identity::Located {
                        value: *value,
                        offset: 100,
                    })
                    .collect(),
            ),
        },
    )
    .unwrap()
}

fn native() -> cadmpeg_f3d_native::native::F3dNative {
    use cadmpeg_f3d_native::records::{
        entity_header::{DesignFeatureTimeline, DesignTimelineFrame},
        identity::Located,
        references::DesignClassTag,
    };
    let meta = "f3d:FusionAssetName[Active]/Design1/MetaStream.dat";
    let bulk = "FusionAssetName[Active]/Design1/BulkStream.dat";
    cadmpeg_f3d_native::native::F3dNative {
        design_types: vec![
            design_type(
                &format!("{meta}:design-type#0"),
                crate::design::decode::meta::FEATURE_TIMELINE_TYPE_GUID,
                &[35],
            ),
            design_type(
                &format!("{meta}:design-type#1"),
                "11111111-2222-3333-4444-555555555555",
                &[17, 101],
            ),
        ],
        design_feature_timelines: vec![DesignFeatureTimeline::try_new(
            cadmpeg_f3d_native::ids::native_design_feature_timeline_id(bulk, 200),
            DesignTimelineFrame::new(
                200,
                60,
                220,
                240,
                vec![Located {
                    value: 101,
                    offset: 245,
                }],
            )
            .unwrap(),
            DesignClassTag::try_from("256".to_owned()).unwrap(),
            std::num::NonZeroU64::new(35).unwrap(),
            0,
            std::num::NonZeroU64::new(17).unwrap(),
        )
        .unwrap()],
        ..cadmpeg_f3d_native::native::F3dNative::default()
    }
}

fn history_scope(
    record_index: u32,
    state: i64,
    previous: Option<i64>,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    scope_of(DesignFeatureKind::Hole, record_index, state, previous)
}

fn scope_of(
    kind: cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind,
    record_index: u32,
    state: i64,
    previous: Option<i64>,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
    let mut scope = DesignParameterScope::try_empty(
        &format!("f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-parameter-scope#{record_index}"),
        kind,
        record_index,
    ).unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = previous;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn forward_history_native() -> cadmpeg_f3d_native::native::F3dNative {
    use cadmpeg_f3d_native::records::{
        entity_header::{DesignFeatureTimeline, DesignTimelineFrame},
        identity::{Located, ReferenceRun},
    };
    let mut native = native();
    native.design_types[1].set_entities(ReferenceRun::located(vec![
        Located {
            value: 17,
            offset: 100,
        },
        Located {
            value: 101,
            offset: 108,
        },
        Located {
            value: 100,
            offset: 116,
        },
    ]));
    let timeline = &native.design_feature_timelines[0];
    native.design_feature_timelines[0] = DesignFeatureTimeline::try_new(
        timeline.id().clone(),
        DesignTimelineFrame::new(
            200,
            80,
            220,
            240,
            vec![
                Located {
                    value: 101,
                    offset: 245,
                },
                Located {
                    value: 100,
                    offset: 256,
                },
            ],
        )
        .unwrap(),
        timeline.class_tag.clone(),
        timeline.record_index,
        timeline.source_ordinal,
        timeline.context_record_index,
    )
    .unwrap();
    native
        .design_parameter_scopes
        .push(history_scope(100, 7, None));
    native
        .design_parameter_scopes
        .push(history_scope(101, 8, Some(7)));
    native
}

/// A document that holds no design keeps the scopes of its component items,
/// and the timeline that orders them stays in the source.
#[test]
fn scope_order_is_checked_only_where_the_document_holds_design_intent() {
    use cadmpeg_core::decode::DecodeDepth;

    let mut native = forward_history_native();
    native.design_feature_timelines.clear();
    native.design_types.clear();
    crate::test_support::with_decode_context(|service_ctx| {
        for (depth, reported) in [(DecodeDepth::Design, true), (DecodeDepth::Geometry, false)] {
            let mut ir = cadmpeg_ir::CadIr::empty();
            ir.set_scope(depth.scope());
            let ctx = super::validation_ctx(&ir, &native, service_ctx);
            let mut findings = Vec::new();
            super::super::design_records::validate_feature_timelines(&ctx, &mut findings).unwrap();
            assert_eq!(
                findings.iter().any(|finding| finding.message
                    == "Fusion Design scopes have no complete authored order"),
                reported,
                "{depth}"
            );
        }
    });
}

#[test]
fn cyclic_scope_history_dependency_reports_validator_finding() {
    use cadmpeg_core::decode::DecodeDepth;

    let mut native = forward_history_native();
    native.design_parameter_scopes = vec![
        history_scope(100, 1, None),
        history_scope(101, 9, Some(7)),
        history_scope(201, 5, Some(7)),
        history_scope(202, 7, Some(5)),
    ];
    crate::test_support::with_decode_context(|service_ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.set_scope(DecodeDepth::Design.scope());
        let ctx = super::validation_ctx(&ir, &native, service_ctx);
        let mut findings = Vec::new();
        super::super::design_records::validate_feature_timelines(&ctx, &mut findings).unwrap();
        assert!(findings.iter().any(|finding| {
            finding.message == "Fusion Design scope history-state dependency is cyclic"
        }));
    });
}

/// A stream whose order does not read leaves the other streams checked.
#[test]
fn a_stream_without_a_readable_order_leaves_the_other_streams_checked() {
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    let mut native = forward_history_native();
    native.design_parameter_scopes = vec![
        history_scope(100, 1, None),
        history_scope(101, 9, Some(7)),
        history_scope(201, 5, Some(7)),
        history_scope(202, 7, Some(5)),
    ];
    // A stream without a timeline reads no order from an ordinal that leaves a gap.
    let mut unordered = DesignParameterScope::try_empty(
        "f3d:other:design-parameter-scope#3",
        DesignFeatureKind::native("Position"),
        3,
    )
    .unwrap();
    unordered
        .try_edit(|draft| {
            draft.feature_ordinal = std::num::NonZeroU32::new(2).unwrap();
            draft.layout_fixture_tail();
            draft.reference_members = ReferenceRun::unlocated(vec![7]);
            draft.layout_fixture_references();
        })
        .unwrap();
    native.design_parameter_scopes.push(unordered);
    crate::test_support::with_decode_context(|service_ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.set_scope(DecodeDepth::Design.scope());
        let ctx = super::validation_ctx(&ir, &native, service_ctx);
        let mut findings = Vec::new();
        super::super::design_records::validate_feature_timelines(&ctx, &mut findings).unwrap();
        for message in [
            "Fusion Design scopes have no complete authored order",
            "Fusion Design scope history-state dependency is cyclic",
        ] {
            assert!(findings.iter().any(|finding| finding.message == message));
        }
    });
}

/// Two source-pair scopes of the first timeline item stand beside a scope of
/// the second one. A document without the Design body map places a pair only by
/// its snapshot, and the order check covers the scopes with a place.
#[test]
fn a_source_pair_without_a_known_hold_gives_no_order_finding() {
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_f3d_native::records::feature::derived_base::{
        DesignDerivedBaseSnapshot, DesignDerivedBaseSource,
    };
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
    use cadmpeg_f3d_native::records::identity::Located;

    let located = |value| Located { value, offset: 0 };
    let pair = |record_index, states: [i64; 2], snapshot| {
        let mut scope = scope_of(
            DesignFeatureKind::native("Derived Base Feature"),
            record_index,
            states[1],
            Some(states[0]),
        );
        scope.derived_base_source = Some(DesignDerivedBaseSource {
            parameter_body: located(1),
            result_body: located(u64::from(record_index) + 100),
            owner_record: located(101),
            source_body: located(2),
            result_repeat_offset: 0,
            snapshot,
        });
        scope
    };
    let captured = Some(DesignDerivedBaseSnapshot { body_slot: 1 });
    for (later, snapshot, forward) in [
        (history_scope(100, 9, Some(8)), None, 0),
        (history_scope(100, 9, Some(8)), captured.clone(), 0),
        (history_scope(100, 7, None), None, 0),
        (history_scope(100, 7, None), captured, 1),
    ] {
        let mut native = forward_history_native();
        assert!(native.design_body_bindings.is_empty());
        native.design_parameter_scopes =
            vec![later, pair(202, [7, 8], snapshot), pair(203, [4, 5], None)];
        let findings = crate::test_support::with_decode_context(|service_ctx| {
            let mut ir = cadmpeg_ir::CadIr::empty();
            ir.set_scope(DecodeDepth::Design.scope());
            let ctx = super::validation_ctx(&ir, &native, service_ctx);
            let mut findings = Vec::new();
            super::super::design_records::validate_feature_timelines(&ctx, &mut findings).unwrap();
            findings
        });
        let expected =
            vec!["Fusion Design history edge runs forward in its feature timeline"; forward];
        let found = findings.iter().map(|finding| finding.message.as_str());
        assert_eq!(found.collect::<Vec<_>>(), expected);
    }
}
