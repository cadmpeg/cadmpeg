// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_histories::ScopeHistories;

#[test]
fn a_later_timeline_reports_only_built_state_changing_features() {
    use crate::loss::F3dLossCode;
    use cadmpeg_core::decode::DecodeDepth;

    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model.product_definitions.push(definition(
        root.as_str(),
        ProductDefinition::root(root.clone(), ExternalDocument::default()).storage,
        &[],
    ));
    let [second, third] = ["A.f3d", "B.f3d"]
        .map(|member| format!("f3d:{member}@FusionAssetName[Active]/Design1/BulkStream.dat"));
    let mut rolled = scope(&third, DesignFeatureKind::Extrude, 40);
    let mut flags = tail_flags([false; 2], false, true);
    flags.state_offset += rolled.feature_ordinal_offset();
    flags.no_result_offset += rolled.feature_ordinal_offset();
    rolled.tail_flags = Some(flags);
    let mut combine = scope(&second, DesignFeatureKind::Combine, 30);
    let mut flags = tail_flags([false; 2], false, false);
    flags.state_offset += combine.feature_ordinal_offset();
    flags.no_result_offset += combine.feature_ordinal_offset();
    combine.tail_flags = Some(flags);
    let scopes = [
        scope(STREAM, DesignFeatureKind::Extrude, 10),
        scope(&second, DesignFeatureKind::Sketch, 20),
        combine,
        rolled,
    ];
    let rolled = crate::record_ids::neutral_feature_id(&scopes[3]);
    let timelines = [
        timeline(STREAM, 0, &[10]),
        timeline(&second, 0, &[20, 30]),
        timeline(&third, 0, &[40]),
    ];
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(ctx, "design_feature_timelines", &timelines)
            .unwrap();
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(ctx, namespace, &scopes).unwrap();
        namespace
            .set_arena(
                ctx,
                crate::design_v11::records::HISTORIES,
                &[cadmpeg_f3d_native::history_records::AsmHistory::new(
                    "f3d:BREP.test:asm-history#0".into(),
                    0,
                    None,
                    false,
                    Vec::new(),
                )],
            )
            .unwrap();
        super::super::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
    });
    assert!(matches!(
        &ir.design.containers[2],
        Container::Ordered { rollback: Some(Rollback::Before(Member::Feature(feature))), .. }
            if feature == &rolled
    ));
    assert!(ir.is_stateless(&ir.design.features[1].id, None).unwrap());
    let [loss] = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateUnread.kind())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert!(loss.message.contains(ir.design.features[2].id.as_str()));
    for feature in [&ir.design.features[1].id, &rolled] {
        assert!(!loss.message.contains(feature.as_str()), "{loss:?}");
    }
}

#[test]
fn the_timeline_of_a_flat_pattern_is_the_later_one() {
    use crate::loss::F3dLossCode;

    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model.product_definitions.push(definition(
        root.as_str(),
        ProductDefinition::root(root.clone(), ExternalDocument::default()).storage,
        &["f3d:brep:entity#1"],
    ));
    let scopes = [scope(STREAM, DesignFeatureKind::Extrude, 10)];
    let extrude = crate::record_ids::neutral_feature_id(&scopes[0]);
    let timelines = [timeline(FLAT_PATTERN, 0, &[20]), timeline(STREAM, 0, &[10])];
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(ctx, "design_feature_timelines", &timelines)
            .unwrap();
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(ctx, namespace, &scopes).unwrap();
        namespace
            .set_arena(
                ctx,
                crate::design_v11::records::HISTORIES,
                &[cadmpeg_f3d_native::history_records::AsmHistory::new(
                    "f3d:BREP.test:asm-history#0".into(),
                    0,
                    None,
                    false,
                    Vec::new(),
                )],
            )
            .unwrap();
        super::super::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &std::collections::HashMap::new(),
            crate::design_v11::Reads::default(),
            &mut losses,
        )
        .unwrap();
    });
    let [state] = ir.design.scopes[0].current.as_slice() else {
        panic!("one current state")
    };
    let timeline = ir
        .design
        .containers
        .iter()
        .find(|container| container.id().as_str().contains("FusionAssetName"))
        .unwrap();
    assert_eq!(members(timeline), [Member::Feature(extrude.clone())]);
    assert_eq!(
        state.at,
        cadmpeg_ir::design::refs::Position::After(Member::Feature(extrude.clone()))
    );
    let [loss] = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateUnread.kind())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert!(loss.message.contains("FlatPatternAssetSubType"), "{loss:?}");
    assert!(!loss.message.contains(extrude.as_str()), "{loss:?}");
}

