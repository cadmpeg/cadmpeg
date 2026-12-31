// SPDX-License-Identifier: Apache-2.0
//! Pinned tool-body name settlement, multi-child sheet-metal partial names,
//! and `GenerativeTool` pattern-copy resolution.

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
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
    part.design.scopes[0].roots = part
        .design
        .containers
        .iter()
        .map(|container| container.id().clone())
        .collect();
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
        let expected = TopoName::between(
            [
                generated(NameKind::Face, &pad, Some(GenerationRole::Start), None),
                generated(NameKind::Face, &pad, Some(GenerationRole::End), None),
            ]
            .into_iter()
            .collect(),
            BTreeSet::new(),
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

#[test]
fn sheet_wall_and_cutout_empty_key_sketch_nodes_and_merges() {
    const WALL: u8 = 60;
    const CUTOUT: u8 = 61;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(WALL, "CATSmd_Wall"),
        NamedEntity::new(CUTOUT, "CATSmCutOut"),
    ]);
    let stream = named_part(&[PAD, WALL, CUTOUT, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let wall = id(WALL);
    let cutout = id(CUTOUT);
    let pad = id(PAD);
    let mut st = stated();
    st.features.insert(u32::from(WALL), wall.clone());
    st.features.insert(u32::from(CUTOUT), cutout.clone());
    let line_id = SketchEntityId::mint("catia:outer:sketch-entity#10".to_owned()).expect("line id");
    let sketch_id = SketchId::mint("catia:outer:sketch#8".to_owned()).expect("sketch id");
    let known = Cell::Element(Some(Element {
        sketch: u32::from(SKETCH),
        entity: u32::from(LINE),
        pick: SketchPick {
            sketch: sketch_id,
            target: PickTarget::SketchEntity(line_id.clone()),
        },
    }));
    let unknown = Cell::Element(None);
    let face_cell = |key: &str, assumed: bool| {
        Cell::Entity(Entity {
            name: generated(NameKind::Face, &pad, numbered_role(key), None),
            origin: generated(NameKind::Face, &pad, numbered_role(key), None),
            kind: Some(NameKind::Face),
            partial: false,
            assumed,
            nodes: 1,
            depth: 1,
        })
    };
    let f1 = face_cell("1", false);
    let f2 = face_cell("2", false);
    let f_assumed = face_cell("3", true);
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
        let wall_rec = named_records.record(graph, u32::from(WALL)).expect("wall");
        let cutout_rec = named_records
            .record(graph, u32::from(CUTOUT))
            .expect("cutout");
        let mut room = MAX_LABEL_NAME_NODES;
        // CATSmd_Wall empty key with one known element is exact.
        let wall_known = names
            .face(
                &Making {
                    record: wall_rec,
                    feature: &wall,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&known],
                &mut room,
            )
            .expect("wall known");
        assert!(matches!(
            wall_known,
            Cell::Entity(e)
                if !e.assumed
                    && !e.partial
                    && e.name == generated(
                        NameKind::Face,
                        &wall,
                        None,
                        Some(Generator::SketchEntity(line_id.clone()))
                    )
        ));
        // CATSmd_Wall empty key with one unknown element is partial, not assumed.
        let wall_unknown = names
            .face(
                &Making {
                    record: wall_rec,
                    feature: &wall,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&unknown],
                &mut room,
            )
            .expect("wall unknown");
        assert!(matches!(wall_unknown, Cell::Entity(e) if !e.assumed && e.partial));
        // Negative: CATSmd_Wall empty key with (face, element) stays assumed.
        let wall_mixed = names
            .face(
                &Making {
                    record: wall_rec,
                    feature: &wall,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&f1, &known],
                &mut room,
            )
            .expect("wall mixed");
        assert!(matches!(wall_mixed, Cell::Entity(e) if e.assumed));
        // Negative: CATSmd_Wall empty key with two elements stays assumed.
        let wall_two = names
            .face(
                &Making {
                    record: wall_rec,
                    feature: &wall,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&known, &unknown],
                &mut room,
            )
            .expect("wall two");
        assert!(matches!(wall_two, Cell::Entity(e) if e.assumed));
        // CATSmCutOut empty key with one known element is exact.
        let cut_known = names
            .face(
                &Making {
                    record: cutout_rec,
                    feature: &cutout,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&known],
                &mut room,
            )
            .expect("cutout known");
        assert!(matches!(cut_known, Cell::Entity(e) if !e.assumed && !e.partial));
        // CATSmCutOut empty key with (unassumed face, known element) is partial, not assumed.
        let cut_face = names
            .face(
                &Making {
                    record: cutout_rec,
                    feature: &cutout,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&f1, &known],
                &mut room,
            )
            .expect("cutout face+element");
        assert!(matches!(
            cut_face,
            Cell::Entity(e)
                if !e.assumed
                    && e.partial
                    && e.name == generated(
                        NameKind::Face,
                        &cutout,
                        None,
                        Some(Generator::SketchEntity(line_id.clone()))
                    )
        ));
        // Negative: CATSmCutOut empty key with (assumed face, known element) stays assumed.
        let cut_bad = names
            .face(
                &Making {
                    record: cutout_rec,
                    feature: &cutout,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&f_assumed, &known],
                &mut room,
            )
            .expect("cutout assumed face");
        assert!(matches!(cut_bad, Cell::Entity(e) if e.assumed));
        // CATSmCutOut empty key with two faces merges cleanly.
        assert!(merges("CATSmCutOut"));
        let cut_merge = names
            .face(
                &Making {
                    record: cutout_rec,
                    feature: &cutout,
                    key: "",
                    kind: NameKind::Face,
                },
                &[&f1, &f2],
                &mut room,
            )
            .expect("cutout merge");
        assert!(matches!(
            cut_merge,
            Cell::Entity(e)
                if !e.assumed
                    && !e.partial
                    && matches!(e.name, TopoName::Merged { feature: Some(ref f), .. } if f == &cutout)
        ));
    });
}

