// SPDX-License-Identifier: Apache-2.0
//! Pinned tool-body name settlement, multi-child sheet-metal partial names,
//! and `GenerativeTool` pattern-copy resolution.

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::BooleanOp;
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
    let combine = Feature::new(
        combine_id.clone(),
        FeatureDefinition::new(FeatureOperation::Combine(Box::new(Combine {
            target: Some(target),
            op: Some(BooleanOp::Join),
            tools_after: Some(ToolDisposition::Absorbed),
            ..Combine::new(tools)
        }))),
    );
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
        bodies: vec![body_id],
        ..CurrentState::new(
            Position::After(Member::Feature(combine_id)),
            EvaluationStatus::Current,
        )
    }];
    let table = |of: FeatureId| {
        NameTable::from(BTreeMap::from([(
            EntityRef::Face(face_id.clone()),
            NameEntry {
                name: Some(generated(NameKind::Face, &of, None, None)),
                ..NameEntry::new()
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

#[test]
fn sheet_metal_corner_and_chamfer_name_blended_and_partial_faces() {
    for (corner_class, corner_id) in [("CATSmCorner", 62_u8), ("CATSmChamfer", 63_u8)] {
        let shm = 64_u8;
        let mut records = part(
            label(FIRST, "2(E(E,1)(E,2))", &[shm, PAD, PAD]),
            end(SECOND),
        );
        records.extend([
            NamedEntity::new(corner_id, corner_class).roster("_FtrList", &[shm]),
            NamedEntity::new(shm, "CATSHM_FeatForTopoStorage"),
        ]);
        let stream = named_part(&[PAD, corner_id, DRAFT, FILLET, PATTERN], records);
        let result = decode(
            outer_container_catpart(&stream).0,
            &DecodeOptions::default(),
        );
        assert_eq!(design_findings(&result), Vec::<String>::new());
        let ir = result.ir();
        let pad = feature(ir, PAD);
        let corner = feature(ir, corner_id);
        let pad_start = generated(NameKind::Face, &pad, Some(GenerationRole::Start), None);
        let pad_end = generated(NameKind::Face, &pad, Some(GenerationRole::End), None);
        let mut between = vec![pad_start, pad_end.clone()];
        between.sort_unstable();
        let blend = TopoName::Blend {
            feature: corner.clone(),
            between,
            index: None,
        };
        assert_eq!(picked(ir).1, edge_of(blend, pad_end));
        assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));

        assert!(merges(corner_class));
        assert!(generates(corner_class));
        let native = CatiaNative::decode(&stream);
        let named_records = NamedRecords::new(&stream, &native);
        let graph = native.object_graphs[0].id.as_str();
        let mut st = stated();
        st.features.insert(u32::from(PAD), pad);
        st.features.insert(u32::from(corner_id), corner.clone());
        with_service_context(|ctx| {
            let reports = NamingReports::default();
            let names = Names::new(
                ctx,
                &named_records,
                graph,
                &reports,
                &BTreeMap::new(),
                &HashMap::new(),
                st,
            );
            let corner_rec = named_records
                .record(graph, u32::from(corner_id))
                .expect("rec");
            let made = Making {
                record: corner_rec,
                feature: &corner,
                key: "1",
                kind: NameKind::Face,
            };
            let mut room = MAX_LABEL_NAME_NODES;
            let partial = names
                .partly(&made, &[&Cell::Unnamed], &mut room)
                .expect("sheet-metal blend generates keyed faces");
            assert!(matches!(partial, Cell::Entity(entity) if entity.partial && entity.assumed));
        });
    }
}

#[test]
fn feature_fedge_selects_edge_kind_and_rejects_three_faces() {
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(60, "FeatureFEDGE"),
        NamedEntity::new(61, "FeatureFEDGE"),
        label(62, "2(E(E,1)(E,2))", &[60, PAD, PAD]),
        label(63, "2(E(E,1)(E,2)(E,0))", &[61, PAD, PAD, PAD]),
        label(64, "2(E(E,1))", &[60, PAD]),
    ]);
    let stream_with = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream_with);
    let named_records = NamedRecords::new(&stream_with, &native);
    let graph = native.object_graphs[0].id.as_str();
    let pad = id(PAD);
    let mut st = stated();
    st.features.insert(u32::from(PAD), pad.clone());
    with_service_context(|ctx| {
        let reports = NamingReports::default();
        let names = Names::new(
            ctx,
            &named_records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            st,
        );
        assert!(selects("FeatureFEDGE"));
        assert_eq!(names.own_kind(60), Some(NameKind::Edge));
        let mut room = MAX_LABEL_NAME_NODES;
        let two_faces = names
            .evaluated(
                named_records.record(graph, 62).expect("two-face"),
                NameKind::Edge,
                &mut room,
            )
            .expect("edge between two faces");
        let expected = between(
            [
                generated(NameKind::Face, &pad, Some(GenerationRole::Start), None),
                generated(NameKind::Face, &pad, Some(GenerationRole::End), None),
            ]
            .into_iter()
            .collect(),
        );
        assert!(matches!(
            two_faces.as_ref(),
            Cell::Entity(entity) if entity.assumed && entity.name == expected
        ));
        assert!(names
            .evaluated(
                named_records.record(graph, 63).expect("three-face"),
                NameKind::Edge,
                &mut room,
            )
            .is_none());
        let passthrough = names
            .evaluated(
                named_records.record(graph, 64).expect("one-face"),
                NameKind::Face,
                &mut room,
            )
            .expect("single-child passthrough");
        assert!(matches!(passthrough.as_ref(), Cell::Entity(entity) if !entity.assumed));
    });
}

#[test]
fn projected_set_node_resolves_unique_decoded_element_only_without_key() {
    for (count, label_text) in [(1_usize, "2(E,0(E))"), (1, "2(E,0(E,1))"), (2, "2(E,0(E))")] {
        let mut records = vec![
            NamedEntity::new(PAD, "Pad").one("Profile", 9),
            NamedEntity::new(9, "Profile").list("ProfileList", &[SKETCH]),
            NamedEntity::new(SKETCH, "PRTSketch")
                .named("Sketch")
                .owned_by(9)
                .roster("_FtrList", &[6, 70]),
            NamedEntity::new(6, "SolveManager"),
            NamedEntity::new(71, "R7Imported3DGeometry")
                .property("DataType", Property::Integer(2))
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
                ),
            NamedEntity::new(72, "R7Imported3DGeometry")
                .property("DataType", Property::Integer(2))
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 2.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
                ),
            NamedEntity::new(70, "R7ProjectedGeometrySet")
                .one("ImportedGeometry", 73)
                .roster("_FtrList", if count == 1 { &[71] } else { &[71, 72] }),
            NamedEntity::new(73, "GSMPlane"),
            NamedEntity::new(DRAFT, "Draft"),
            NamedEntity::new(FILLET, "EdgeFillet").list("RibbonList", &[27]),
            NamedEntity::new(27, "CstEdgeRibbon").list("ObjectList", &[EDGE]),
            NamedEntity::new(EDGE, "FeatureREDGE").one("Label", 31),
            NamedEntity::new(31, "BrpIRedge")
                .one("_LeftSupport", 32)
                .one("_RightSupport", 33),
            NamedEntity::new(32, "BrpRsur").one("_Support", FIRST),
            NamedEntity::new(33, "BrpRsur").one("_Support", SECOND),
            label(FIRST, label_text, &[PAD_SOLID, 70]),
            end(SECOND),
            NamedEntity::new(PATTERN, "RectPattern").one("Line1", 4),
            NamedEntity::new(PAD_SOLID, "Solid").owned_by(PAD),
            NamedEntity::new(DRAFT_SOLID, "Solid").owned_by(DRAFT),
            NamedEntity::new(FILLET_SOLID, "Solid").owned_by(FILLET),
            NamedEntity::new(BODY_SOLID, "Solid").owned_by(3),
        ];
        if count == 1 {
            records.retain(|e| e.entity_id != 72);
        }
        let result = decoded(records, None);
        assert_eq!(design_findings(&result), Vec::<String>::new());
        let ir = result.ir();
        let expected_gen = if count == 1 && label_text == "2(E,0(E))" {
            assert_eq!(ir.design.sketch_entities.len(), 1);
            Some(Generator::SketchEntity(
                ir.design.sketch_entities[0].id.clone(),
            ))
        } else {
            None
        };
        let side = generated(
            NameKind::Face,
            &feature(ir, PAD),
            Some(GenerationRole::Side),
            expected_gen,
        );
        let end = generated(
            NameKind::Face,
            &feature(ir, PAD),
            Some(GenerationRole::End),
            None,
        );
        if count == 1 && label_text == "2(E,0(E))" {
            assert_eq!(picked(ir).1, edge_of(side, end));
            assert!(!has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
        } else {
            assert!(has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
        }
    }
}