fn ordered(name: &str, features: &[&str]) -> Container {
    Container::Ordered {
        name: None,
        id: cadmpeg_ir::design::ids::ContainerId::mint(format!("f3d:design:timeline#{name}"))
            .unwrap(),
        kind: OrderedKind::Timeline,
        members: features
            .iter()
            .map(|feature| {
                Member::Feature(FeatureId::mint(format!("test:design:feature#{feature}")).unwrap())
            })
            .collect(),
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    }
}

#[test]
fn a_scope_whose_states_the_walk_does_not_reach_charges_a_loss() {
    let definition = ProductDefinitionId::mint("test:design:definition#scope").unwrap();
    let ir = cadmpeg_ir::CadIr::empty();
    let codes = |prefix: &str, bodiless: bool, containers: &[Container]| {
        let mut losses = Vec::new();
        super::super::unread_scope(&ir, &definition, prefix, bodiless, containers, &mut losses);
        losses
    };
    let [hosted] = codes("Hosted/", false, &[ordered("0", &["a"])])
        .try_into()
        .unwrap();
    assert_eq!(
        hosted.code,
        crate::loss::F3dLossCode::HistoryStatesUnread.kind()
    );
    assert!(
        hosted.message.contains("a document other than the root"),
        "{}",
        hosted.message
    );
    let [bodiless] = codes("", true, &[ordered("0", &["a"])]).try_into().unwrap();
    assert!(
        bodiless.message.contains("no current body"),
        "{}",
        bodiless.message
    );
    let [later] = codes("", false, &[ordered("0", &["a"]), ordered("1", &["b"])])
        .try_into()
        .unwrap();
    assert_eq!(
        later.code,
        crate::loss::F3dLossCode::HistoryStateUnread.kind()
    );
    assert!(
        later.message.contains("test:design:feature#b")
            && !later.message.contains("test:design:feature#a"),
        "{}",
        later.message
    );
    let names = (10..30).map(|item| format!("b{item}")).collect::<Vec<_>>();
    let names = names.iter().map(String::as_str).collect::<Vec<_>>();
    let [later] = codes("", false, &[ordered("0", &["a"]), ordered("1", &names)])
        .try_into()
        .unwrap();
    for name in names {
        assert!(later.message.contains(name), "{name}: {}", later.message);
    }
    assert!(codes("", false, &[ordered("0", &["a"])]).is_empty());
    assert!(codes("", true, &[ordered("0", &[])]).is_empty());
}