#[test]
fn rib_and_slot_key_zero_resolves_extended_profile_as_partial_side_face() {
    const RIB: u8 = 60;
    const RIB_NO_PROF: u8 = 61;
    const SLOT: u8 = 62;
    const PROF_WRAP: u8 = 63;
    const PATH_SKETCH: u8 = 64;
    const HELIX: u8 = 65;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(RIB, "Rib").one("ExtendedProfile", PROF_WRAP),
        NamedEntity::new(RIB_NO_PROF, "Rib"),
        NamedEntity::new(SLOT, "Slot").one("ExtendedProfile", PROF_WRAP),
        NamedEntity::new(PROF_WRAP, "Profile").list("ProfileList", &[SKETCH]),
        NamedEntity::new(PATH_SKETCH, "PRTSketch").named("Sketch"),
        NamedEntity::new(HELIX, "GSMHelix"),
    ]);
    let stream = named_part(
        &[PAD, RIB, RIB_NO_PROF, SLOT, DRAFT, FILLET, PATTERN],
        records,
    );
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let rib = id(RIB);
    let rib_no_prof = id(RIB_NO_PROF);
    let slot = id(SLOT);
    let helix = id(HELIX);
    let mut st = stated();
    st.features.insert(u32::from(RIB), rib.clone());
    st.features
        .insert(u32::from(RIB_NO_PROF), rib_no_prof.clone());
    st.features.insert(u32::from(SLOT), slot.clone());
    st.features.insert(u32::from(HELIX), helix.clone());
    let prof_line = SketchEntityId::mint("catia:outer:sketch-entity#10".to_owned()).expect("prof");
    let path_line = SketchEntityId::mint("catia:outer:sketch-entity#99".to_owned()).expect("path");
    let prof_elem = Cell::Element(Some(Element {
        sketch: u32::from(SKETCH),
        entity: u32::from(LINE),
        pick: SketchPick {
            sketch: SketchId::mint("catia:outer:sketch#8".to_owned()).expect("sk"),
            target: PickTarget::SketchEntity(prof_line.clone()),
        },
    }));
    let same_sketch_elem = Cell::Element(Some(Element {
        sketch: u32::from(SKETCH),
        entity: 98,
        pick: SketchPick {
            sketch: SketchId::mint("catia:outer:sketch#8".to_owned()).expect("sk"),
            target: PickTarget::SketchEntity(path_line.clone()),
        },
    }));
    let path_elem = Cell::Element(Some(Element {
        sketch: u32::from(PATH_SKETCH),
        entity: 99,
        pick: SketchPick {
            sketch: SketchId::mint("catia:outer:sketch#64".to_owned()).expect("psk"),
            target: PickTarget::SketchEntity(path_line),
        },
    }));
    let path_edge = Cell::Entity(Entity {
        name: generated(NameKind::Edge, &helix, None, None),
        origin: generated(NameKind::Edge, &helix, None, None),
        kind: Some(NameKind::Edge),
        partial: false,
        assumed: false,
        nodes: 1,
        depth: 1,
    });
    let path_face = Cell::Entity(Entity {
        name: generated(NameKind::Face, &helix, None, None),
        origin: generated(NameKind::Face, &helix, None, None),
        kind: Some(NameKind::Face),
        partial: false,
        assumed: false,
        nodes: 1,
        depth: 1,
    });
    let assumed_edge = Cell::Entity(Entity {
        name: generated(NameKind::Edge, &helix, None, None),
        origin: generated(NameKind::Edge, &helix, None, None),
        kind: Some(NameKind::Edge),
        partial: false,
        assumed: true,
        nodes: 1,
        depth: 1,
    });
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
        let rib_rec = named_records.record(graph, u32::from(RIB)).expect("rib");
        let rib_np_rec = named_records
            .record(graph, u32::from(RIB_NO_PROF))
            .expect("rib no prof");
        let slot_rec = named_records.record(graph, u32::from(SLOT)).expect("slot");
        let rib_mk = Making {
            record: rib_rec,
            feature: &rib,
            key: "0",
            kind: NameKind::Face,
        };
        let slot_mk = Making {
            record: slot_rec,
            feature: &slot,
            key: "0",
            kind: NameKind::Face,
        };
        let mut room = MAX_LABEL_NAME_NODES;
        // Both (profile, path) and (path, profile) resolve cleanly to profile element (partial).
        for srcs in [
            [&prof_elem, &path_elem],
            [&path_elem, &prof_elem],
            [&prof_elem, &path_edge],
            [&path_edge, &prof_elem],
            [&path_face, &prof_elem],
        ] {
            let cell = names.face(&rib_mk, &srcs, &mut room).expect("rib side");
            assert!(matches!(
                cell,
                Cell::Entity(e)
                    if !e.assumed
                        && e.partial
                        && e.name == generated(
                            NameKind::Face,
                            &rib,
                            numbered_role("0"),
                            Some(Generator::SketchEntity(prof_line.clone()))
                        )
            ));
        }
        let slot_cell = names
            .face(&slot_mk, &[&prof_elem, &path_edge], &mut room)
            .expect("slot side");
        assert!(matches!(
            slot_cell,
            Cell::Entity(e)
                if !e.assumed
                    && e.partial
                    && e.name == generated(
                        NameKind::Face,
                        &slot,
                        numbered_role("0"),
                        Some(Generator::SketchEntity(prof_line))
                    )
        ));
        // Negative: two elements without ExtendedProfile fail closed.
        let no_prof_mk = Making {
            record: rib_np_rec,
            feature: &rib_no_prof,
            key: "0",
            kind: NameKind::Face,
        };
        assert!(names
            .swept_side(&no_prof_mk, &[&prof_elem, &path_elem], &mut room)
            .is_none());
        // Negative: two elements from the same sketch fail closed.
        assert!(names
            .swept_side(&rib_mk, &[&prof_elem, &same_sketch_elem], &mut room)
            .is_none());
        // Negative: assumed path entity fails closed.
        assert!(names
            .swept_side(&rib_mk, &[&prof_elem, &assumed_edge], &mut room)
            .is_none());
        // Negative: three sources without ExtendedProfile fail closed.
        assert!(names
            .swept_side(
                &no_prof_mk,
                &[&prof_elem, &path_elem, &path_edge],
                &mut room
            )
            .is_none());
    });
}

