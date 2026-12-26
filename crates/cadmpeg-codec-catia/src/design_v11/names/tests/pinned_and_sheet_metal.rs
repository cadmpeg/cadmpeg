// SPDX-License-Identifier: Apache-2.0
//! Pinned tool-body name settlement, multi-child sheet-metal partial names,
//! and `GenerativeTool` pattern-copy resolution.

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::{BooleanOp, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, Picked};

use super::*;

#[test]
fn settled_names_follow_pinned_tool_bodies_without_leaking_unrelated_bodies() {
    let mut part = decoded(part(side(FIRST), end(SECOND)), None).ir().clone();
    part.geometry = tagged_tetrahedron().0.geometry;
    let pad = feature(&part, PAD);
    let draft = feature(&part, DRAFT);
    let fillet = feature(&part, FILLET);
    let main_id = ContainerId::mint("catia:design:container#main".to_owned()).expect("main id");
    let tool_id = ContainerId::mint("catia:design:container#tool".to_owned()).expect("tool id");
    let other_id = ContainerId::mint("catia:design:container#other".to_owned()).expect("other id");
    let combine_id =
        FeatureId::mint("catia:design:feature#combine".to_owned()).expect("combine id");
    let body_id = part.geometry.bodies[0].id.clone();
    let face_id = part.geometry.faces[0].id.clone();
    let target = crate::design_v11::selections::named(
        Anchor::Input,
        vec![Picked::new(PickTarget::ContainerResult(main_id.clone()))],
    )
    .expect("target selection");
    let tools = crate::design_v11::selections::named(
        Anchor::Pinned(Position::After(Member::Container(tool_id.clone()))),
        vec![Picked::new(PickTarget::ContainerResult(tool_id.clone()))],
    )
    .expect("tools selection");
    let combine = Feature {
        id: combine_id.clone(),
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::Combine(Box::new(Combine {
                target: Some(target),
                tools,
                op: Some(BooleanOp::Join),
                tools_after: Some(ToolDisposition::Absorbed),
                new_component: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    };
    part.design.features.push(combine);
    part.design.containers = vec![
        Container::Ordered {
            id: main_id,
            name: None,
            kind: OrderedKind::Body,
            members: vec![
                Member::Feature(pad.clone()),
                Member::Feature(combine_id.clone()),
            ],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        },
        Container::Ordered {
            id: tool_id,
            name: None,
            kind: OrderedKind::Body,
            members: vec![Member::Feature(draft.clone())],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        },
        Container::Ordered {
            id: other_id,
            name: None,
            kind: OrderedKind::Body,
            members: vec![Member::Feature(fillet.clone())],
            folders: Vec::new(),
            rollback: None,
            placement: None,
        },
    ];
    part.design.scopes[0].current = vec![CurrentState {
        at: Position::After(Member::Feature(combine_id)),
        bodies: vec![body_id],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    }];
    let table = |of: FeatureId| {
        NameTable::from(BTreeMap::from([(
            EntityRef::Face(face_id.clone()),
            NameEntry {
                name: Some(generated(NameKind::Face, &of, None, None)),
                native: None,
            },
        )]))
    };
    for (of, keeps) in [(pad, true), (draft, true), (fillet, false)] {
        part.design.names = table(of);
        let loss = with_service_context(|ctx| settle(ctx, &mut part)).expect("settled names");
        assert_eq!(loss.is_none(), keeps);
        assert_eq!(
            part.design
                .names
                .entries()
                .values()
                .next()
                .expect("one entry")
                .name
                .is_some(),
            keeps
        );
    }
}

#[test]
fn sheet_metal_nodes_with_multiple_children_are_assumed_partial_names() {
    const FLANGE: u8 = 62;
    const SHM_FLANGE: u8 = 63;
    let mut records = part(
        label(FIRST, "2(T,0(E(E,1)(E,2)))", &[SHM_FLANGE, PAD, PAD]),
        end(SECOND),
    );
    records.extend([
        NamedEntity::new(FLANGE, "PredefinedFlange").roster("_FtrList", &[SHM_FLANGE]),
        NamedEntity::new(SHM_FLANGE, "CATSHM_FeatForTopoStorage"),
    ]);
    let stream = named_part(&[PAD, FLANGE, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let flange = feature(ir, FLANGE);
    let side_face = generated(NameKind::Face, &flange, Some(GenerationRole::Side), None);
    let end_face = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    assert_eq!(picked(ir).1, edge_of(side_face, end_face));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));
    assert!(has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
}

#[test]
fn generative_tool_copy_solid_modifies_through_its_owning_pattern() {
    const MIRROR: u8 = 60;
    const GEN_TOOL: u8 = 61;
    const COPY_PAD: u8 = 62;
    const COPY_SOLID: u8 = 63;
    let mut records = part(label(FIRST, "2(E(E,1))", &[COPY_SOLID, PAD]), end(SECOND));
    records.extend([
        NamedEntity::new(MIRROR, "Mirror"),
        NamedEntity::new(GEN_TOOL, "GenerativeTool").owned_by(MIRROR),
        NamedEntity::new(COPY_PAD, "Pad").owned_by(GEN_TOOL),
        NamedEntity::new(COPY_SOLID, "Solid").owned_by(COPY_PAD),
    ]);
    let stream = named_part(&[PAD, MIRROR, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let pad_start = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::Start),
        None,
    );
    let pad_end = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    let modified_start = TopoName::Modified {
        feature: feature(ir, MIRROR),
        from: Box::new(pad_start),
    };
    assert_eq!(picked(ir).1, edge_of(modified_start, pad_end));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));
    assert!(!has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
}

#[test]
fn mirror_generative_tool_copy_names_keyed_faces_and_copy_sketch_elements() {
    const MIRROR: u8 = 60;
    const GEN_TOOL: u8 = 61;
    const COPY_PAD: u8 = 62;
    const COPY_SKETCH: u8 = 63;
    let mut records = part(
        label(FIRST, "2(E,0(E,3))", &[COPY_PAD, COPY_SKETCH]),
        label(SECOND, "2(E,2)", &[COPY_PAD]),
    );
    records.extend([
        NamedEntity::new(MIRROR, "Mirror").list("ListSpec", &[PAD]),
        NamedEntity::new(GEN_TOOL, "GenerativeTool").owned_by(MIRROR),
        NamedEntity::new(COPY_PAD, "Pad")
            .owned_by(GEN_TOOL)
            .copy_of(PAD),
        NamedEntity::new(COPY_SKETCH, "PRTSketch")
            .named("Sketch")
            .owned_by(COPY_PAD)
            .copy_of(SKETCH),
    ]);
    let stream = named_part(&[PAD, MIRROR, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let mirror = feature(ir, MIRROR);
    let line_id = ir.design.sketch_entities[0].id.clone();
    let seed_side = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::Side),
        Some(Generator::SketchEntity(line_id)),
    );
    let seed_end = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    let copy = |of: TopoName| TopoName::Instance {
        feature: mirror.clone(),
        instance: InstanceIndex(vec![1]),
        of: Box::new(of),
    };
    assert_eq!(picked(ir).1, edge_of(copy(seed_side), copy(seed_end)));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));
    assert!(!has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
}

#[test]
fn mirror_generative_tool_copy_without_matching_seed_stays_unstated() {
    const MIRROR: u8 = 60;
    const GEN_TOOL: u8 = 61;
    const COPY_PAD: u8 = 62;
    let mut records = part(label(FIRST, "2(E,2)", &[COPY_PAD]), end(SECOND));
    records.extend([
        NamedEntity::new(MIRROR, "Mirror").list("ListSpec", &[DRAFT]),
        NamedEntity::new(GEN_TOOL, "GenerativeTool").owned_by(MIRROR),
        NamedEntity::new(COPY_PAD, "Pad")
            .owned_by(GEN_TOOL)
            .copy_of(PAD),
    ]);
    let stream = named_part(&[PAD, MIRROR, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert!(has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));
}

#[test]
fn feature_selection_face_node_with_multiple_faces_merges_as_assumed_form() {
    const SEL: u8 = 60;
    let mut records = part(
        label(FIRST, "2(E(E,1)(E,2))", &[SEL, PAD, PAD]),
        end(SECOND),
    );
    records.push(NamedEntity::new(SEL, "FeatureRSUR"));
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let pad = feature(ir, PAD);
    let pad_start = generated(NameKind::Face, &pad, Some(GenerationRole::Start), None);
    let pad_end = generated(NameKind::Face, &pad, Some(GenerationRole::End), None);
    let merged = TopoName::Merged {
        feature: None,
        from: [pad_start, pad_end.clone()].into_iter().collect(),
    };
    assert_eq!(picked(ir).1, edge_of(merged, pad_end));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));
    assert!(has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
}