#[test]
fn an_archive_reads_a_combine_in_the_one_history_of_its_document_that_holds_its_states() {
    use crate::loss::F3dLossCode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_f3d_native::records::feature::combine::BooleanKind;
    use cadmpeg_f3d_native::records::feature::combine::{
        DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut;
    use cadmpeg_ir::design::options::BooleanOp;

    let mut combine = scope(STREAM, DesignFeatureKind::Combine, 30);
    let DesignScopePayloadMut::Combine(slot) = combine.payload_mut() else {
        panic!("combine scope")
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::Standard,
        operation: BooleanKind::Join,
        operation_offset: 0,
        keep_tools: true,
        keep_tools_offset: 0,
        target_record_index: 20,
        target_body_node: None,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: 21,
                external_identity: None,
                legacy_external_identity: None,
                body_node: None,
            },
            additional: Vec::new(),
        },
        destination: DesignCombineDestination::default(),
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    let mut root_history =
        crate::design_v11::body::tests::combine_transition(&mut combine, false, false);
    root_history.id = "f3d:BREP.test:asm-history#1".into();
    let mut member_history = root_history.clone();
    member_history.id = "f3d:A.f3d@BREP.test:asm-history#1".into();
    let scope_histories = crate::test_support::history::settled_histories([(
        combine.id.clone(),
        root_history.id.clone(),
    )]);
    let mut sibling_history = root_history.clone();
    sibling_history.id = "f3d:BREP.sibling:asm-history#1".into();
    let history_owners = HashMap::new();
    let projected = |bound: bool, other: &cadmpeg_f3d_native::history_records::AsmHistory| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let root = crate::tree::file_root_id();
        ir.model.product_definitions.push(definition(
            root.as_str(),
            ProductDefinition::root(root.clone(), ExternalDocument::default()).storage,
            &[],
        ));
        let bytes = crate::test_support::zip_fixture::f3d_with_smbh(&[]);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("the archive opens");
        let scan = crate::container::scan(&ctx, view).expect("the archive scans");
        let fidelity =
            cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b""));
        let empty = ScopeHistories::default();
        let bindings = if bound { &scope_histories } else { &empty };
        let mut decoded = super::super::records::Records {
            design_parameter_scopes: vec![combine.clone()],
            histories: vec![root_history.clone(), other.clone()],
            ..Default::default()
        };
        decoded.compact_histories(&[], Some(bindings));
        let walk = crate::design_v11::Walk {
            histories: crate::design_v11::states::HistorySource::Member(&scan),
            scope_histories: bindings,
            history_owners: &history_owners,
            fidelity: &fidelity,
        };
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(
                &ctx,
                "design_feature_timelines",
                &[timeline(STREAM, 0, &[30])],
            )
            .unwrap();
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(
            &ctx,
            namespace,
            std::slice::from_ref(&combine),
        )
        .unwrap();
        let mut losses = Vec::new();
        super::super::project(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            DecodeDepth::Design,
            &HashMap::new(),
            crate::design_v11::Reads {
                document: None,
                walk: Some(&walk),
                history_facts: decoded.take_history_facts(),
                ..Default::default()
            },
            &mut losses,
        )
        .unwrap();
        let op = ir
            .design
            .features
            .iter()
            .find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Combine(combine) => combine.op.clone(),
                _ => None,
            })
            .expect("a combine");
        let noted = |code: F3dLossCode| losses.iter().any(|loss| loss.code == code.kind());
        (
            op,
            noted(F3dLossCode::FeatureCombineKeptToolsCutAssumed),
            noted(F3dLossCode::FeatureCombineKeptToolsJoinAssumed),
        )
    };
    for (bound, other, expected) in [
        (true, &member_history, (BooleanOp::Cut, true, false)),
        (false, &member_history, (BooleanOp::Cut, true, false)),
        (true, &sibling_history, (BooleanOp::Cut, true, false)),
        (false, &sibling_history, (BooleanOp::Join, false, true)),
    ] {
        assert_eq!(projected(bound, other), expected, "{bound} {}", other.id);
    }
}