#[test]
fn keeps_report_member_inherits_single_entity_source_kind() {
    const HELIX: u8 = 60;
    const ASSEMBLE: u8 = 61;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(HELIX, "GSMHelix"),
        NamedEntity::new(ASSEMBLE, "GSMAssemble"),
    ]);
    let stream = named_part(&[PAD, HELIX, ASSEMBLE, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let helix = id(HELIX);
    let assemble = id(ASSEMBLE);
    let mut st = stated();
    st.features.insert(u32::from(HELIX), helix.clone());
    st.features.insert(u32::from(ASSEMBLE), assemble.clone());
    let rows = synthetic::report(
        12,
        &[
            result(1, HELIX, &[11], &[]),
            result(2, ASSEMBLE, &[12, 13], &[1]),
        ],
        &[
            member(11, 1, "", &[], &[]),
            member(12, 2, "", &[11], &[]),
            member(13, 2, "", &[11, 11], &[]),
        ],
    );
    let data = synthetic::segment(&rows);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &named_records,
            graph,
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            st,
        );
        names.member(12).expect("admitted");
        let cell = names
            .cells
            .get(&12)
            .and_then(Option::as_ref)
            .expect("assemble edge cell");
        assert!(matches!(
            cell.as_ref(),
            Cell::Entity(e)
                if !e.assumed
                    && !e.partial
                    && e.kind == Some(NameKind::Edge)
                    && e.name == TopoName::Modified {
                        feature: assemble.clone(),
                        from: Box::new(generated(NameKind::Edge, &helix, None, None)),
                    }
        ));
        // Negative: two sources do not inherit Edge kind (defaults to Face and fails closed).
        names.member(13).expect("admitted");
        assert!(names.cells.get(&13).and_then(Option::as_ref).is_none());
    });
}

#[test]
fn shell_keyed_multi_face_node_merges_source_faces() {
    const SHELL: u8 = 60;
    let mut records = part(side(FIRST), end(SECOND));
    records.push(NamedEntity::new(SHELL, "Shell"));
    let stream = named_part(&[PAD, SHELL, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let shell = id(SHELL);
    let pad = id(PAD);
    let mut st = stated();
    st.features.insert(u32::from(SHELL), shell.clone());
    let face_cell = |key: &str| {
        Cell::Entity(Entity {
            name: generated(NameKind::Face, &pad, numbered_role(key), None),
            origin: generated(NameKind::Face, &pad, numbered_role(key), None),
            kind: Some(NameKind::Face),
            partial: false,
            assumed: false,
            nodes: 1,
            depth: 1,
        })
    };
    let f1 = face_cell("1");
    let f2 = face_cell("2");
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
        let shell_rec = named_records
            .record(graph, u32::from(SHELL))
            .expect("shell");
        let mut room = MAX_LABEL_NAME_NODES;
        assert!(generates("Shell"));
        let cell = names
            .face(
                &Making {
                    record: shell_rec,
                    feature: &shell,
                    key: "1",
                    kind: NameKind::Face,
                },
                &[&f1, &f2],
                &mut room,
            )
            .expect("shell merged face");
        let expected_from: BTreeSet<TopoName> = [
            generated(NameKind::Face, &pad, numbered_role("1"), None),
            generated(NameKind::Face, &pad, numbered_role("2"), None),
        ]
        .into_iter()
        .collect();
        assert!(matches!(
            cell,
            Cell::Entity(e)
                if !e.assumed
                    && !e.partial
                    && e.name == generated(
                        NameKind::Face,
                        &shell,
                        numbered_role("1"),
                        Some(Generator::Entity(Box::new(TopoName::Merged {
                            feature: None,
                            from: expected_from,
                        }))),
                    )
        ));
    });
}

