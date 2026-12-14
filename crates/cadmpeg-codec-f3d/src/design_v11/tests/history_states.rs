// SPDX-License-Identifier: Apache-2.0

use super::*;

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
    let rolled = crate::ids::neutral_feature_id(&scopes[3]);
    let timelines = [
        timeline(STREAM, 0, &[10]),
        timeline(&second, 0, &[20, 30]),
        timeline(&third, 0, &[40]),
    ];
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        let namespace = ir.native.namespace_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(ctx, "design_feature_timelines", &timelines)
            .unwrap();
        namespace
            .set_arena(ctx, "design_parameter_scopes", &scopes)
            .unwrap();
        namespace
            .set_arena(
                ctx,
                crate::design_v11::records::HISTORIES,
                &[crate::history_records::AsmHistory::new(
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
            &mut ir,
            DecodeDepth::Design,
            &[],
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
    assert!(codes("", false, &[ordered("0", &["a"])]).is_empty());
    assert!(codes("", true, &[ordered("0", &[])]).is_empty());
}

#[test]
fn an_archive_reads_a_combine_of_its_root_scope_in_the_history_that_the_scope_binds() {
    use crate::loss::F3dLossCode;
    use crate::records::feature::combine::BooleanKind;
    use crate::records::feature::combine::{
        DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
        DesignCombineOperation, DesignCombineTools,
    };
    use crate::records::feature::scope::DesignScopePayloadMut;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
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
    let scope_histories = HashMap::from([(combine.id.clone(), root_history.id.clone())]);
    let history_owners = HashMap::new();
    let projected = |bound: bool| {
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
        let empty = HashMap::new();
        let walk = crate::design_v11::Walk {
            histories: crate::design_v11::states::HistorySource::Member(&scan),
            scope_histories: if bound { &scope_histories } else { &empty },
            history_owners: &history_owners,
            fidelity: &fidelity,
        };
        let namespace = ir.native.namespace_mut(cadmpeg_ir::codec_id!("f3d"));
        namespace
            .set_arena(
                &ctx,
                "design_feature_timelines",
                &[timeline(STREAM, 0, &[30])],
            )
            .unwrap();
        namespace
            .set_arena(
                &ctx,
                "design_parameter_scopes",
                std::slice::from_ref(&combine),
            )
            .unwrap();
        namespace
            .set_arena(
                &ctx,
                crate::design_v11::records::HISTORIES,
                &[root_history.clone(), member_history.clone()],
            )
            .unwrap();
        let mut losses = Vec::new();
        super::super::project(
            &ctx,
            &mut ir,
            DecodeDepth::Design,
            &[],
            &HashMap::new(),
            crate::design_v11::Reads {
                document: None,
                walk: Some(&walk),
                retain_member_scopes: false,
                member_scope_histories: None,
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
    assert_eq!(projected(true), (BooleanOp::Cut, true, false));
    assert_eq!(projected(false), (BooleanOp::Join, false, true));
}

#[test]
fn an_archive_member_places_an_unlisted_sketch_after_its_stated_item() {
    use crate::design::sketches::{Sketch, Sketches};
    use crate::records::sketch_placement::{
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
    let sketches = Sketches {
        planar: vec![Sketch {
            id: crate::ids::neutral_sketch_id(&placement),
            name: None,
            visible: None,
            frame: crate::design::test_support::sketch_frame(),
            profiles: Vec::new(),
            native_ref: Some(placement.id.clone()),
        }],
        ..Default::default()
    };
    let histories = HashMap::from([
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
        crate::ids::neutral_feature_id(&item),
        crate::ids::neutral_feature_id(&owner),
    ];
    let records = super::super::records::Records {
        design_parameter_scopes: vec![scope(STREAM, DesignFeatureKind::Extrude, 1), item, owner],
        design_feature_timelines: vec![timeline(STREAM, 0, &[1]), timeline(member, 0, &[10])],
        design_sketch_placements: vec![placement],
        ..Default::default()
    };
    let sources = super::super::Sources {
        body_tails: Ok(Vec::new()),
        records: &records,
        sketches: &sketches,
        parameters: &[],
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    let root = crate::tree::file_root_id();
    ir.model
        .product_definitions
        .push(ProductDefinition::root(root, ExternalDocument::default()));
    ir.model.product_definitions.push(file_definition(
        crate::ids::member_definition_id(None, "member.f3d")
            .unwrap()
            .as_str(),
    ));
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::project(
            ctx,
            &mut ir,
            cadmpeg_core::decode::DecodeDepth::Design,
            &[],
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