#[test]
fn an_archive_member_places_an_unlisted_sketch_after_its_stated_item() {
    use crate::design::sketches::{Sketch, Sketches};
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    let member = "f3d:member.f3d@FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut item = scope(member, DesignFeatureKind::Extrude, 10);
    let owner_stream = "f3d:member.f3d@FusionAssetName[Active]/Design2/BulkStream.dat";
    let mut owner = scope(owner_stream, DesignFeatureKind::Sketch, 20);
    for record in [&mut item, &mut owner] {
        record
            .try_edit(|draft| {
                draft.history_state_id = Some(10);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    let placement = DesignSketchPlacement {
        id: format!("{owner_stream}:design-sketch-placement#0"),
        scope_record_index: Some(20),
        entity_id: "Sketch_20".to_owned().try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "356".to_owned().try_into().unwrap(),
        record_index: 21,
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    };
    let mut sketches = Sketches {
        planar: vec![Sketch {
            id: crate::record_ids::neutral_sketch_id(&placement),
            name: None,
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            origin: None,
            profiles: Vec::new(),
            native_ref: Some(placement.id.clone()),
        }],
        ..Default::default()
    };
    let histories = crate::test_support::history::settled_histories([
        (
            item.id.clone(),
            "f3d:member.f3d@BREP:asm-history#0".to_owned(),
        ),
        (
            owner.id.clone(),
            "f3d:member.f3d@BREP:asm-history#0".to_owned(),
        ),
    ]);
    let expected = [
        crate::record_ids::neutral_feature_id(&item),
        crate::record_ids::neutral_feature_id(&owner),
    ];
    let mut records = super::super::records::Records {
        design_parameter_scopes: vec![scope(STREAM, DesignFeatureKind::Extrude, 1), item, owner],
        design_feature_timelines: vec![timeline(STREAM, 0, &[1]), timeline(member, 0, &[10])],
        design_sketch_placements: vec![placement],
        ..Default::default()
    };
    let mut params = Vec::new();
    let sources = super::super::Sources {
        body_tails: Ok(Vec::new()),
        records: &mut records,
        sketches: &mut sketches,
        parameters: &mut params,
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model
        .product_definitions
        .push(ProductDefinition::root(root, ExternalDocument::default()));
    ir.model.product_definitions.push(file_definition(
        cadmpeg_f3d_native::ids::member_definition_id(None, "member.f3d")
            .unwrap()
            .as_str(),
    ));
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::project(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &HashMap::new(),
            super::super::Reads {
                document: Some(sources),
                member_scope_histories: Some(&histories),
                ..Default::default()
            },
            &mut losses,
        )
        .unwrap();
    });
    assert_eq!(ir.design.scopes.len(), 2);
    assert!(ir.design.scopes.iter().all(|scope| scope.roots.len() == 1));
    let member_timeline = ir.design.containers.iter().find(|container| {
        matches!(container, Container::Ordered { members, .. } if members.contains(&Member::Feature(expected[0].clone())))
    }).unwrap();
    assert_eq!(members(member_timeline), expected.map(Member::Feature));
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == crate::loss::F3dLossCode::HistorySketchOwnerAssumed.kind()),
        "{losses:#?}"
    );
}