#[test]
fn stamp_extruded_hole_punch_resolves_to_its_owning_stamp() {
    const STAMP: u8 = 60;
    const PUNCH: u8 = 61;
    const OTHER_PUNCH: u8 = 62;
    const LOOSE_STAMP: u8 = 63;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(STAMP, "CATSmd_Stamp").one("Stamp_Punch", PUNCH),
        NamedEntity::new(PUNCH, "CATSm_ExtrudedHolePunch").owned_by(STAMP),
        NamedEntity::new(LOOSE_STAMP, "CATSmd_Stamp"),
        NamedEntity::new(OTHER_PUNCH, "CATSm_ExtrudedHolePunch").owned_by(LOOSE_STAMP),
    ]);
    let stream = named_part(&[PAD, STAMP, LOOSE_STAMP, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let stamp = id(STAMP);
    let mut st = stated();
    st.features.insert(u32::from(STAMP), stamp.clone());
    st.features.insert(u32::from(LOOSE_STAMP), id(LOOSE_STAMP));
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
        let maker = names.maker(u32::from(PUNCH)).expect("stamp maker");
        assert_eq!(maker.entity.entity_id, u32::from(STAMP));
        // Negative: a punch whose owning stamp does not reference it via Stamp_Punch stays itself.
        let unlinked = names.maker(u32::from(OTHER_PUNCH)).expect("punch maker");
        assert_eq!(unlinked.entity.entity_id, u32::from(OTHER_PUNCH));
    });
}

#[test]
fn internal_pattern_mechanical_shape_feature_resolves_to_its_owning_pattern() {
    const CIRC: u8 = 60;
    const MSF: u8 = 61;
    const MSF_SOLID: u8 = 62;
    const OTHER_MSF: u8 = 63;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(CIRC, "CircPattern"),
        NamedEntity::new(MSF, "MechanicalShapeFeature")
            .named("InternalPattern")
            .owned_by(CIRC),
        NamedEntity::new(MSF_SOLID, "Solid").owned_by(MSF),
        NamedEntity::new(OTHER_MSF, "MechanicalShapeFeature")
            .named("Other")
            .owned_by(CIRC),
    ]);
    let stream = named_part(&[PAD, CIRC, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let circ = id(CIRC);
    let mut st = stated();
    st.features.insert(u32::from(CIRC), circ);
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
        assert_eq!(
            names
                .maker(u32::from(MSF))
                .expect("msf maker")
                .entity
                .entity_id,
            u32::from(CIRC)
        );
        // Solid owned by InternalPattern strips both wrappers to the owning pattern.
        assert_eq!(
            names
                .maker(u32::from(MSF_SOLID))
                .expect("solid maker")
                .entity
                .entity_id,
            u32::from(CIRC)
        );
        // Negative: another second name on MechanicalShapeFeature stays itself.
        assert_eq!(
            names
                .maker(u32::from(OTHER_MSF))
                .expect("other msf maker")
                .entity
                .entity_id,
            u32::from(OTHER_MSF)
        );
    });
}

#[test]
fn name_depth_cap_admits_deep_chains_above_32() {
    let nested = |depth: usize| format!("2{}{}", "(E".repeat(depth), ")".repeat(depth));
    assert!(parse(&nested(35)).is_some());
    assert!(parse(&nested(MAX_NAME_DEPTH)).is_some());
    assert_eq!(parse(&nested(MAX_NAME_DEPTH + 1)), None);
}

#[test]
fn shell_and_thick_surface_numbered_key_with_multiple_faces_merges_generator() {
    const SHELL: u8 = 60;
    const THICK: u8 = 61;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(SHELL, "Shell"),
        NamedEntity::new(THICK, "ThickSurface"),
    ]);
    let stream = named_part(&[PAD, SHELL, THICK, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let shell = id(SHELL);
    let thick = id(THICK);
    let pad = id(PAD);
    let mut st = stated();
    st.features.insert(u32::from(SHELL), shell.clone());
    st.features.insert(u32::from(THICK), thick.clone());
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
        let face_a = Rc::new(
            made(
                generated(NameKind::Face, &pad, Some(GenerationRole::Start), None),
                &mut 100,
            )
            .expect("face a"),
        );
        let face_b = Rc::new(
            made(
                generated(NameKind::Face, &pad, Some(GenerationRole::End), None),
                &mut 100,
            )
            .expect("face b"),
        );
        let expected_from: BTreeSet<TopoName> = [
            generated(NameKind::Face, &pad, Some(GenerationRole::Start), None),
            generated(NameKind::Face, &pad, Some(GenerationRole::End), None),
        ]
        .into_iter()
        .collect();
        for (entity_id, feature) in [(SHELL, &shell), (THICK, &thick)] {
            let mut room = 100;
            let cell = names
                .cell(
                    u32::from(entity_id),
                    "1",
                    &[&face_a, &face_b],
                    &[None, None],
                    NameKind::Face,
                    &mut room,
                )
                .expect("merged shell offset face");
            let Cell::Entity(entity) = cell.as_ref() else {
                panic!("expected entity");
            };
            assert!(!entity.assumed);
            assert!(!entity.partial);
            assert_eq!(
                entity.name,
                generated(
                    NameKind::Face,
                    feature,
                    Some(numbered_role("1").expect("key:1")),
                    Some(Generator::Entity(Box::new(TopoName::Merged {
                        feature: None,
                        from: expected_from.clone(),
                    }))),
                )
            );
        }
        // Negative: mixing a face with a sketch element falls back to partly (assumed).
        let elem = Rc::new(Cell::Element(None));
        let mut room = 100;
        let mixed = names
            .cell(
                u32::from(SHELL),
                "1",
                &[&face_a, &elem],
                &[None, None],
                NameKind::Face,
                &mut room,
            )
            .expect("mixed falls back to partly");
        let Cell::Entity(mixed_entity) = mixed.as_ref() else {
            panic!("expected entity");
        };
        assert!(mixed_entity.assumed);
    });
}

#[test]
fn nested_rect_pattern_four_part_keys_resolve_outer_and_inner_instances() {
    const INNER: u8 = 60;
    const OUTER: u8 = 61;
    const OTHER_INNER: u8 = 62;
    const TWO_SEED_OUTER: u8 = 63;
    const SHIFTED_INNER: u8 = 64;
    const SHIFTED_OUTER: u8 = 65;
    const LINE: u8 = 66;
    const CIRC_INNER: u8 = 67;
    const CIRC_SEED_OUTER: u8 = 68;
    const TWO: u8 = 69;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(LINE, "GSMLine"),
        NamedEntity::new(TWO, "Integer").stores(Stored::Integer(2)),
        NamedEntity::new(INNER, "RectPattern").one("Line1", LINE),
        NamedEntity::new(OUTER, "RectPattern")
            .one("Line1", LINE)
            .one("Item", INNER),
        NamedEntity::new(OTHER_INNER, "RectPattern").one("Line1", LINE),
        NamedEntity::new(TWO_SEED_OUTER, "RectPattern")
            .one("Line1", LINE)
            .list("ListSpec", &[INNER, OTHER_INNER]),
        NamedEntity::new(SHIFTED_INNER, "RectPattern")
            .one("Line1", LINE)
            .one("i", TWO),
        NamedEntity::new(SHIFTED_OUTER, "RectPattern")
            .one("Line1", LINE)
            .one("Item", SHIFTED_INNER),
        NamedEntity::new(CIRC_INNER, "CircPattern").one("Direction", LINE),
        NamedEntity::new(CIRC_SEED_OUTER, "RectPattern")
            .one("Line1", LINE)
            .one("Item", CIRC_INNER),
    ]);
    let stream = named_part(
        &[
            PAD,
            INNER,
            OUTER,
            OTHER_INNER,
            TWO_SEED_OUTER,
            SHIFTED_INNER,
            SHIFTED_OUTER,
            CIRC_INNER,
            CIRC_SEED_OUTER,
            DRAFT,
            FILLET,
            PATTERN,
        ],
        records,
    );
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let pad = id(PAD);
    let inner = id(INNER);
    let outer = id(OUTER);
    let mut st = stated();
    for entity in [
        INNER,
        OUTER,
        OTHER_INNER,
        TWO_SEED_OUTER,
        SHIFTED_INNER,
        SHIFTED_OUTER,
        CIRC_INNER,
        CIRC_SEED_OUTER,
    ] {
        st.features.insert(u32::from(entity), id(entity));
    }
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
        let base_face_name = generated(NameKind::Face, &pad, Some(GenerationRole::Side), None);
        let base_face = Rc::new(made(base_face_name.clone(), &mut 100).expect("base face"));
        // Inner (0, 0) wraps only the outer instance.
        let mut room = 100;
        let seed_copy = names
            .cell(
                u32::from(OUTER),
                "1-0-0-0",
                &[&base_face],
                &[None],
                NameKind::Face,
                &mut room,
            )
            .expect("1-0-0-0 resolves");
        let Cell::Entity(seed_entity) = seed_copy.as_ref() else {
            panic!("expected entity");
        };
        assert!(!seed_entity.assumed);
        assert_eq!(
            seed_entity.name,
            TopoName::Instance {
                feature: outer.clone(),
                instance: InstanceIndex(vec![1]),
                of: Box::new(base_face_name.clone()),
            }
        );
        // Inner (1, 0) nests outer Instance around inner Instance.
        let mut room = 100;
        let nested_copy = names
            .cell(
                u32::from(OUTER),
                "1-0-1-0",
                &[&base_face],
                &[None],
                NameKind::Face,
                &mut room,
            )
            .expect("1-0-1-0 resolves");
        let Cell::Entity(nested_entity) = nested_copy.as_ref() else {
            panic!("expected entity");
        };
        assert!(!nested_entity.assumed);
        assert_eq!(
            nested_entity.name,
            TopoName::Instance {
                feature: outer.clone(),
                instance: InstanceIndex(vec![1]),
                of: Box::new(TopoName::Instance {
                    feature: inner.clone(),
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(base_face_name.clone()),
                }),
            }
        );
        // Edge selection uses the same nested instance rule.
        let base_edge_name = generated(NameKind::Edge, &pad, None, None);
        let base_edge = Rc::new(made(base_edge_name.clone(), &mut 100).expect("base edge"));
        let mut room = 100;
        let edge_copy = names
            .cell(
                u32::from(OUTER),
                "1-0-1-0",
                &[&base_edge],
                &[None],
                NameKind::Edge,
                &mut room,
            )
            .expect("edge 1-0-1-0 resolves");
        let Cell::Entity(edge_entity) = edge_copy.as_ref() else {
            panic!("expected entity");
        };
        assert_eq!(
            edge_entity.name,
            TopoName::Instance {
                feature: outer,
                instance: InstanceIndex(vec![1]),
                of: Box::new(TopoName::Instance {
                    feature: inner,
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(base_edge_name),
                }),
            }
        );
        // Negatives: 3-part key, multiple seeds, non-RectPattern seed, non-first inner origin.
        for (entity_id, key) in [
            (OUTER, "1-0-1"),
            (OUTER, "1-0-0-1"),
            (TWO_SEED_OUTER, "1-0-1-0"),
            (CIRC_SEED_OUTER, "1-0-1-0"),
            (SHIFTED_OUTER, "1-0-0-0"),
        ] {
            assert!(
                names
                    .cell(
                        u32::from(entity_id),
                        key,
                        &[&base_face],
                        &[None],
                        NameKind::Face,
                        &mut 100,
                    )
                    .is_none(),
                "expected rejection for entity {entity_id} key {key}"
            );
        }
    });
}