#[test]
fn synthetic_design_preserves_or_omits_historical_pick_anchor_state() {
    use crate::design_v11::body::tests::{face_operand, group, state as input_state};
    use crate::test_support::history_stream::DesignScale;
    use crate::test_support::zip_fixture::f3d_with_smbh;
    use cadmpeg_check::validate::validate_neutral_for_decode;
    use cadmpeg_core::decode::{DecodeDemand, DecodeDepth, DecodePolicy, Product};
    use cadmpeg_f3d_native::records::feature::extrude::{
        DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue, DesignExtrudeStart,
    };
    use cadmpeg_f3d_native::records::feature::input_state::DesignInputEntity;
    use cadmpeg_f3d_native::records::feature::scope::{DesignExtrudeScope, DesignScopePayload};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;
    use cadmpeg_f3d_native::records::topology::construction::{
        DesignConstructionOperandRole, DesignGroupEntity, DesignGroupSelection,
    };
    use cadmpeg_f3d_native::records::topology::extrude_selection::{
        DesignExtrudeFaceEncoding, DesignExtrudeFaceRole, DesignOperandRole,
    };
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, Witness};
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::Codec;

    let scale = DesignScale {
        states: 5,
        bodies: 5,
        faces_per_body: 1,
        updates_per_state: 1,
    };
    let historical_face_slot = i64::try_from(scale.active_records()).unwrap() + 6;
    let history_id = "f3d:BREP.Body1:asm-history#1".to_owned();

    let run = |smbh: Vec<u8>, with_states: bool| {
        let f3d_bytes = f3d_with_smbh(&smbh);
        let decoded = crate::F3dCodec
            .decode(
                &mut std::io::Cursor::new(&f3d_bytes),
                &cadmpeg_ir::DecodeOptions::default(),
            )
            .expect("base smbh decode");
        let mut ir = decoded.ir().clone();
        ir.design = cadmpeg_ir::CadIr::empty().design;
        let root_def = ir.model.product_definitions[0].id.clone();

        let make_extrude =
            |record: u32, prev: Option<i64>, curr: i64, refs: &[u32], start: DesignExtrudeStart| {
                let payload = DesignExtrudeScope {
                    extrude_prologue: Some(DesignExtrudePrologue::ReferenceAware {
                        reference: None,
                        common:
                            cadmpeg_f3d_native::records::feature::extrude::ExtrudeShiftedCommon {
                                operation: DesignExtrudeOperation::NewBody,
                                operation_offset: 0,
                                direction_face_extend_values: [1, 2],
                                side_extent_discriminators: [0, 0],
                                side_extent_discriminator_offsets: [0, 0],
                                direction_face_extend_offsets: [0, 0],
                                direction_reversed: false,
                                direction_reversed_offset: 0,
                                solid_operation: true,
                                solid_operation_offset: 0,
                                start,
                                start_offset: 0,
                            },
                        first_side_target_ordinal: None,
                        distance_tail: None,
                        opaque_distance_word: None,
                        extent: DesignExtrudeExtent::OneSidedDistance,
                    }),
                    ..DesignExtrudeScope::default()
                };
                let mut s = DesignParameterScope::try_empty(
                    &format!("{STREAM}:design-parameter-scope#{record}"),
                    DesignScopePayload::Extrude(Some(payload)),
                    record,
                )
                .unwrap();
                s.try_edit(|draft| {
                    draft.previous_history_state_id = prev;
                    draft.history_state_id = Some(curr);
                    draft.reference_members = ReferenceRun::unlocated(refs.to_vec());
                    draft.layout_fixture_frame();
                })
                .unwrap();
                s
            };

        let e1 = make_extrude(10, Some(2), 3, &[100], DesignExtrudeStart::ProfilePlane);
        let e2 = make_extrude(20, Some(3), 4, &[200], DesignExtrudeStart::ProfilePlane);
        let mut e3 = make_extrude(30, Some(4), 5, &[300, 302], DesignExtrudeStart::FromFace);
        e3.input_states = vec![input_state(
            3,
            vec![DesignInputEntity {
                entity: DesignGroupEntity::Face,
                slot: historical_face_slot,
                witness: Witness::default(),
                reversed: false,
                plain_edge: false,
            }],
        )];
        let e4 = make_extrude(40, Some(5), 6, &[400], DesignExtrudeStart::ProfilePlane);

        let make_group = |scope_record: u32,
                          ordinal: u32,
                          record: u32,
                          member: u32,
                          role: DesignConstructionOperandRole,
                          selected: Option<DesignGroupSelection>| {
            let mut g = group(ordinal, record, &[member], DesignOperandRole::FACES);
            let mut json_val = cadmpeg_core::serde_erase::json::to_value(&g).unwrap();
            json_val["id"] = cadmpeg_core::json!(format!("{STREAM}:group#{record}"));
            json_val["scope_record_index"] = cadmpeg_core::json!(scope_record);
            g = cadmpeg_core::serde_erase::json::from_value(json_val).unwrap();
            g.operand_role = role;
            g.selected = selected;
            g
        };

        let g1 = make_group(
            10,
            0,
            100,
            101,
            DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE),
            None,
        );
        let g2 = make_group(
            20,
            0,
            200,
            201,
            DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE),
            None,
        );
        let g3_profile = make_group(
            30,
            0,
            300,
            301,
            DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE),
            None,
        );
        let g3_start = make_group(
            30,
            1,
            302,
            303,
            DesignConstructionOperandRole::ExtrudeFaces {
                encoding: DesignExtrudeFaceEncoding::Faces,
                usage: DesignExtrudeFaceRole::Start,
            },
            Some(DesignGroupSelection {
                entity: DesignGroupEntity::Face,
                state_id: 3,
                member_slots: vec![Some(historical_face_slot)],
                member_evidence: Vec::new(),
                slots: vec![historical_face_slot],
                inferred: false,
            }),
        );
        let g4 = make_group(
            40,
            0,
            400,
            401,
            DesignConstructionOperandRole::Other(DesignOperandRole::PROFILE),
            None,
        );

        let mut f_op = face_operand(303, historical_face_slot);
        let mut f_json = cadmpeg_core::serde_erase::json::to_value(&f_op).unwrap();
        f_json["id"] = cadmpeg_core::json!(format!("{STREAM}:face#303"));
        f_json["scope_record_index"] = cadmpeg_core::json!(30);
        f_op = cadmpeg_core::serde_erase::json::from_value(f_json).unwrap();

        let scope_histories = crate::test_support::history::settled_histories([
            (e1.id.clone(), history_id.clone()),
            (e2.id.clone(), history_id.clone()),
            (e3.id.clone(), history_id.clone()),
            (e4.id.clone(), history_id.clone()),
        ]);
        let history_owners = HashMap::from([(
            history_id.clone(),
            crate::design::components::HistoryPairOwner {
                peers: BTreeSet::new(),
                definition: Some(root_def),
                container_owner: None,
                root_component: None,
            },
        )]);

        let e1_id = crate::record_ids::neutral_feature_id(&e1);
        let e2_id = crate::record_ids::neutral_feature_id(&e2);
        let e3_id = crate::record_ids::neutral_feature_id(&e3);

        let asm_history = cadmpeg_f3d_native::history_records::AsmHistory::new(
            history_id.clone(),
            0,
            None,
            !with_states,
            Vec::new(),
        );
        let mut records = super::super::records::Records {
            design_parameter_scopes: vec![e1, e2, e3, e4],
            design_feature_timelines: vec![timeline(STREAM, 0, &[10, 20, 30, 40])],
            design_construction_operand_groups: vec![g1, g2, g3_profile, g3_start, g4],
            design_face_operands: vec![f_op],
            histories: vec![asm_history],
            ..Default::default()
        };
        records.stored_histories = with_states;

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = DecodePolicy::default();
        let demand = if with_states {
            DecodeDemand::everything()
        } else {
            DecodeDemand::everything().without(Product::StoredStates)
        };
        let (ctx, root_view) = cadmpeg_core::decode::DecodeContext::from_root_bytes_at(
            &f3d_bytes, &arena, &policy, demand,
        )
        .unwrap();
        let scan = crate::container::scan(&ctx, root_view).unwrap();
        let fidelity =
            cadmpeg_ir::SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(b""));
        let walk = crate::design_v11::Walk {
            histories: crate::design_v11::states::HistorySource::Member(&scan),
            scope_histories: &scope_histories,
            history_owners: &history_owners,
            fidelity: &fidelity,
        };
        let namespace = ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(
                &ctx,
                "design_feature_timelines",
                &records.design_feature_timelines,
            )
            .unwrap();
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(
            &ctx,
            namespace,
            &records.design_parameter_scopes,
        )
        .unwrap();
        namespace
            .set_arena(
                &ctx,
                "design_construction_operand_groups",
                &records.design_construction_operand_groups,
            )
            .unwrap();
        namespace
            .set_arena(&ctx, "design_face_operands", &records.design_face_operands)
            .unwrap();
        namespace
            .set_arena(
                &ctx,
                crate::design_v11::records::HISTORIES,
                &records.histories,
            )
            .unwrap();

        let mut losses = Vec::new();
        super::super::project(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            DecodeDepth::Design,
            &HashMap::new(),
            super::super::Reads {
                document: None,
                walk: Some(&walk),
                retain_member_scopes: false,
                member_scope_histories: None,
                ..Default::default()
            },
            &mut losses,
        )
        .unwrap();
        ir.finalize();
        let validation = validate_neutral_for_decode(&ctx, &ir).unwrap();
        (ir, losses, validation, e1_id, e2_id, e3_id)
    };

    let (ir_with, losses_with, val_with, e1_id, e2_id, e3_id) = run(scale.history_smbh(), true);
    for earlier in [&e1_id, &e2_id] {
        assert!(ir_with.design.features.iter().any(|f| &f.id == earlier));
    }
    let errors_with: Vec<_> = val_with
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(errors_with.is_empty(), "{errors_with:#?}");
    assert!(
        !losses_with
            .iter()
            .any(|l| l.code == crate::loss::F3dLossCode::HistoricalFaceSlotIdentityAssumed.kind()),
        "{losses_with:#?}"
    );
    let f3 = ir_with
        .design
        .features
        .iter()
        .find(|f| f.id == e3_id)
        .unwrap();
    let FeatureOperation::Extrude(ext3) = &f3.definition.operation else {
        panic!("expected extrude 3");
    };
    let Some(cadmpeg_ir::design::ops::swept::ExtrudeOrigin::Faces { faces, .. }) = &ext3.origin
    else {
        panic!("expected face origin: {:?}", ext3.origin);
    };
    assert_eq!(
        faces.at,
        Anchor::Pinned(cadmpeg_ir::design::refs::Position::After(
            cadmpeg_ir::design::refs::Member::Feature(e1_id.clone())
        ))
    );
    let Picks::Named(members) = &faces.picks else {
        panic!("expected named picks");
    };
    let pick = &members.as_slice()[0];
    let Some([EntityRef::Face(resolved_face)]) = pick.resolved.as_deref() else {
        panic!(
            "expected resolved historical face, got: {:?}",
            pick.resolved
        );
    };
    assert!(
        !ir_with
            .geometry
            .faces
            .iter()
            .any(|f| &f.id == resolved_face),
        "historical face must come from anchor state rather than final geometry"
    );
    assert!(ir_with.design.evaluations.iter().any(|ev| {
        ev.of
            == cadmpeg_ir::design::refs::Evaluated::State(
                cadmpeg_ir::design::refs::Position::After(
                    cadmpeg_ir::design::refs::Member::Feature(e1_id.clone()),
                ),
            )
    }));

    let (ir_without, _losses_without, val_without, e1_id, e2_id, e3_id) =
        run(scale.snapshot_smbh(), false);
    let errors_without: Vec<_> = val_without
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .collect();
    assert!(errors_without.is_empty(), "{errors_without:#?}");
    assert!(ir_without.design.evaluations.is_empty());
    for earlier in [&e1_id, &e2_id] {
        let feat = ir_without
            .design
            .features
            .iter()
            .find(|f| f.id == *earlier)
            .unwrap();
        let FeatureOperation::Extrude(op) = &feat.definition.operation else {
            panic!("expected earlier extrude recipe preserved");
        };
        assert!(matches!(op.profile.picks, Picks::Named(_)));
    }
    let f3_without = ir_without
        .design
        .features
        .iter()
        .find(|f| f.id == e3_id)
        .unwrap();
    let FeatureOperation::Extrude(ext3_without) = &f3_without.definition.operation else {
        panic!("expected extrude 3");
    };
    let Some(cadmpeg_ir::design::ops::swept::ExtrudeOrigin::Faces { faces, .. }) =
        &ext3_without.origin
    else {
        panic!("expected face origin");
    };
    assert_eq!(
        faces.at,
        Anchor::Pinned(cadmpeg_ir::design::refs::Position::After(
            cadmpeg_ir::design::refs::Member::Feature(e1_id)
        ))
    );
    let Picks::Named(members) = &faces.picks else {
        panic!("expected named picks");
    };
    let pick_without = &members.as_slice()[0];
    assert!(pick_without.resolved.is_none());
    assert_eq!(pick_without.target, PickTarget::Native { within: None });
    assert!(pick_without.native.is_some());
    assert!(pick_without.witness.is_some());
}