#[test]
fn keyed_sketch_node_resolves_projected_element_by_report_name_and_rejects_collisions() {
    for collide in [false, true] {
        let mut records = vec![
            NamedEntity::new(PAD, "Pad").one("Profile", 9),
            NamedEntity::new(9, "Profile").list("ProfileList", &[SKETCH]),
            NamedEntity::new(SKETCH, "PRTSketch")
                .named("Sketch")
                .owned_by(9)
                .roster("_FtrList", if collide { &[6, 70, 74] } else { &[6, 70] }),
            NamedEntity::new(6, "SolveManager"),
            NamedEntity::new(71, "R7Imported3DGeometry")
                .property("DataType", Property::Integer(2))
                .property("ReportName", Property::Integers(vec![9, 3]))
                .property(
                    "DataBloc",
                    Property::Reals(vec![0.0, 0.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
                ),
            NamedEntity::new(70, "R7ProjectedGeometrySet")
                .one("ImportedGeometry", 73)
                .roster("_FtrList", &[71]),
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
            label(FIRST, "2(E,0(E,3))", &[PAD_SOLID, SKETCH]),
            end(SECOND),
            NamedEntity::new(PATTERN, "RectPattern").one("Line1", 4),
            NamedEntity::new(PAD_SOLID, "Solid").owned_by(PAD),
            NamedEntity::new(DRAFT_SOLID, "Solid").owned_by(DRAFT),
            NamedEntity::new(FILLET_SOLID, "Solid").owned_by(FILLET),
            NamedEntity::new(BODY_SOLID, "Solid").owned_by(3),
        ];
        if collide {
            records.push(
                NamedEntity::new(74, "2DLine")
                    .property("ReportName", Property::Integers(vec![1, 3]))
                    .property(
                        "DataBloc",
                        Property::Reals(vec![0.0, 2.0, 1.0, 0.0, 0.0, 5.0, 1.0]),
                    ),
            );
        }
        let result = decoded(records, None);
        assert_eq!(design_findings(&result), Vec::<String>::new());
        let ir = result.ir();
        let expected_gen = if collide {
            None
        } else {
            assert_eq!(ir.design.sketch_entities.len(), 1);
            Some(Generator::SketchEntity(
                ir.design.sketch_entities[0].id.clone(),
            ))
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
        assert_eq!(picked(ir).1, edge_of(side, end));
        assert_eq!(
            has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""),
            collide
        );
    }
}

#[test]
fn gsm_spiral_node_generates_assumed_edge_from_sketch_element() {
    const SPIRAL: u8 = 70;
    const LINE: u8 = 71;
    const SKETCH_ELEM: u8 = 72;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(SPIRAL, "GSMSpiral"),
        NamedEntity::new(LINE, "GSMLine"),
        NamedEntity::new(SKETCH_ELEM, "2DLine").property("ReportName", Property::Integers(vec![1])),
    ]);
    let stream = named_part(&[PAD, SPIRAL, LINE, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let spiral = id(SPIRAL);
    let mut st = stated();
    st.features.insert(u32::from(SPIRAL), spiral.clone());
    st.features.insert(u32::from(LINE), id(LINE));
    let sketch_id = SketchId::mint("catia:outer:sketch#8".to_owned()).expect("sketch id");
    let line_id = SketchEntityId::mint("catia:outer:sketch-entity#72".to_owned()).expect("line id");
    let elem = Rc::new(Cell::Element(Some(Element {
        sketch: u32::from(SKETCH),
        entity: u32::from(SKETCH_ELEM),
        pick: SketchPick {
            sketch: sketch_id,
            target: PickTarget::SketchEntity(line_id.clone()),
        },
    })));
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
        let mut room = 100;
        let cell = names
            .cell(
                u32::from(SPIRAL),
                "",
                &[&elem],
                &[Some(u32::from(SKETCH_ELEM))],
                NameKind::Edge,
                &mut room,
            )
            .expect("GSMSpiral with sketch element resolves");
        let Cell::Entity(entity) = cell.as_ref() else {
            panic!("expected entity");
        };
        assert!(entity.assumed);
        assert_eq!(entity.kind, Some(NameKind::Edge));
        assert_eq!(
            entity.name,
            generated(
                NameKind::Edge,
                &spiral,
                None,
                Some(Generator::SketchEntity(line_id)),
            )
        );
        // Negative: GSMLine (datum line) does not enter generates() for a sketch-element source.
        assert!(names
            .cell(
                u32::from(LINE),
                "",
                &[&elem],
                &[Some(u32::from(SKETCH_ELEM))],
                NameKind::Edge,
                &mut 100,
            )
            .is_none());
    });
}

#[test]
fn gsm_extrapol_with_multiple_source_faces_generates_assumed_partial_face() {
    const EXTRAPOL: u8 = 70;
    const LOFT: u8 = 71;
    const PLANE: u8 = 72;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(EXTRAPOL, "GSMExtrapol"),
        NamedEntity::new(LOFT, "GSMLoft"),
        NamedEntity::new(PLANE, "GSMPlane"),
    ]);
    let stream = named_part(
        &[PAD, EXTRAPOL, LOFT, PLANE, DRAFT, FILLET, PATTERN],
        records,
    );
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let extrapol = id(EXTRAPOL);
    let loft = id(LOFT);
    let mut st = stated();
    st.features.insert(u32::from(EXTRAPOL), extrapol.clone());
    st.features.insert(u32::from(LOFT), loft.clone());
    st.features.insert(u32::from(PLANE), id(PLANE));
    let face_a = Rc::new(Cell::Entity(Entity {
        name: generated(NameKind::Face, &loft, None, None),
        origin: generated(NameKind::Face, &loft, None, None),
        kind: Some(NameKind::Face),
        partial: true,
        assumed: true,
        nodes: 1,
        depth: 1,
    }));
    let face_b = Rc::new(Cell::Entity(Entity {
        name: generated(NameKind::Face, &loft, Some(GenerationRole::Side), None),
        origin: generated(NameKind::Face, &loft, Some(GenerationRole::Side), None),
        kind: Some(NameKind::Face),
        partial: true,
        assumed: true,
        nodes: 1,
        depth: 1,
    }));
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
        let mut room = 100;
        let cell = names
            .cell(
                u32::from(EXTRAPOL),
                "",
                &[&face_a, &face_b],
                &[Some(u32::from(LOFT)), Some(u32::from(LOFT))],
                NameKind::Face,
                &mut room,
            )
            .expect("GSMExtrapol with two source faces resolves");
        let Cell::Entity(entity) = cell.as_ref() else {
            panic!("expected entity");
        };
        assert!(entity.assumed);
        assert!(entity.partial);
        assert_eq!(entity.kind, Some(NameKind::Face));
        assert_eq!(
            entity.name,
            generated(NameKind::Face, &extrapol, None, None)
        );
        // Negative: GSMPlane does not generate faces from source faces.
        assert!(names
            .cell(
                u32::from(PLANE),
                "",
                &[&face_a, &face_b],
                &[Some(u32::from(LOFT)), Some(u32::from(LOFT))],
                NameKind::Face,
                &mut 100,
            )
            .is_none());
    });
}

#[test]
fn swept_side_resolves_unique_profile_with_multiple_paths_and_rejects_ambiguous_or_assumed() {
    const RIB: u8 = 70;
    const PROFILE: u8 = 71;
    const PROFILE_SKETCH: u8 = 72;
    const PATH_SKETCH: u8 = 73;
    const PROF_ELEM: u8 = 74;
    const PATH_A: u8 = 75;
    const PATH_B: u8 = 76;
    const RIB_UNPROFILED: u8 = 77;
    const PRIOR: u8 = 78;
    let make_elem = |sketch: u8, entity: u8| {
        let sketch_id = SketchId::mint(format!("catia:outer:sketch#{sketch}")).expect("sketch id");
        let entity_id =
            SketchEntityId::mint(format!("catia:outer:sketch-entity#{entity}")).expect("entity id");
        (
            entity_id.clone(),
            Rc::new(Cell::Element(Some(Element {
                sketch: u32::from(sketch),
                entity: u32::from(entity),
                pick: SketchPick {
                    sketch: sketch_id,
                    target: PickTarget::SketchEntity(entity_id),
                },
            }))),
        )
    };
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(RIB, "Rib").one("ExtendedProfile", PROFILE),
        NamedEntity::new(RIB_UNPROFILED, "Rib"),
        NamedEntity::new(PROFILE, "Profile").list("ProfileList", &[PROFILE_SKETCH]),
        NamedEntity::new(PROFILE_SKETCH, "PRTSketch"),
        NamedEntity::new(PATH_SKETCH, "PRTSketch"),
        NamedEntity::new(PRIOR, "Pad"),
    ]);
    let stream = named_part(
        &[PAD, RIB, RIB_UNPROFILED, PRIOR, DRAFT, FILLET, PATTERN],
        records,
    );
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let rib = id(RIB);
    let rib_unprofiled = id(RIB_UNPROFILED);
    let prior = id(PRIOR);
    let mut st = stated();
    st.features.insert(u32::from(RIB), rib.clone());
    st.features
        .insert(u32::from(RIB_UNPROFILED), rib_unprofiled.clone());
    st.features.insert(u32::from(PRIOR), prior.clone());
    let (prof_id, prof_elem) = make_elem(PROFILE_SKETCH, PROF_ELEM);
    let (_, path_a) = make_elem(PATH_SKETCH, PATH_A);
    let (_, path_b) = make_elem(PATH_SKETCH, PATH_B);
    let (_, prof_dup) = make_elem(PROFILE_SKETCH, 79);
    let face_ok = Rc::new(Cell::Entity(Entity {
        name: generated(NameKind::Face, &prior, None, None),
        origin: generated(NameKind::Face, &prior, None, None),
        kind: Some(NameKind::Face),
        partial: false,
        assumed: false,
        nodes: 1,
        depth: 1,
    }));
    let face_assumed = Rc::new(Cell::Entity(Entity {
        name: generated(NameKind::Face, &prior, None, None),
        origin: generated(NameKind::Face, &prior, None, None),
        kind: Some(NameKind::Face),
        partial: true,
        assumed: true,
        nodes: 1,
        depth: 1,
    }));
    let expected_role =
        CodecName::new(&cadmpeg_ir::codec_id!("catia"), "key:0").map(GenerationRole::Other);
    let expected_name = generated(
        NameKind::Face,
        &rib,
        expected_role,
        Some(Generator::SketchEntity(prof_id)),
    );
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
        // Positive: 3 sources (two path elements + one profile element).
        let cell = names
            .cell(
                u32::from(RIB),
                "0",
                &[&path_a, &prof_elem, &path_b],
                &[
                    Some(u32::from(PATH_A)),
                    Some(u32::from(PROF_ELEM)),
                    Some(u32::from(PATH_B)),
                ],
                NameKind::Face,
                &mut 100,
            )
            .expect("multi-path Rib resolves");
        let Cell::Entity(entity) = cell.as_ref() else {
            panic!("expected entity");
        };
        assert!(!entity.assumed);
        assert!(entity.partial);
        assert_eq!(entity.name, expected_name);
        // Positive: unassumed face + path element + unique profile element.
        let cell_with_face = names
            .cell(
                u32::from(RIB),
                "0",
                &[&face_ok, &prof_elem, &path_a],
                &[
                    Some(u32::from(PRIOR)),
                    Some(u32::from(PROF_ELEM)),
                    Some(u32::from(PATH_A)),
                ],
                NameKind::Face,
                &mut 100,
            )
            .expect("Rib with prior face and path resolves");
        let Cell::Entity(entity_face) = cell_with_face.as_ref() else {
            panic!("expected entity");
        };
        assert!(!entity_face.assumed);
        assert!(entity_face.partial);
        assert_eq!(entity_face.name, expected_name);
        // Negative: 3 sources without Profile/ExtendedProfile fall back to partly (assumed).
        let fallback_unprofiled = names
            .cell(
                u32::from(RIB_UNPROFILED),
                "0",
                &[&path_a, &prof_elem, &path_b],
                &[
                    Some(u32::from(PATH_A)),
                    Some(u32::from(PROF_ELEM)),
                    Some(u32::from(PATH_B)),
                ],
                NameKind::Face,
                &mut 100,
            )
            .expect("unprofiled fallback");
        assert!(matches!(
            fallback_unprofiled.as_ref(),
            Cell::Entity(Entity { assumed: true, .. })
        ));
        // Negative: two elements from the profile sketch fall back to partly (assumed).
        let fallback_dup = names
            .cell(
                u32::from(RIB),
                "0",
                &[&prof_elem, &prof_dup, &path_a],
                &[
                    Some(u32::from(PROF_ELEM)),
                    Some(79),
                    Some(u32::from(PATH_A)),
                ],
                NameKind::Face,
                &mut 100,
            )
            .expect("duplicate profile fallback");
        assert!(matches!(
            fallback_dup.as_ref(),
            Cell::Entity(Entity { assumed: true, .. })
        ));
        // Negative: an assumed path face falls back to partly (assumed).
        let fallback_assumed = names
            .cell(
                u32::from(RIB),
                "0",
                &[&face_assumed, &prof_elem, &path_a],
                &[
                    Some(u32::from(PRIOR)),
                    Some(u32::from(PROF_ELEM)),
                    Some(u32::from(PATH_A)),
                ],
                NameKind::Face,
                &mut 100,
            )
            .expect("assumed path fallback");
        assert!(matches!(
            fallback_assumed.as_ref(),
            Cell::Entity(Entity { assumed: true, .. })
        ));
    });
}
