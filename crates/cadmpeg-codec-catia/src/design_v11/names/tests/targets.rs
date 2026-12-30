// SPDX-License-Identifier: Apache-2.0
//! The current geometry of synthetic selections (`catia.md` §7.7).

use cadmpeg_ir::pmi::PmiTarget;

use super::*;

const ROOT: u8 = 40;
const WIRE: u8 = 50;
const PLANE: u8 = 51;

/// The selection `ROOT` of the face that `text` names.
fn face_selection(text: &str, of: &[u8]) -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(ROOT, "FeatureRSUR").one("Label", 41),
        NamedEntity::new(41, "BrpRsur").one("_Support", 42),
        label(42, text, of),
    ]
}

/// The targets of the selection `ROOT` on a tetrahedron. The pad makes the
/// faces with `keys`. The faces of each pair in `apart` do not meet.
fn targets_of(
    selection: Vec<NamedEntity>,
    keys: [&'static str; 4],
    apart: &[[usize; 2]],
) -> Vec<PmiTarget> {
    let members = keys
        .iter()
        .zip(0..)
        .map(|(key, at)| member(11 + at, 2, key, &[], &[0x21 + at]))
        .collect::<Vec<_>>();
    let results = [result(2, PAD_SOLID, &[11, 12, 13, 14], &[])];
    targets_in(selection, &synthetic::report(12, &results, &members), apart)
}

fn targets_in(selection: Vec<NamedEntity>, report: &[u8], apart: &[[usize; 2]]) -> Vec<PmiTarget> {
    let mut records = part(side(FIRST), end(SECOND));
    records.extend(selection);
    let stream = named_part(&[PAD, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let data = synthetic::segment(report);
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    let (mut ir, faces) = tagged_tetrahedron();
    let geometry = &mut ir.geometry;
    for pair in apart {
        let pair = pair.map(|at| &faces[at].0);
        let owners = geometry
            .loops
            .iter()
            .map(|it| (it.id.clone(), it.face.clone()));
        let owners = owners.collect::<BTreeMap<_, _>>();
        let common = geometry.edges.iter().find(|edge| {
            let mut beside = geometry.coedges.iter().filter(|it| it.edge == edge.id);
            beside.all(|it| pair.contains(&&owners[&it.owner_loop]))
        });
        let common = common.expect("an edge of the two faces").id.clone();
        geometry.coedges.retain(|it| it.edge != common);
        geometry.edges.retain(|it| it.id != common);
    }
    let mut features = stated();
    features.features.insert(u32::from(PLANE), id(PLANE));
    let selections = with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &records,
            native.object_graphs[0].id.as_str(),
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            features,
        );
        names.place(&ir.geometry);
        names
            .selections(&ir.geometry)
            .expect("the service profile admits the selections")
    });
    let key = record_key(native.object_graphs[0].byte_offset, ROOT.into());
    let targets = selections.targets.get(&key).cloned().unwrap_or_default();
    let faces = targets.iter().filter_map(|target| match target {
        PmiTarget::Face { face } => Some(face.clone()),
        _ => None,
    });
    let faces = faces.collect::<Vec<_>>();
    assert_eq!(
        selections.faces.get(&key),
        (!faces.is_empty()).then_some(&faces)
    );
    targets
}

fn faces(of: &[usize]) -> Vec<PmiTarget> {
    let faces = tagged_tetrahedron().1;
    let face = |at: &usize| PmiTarget::Face {
        face: faces[*at].0.clone(),
    };
    of.iter().map(face).collect()
}

#[test]
fn the_limits_of_a_face_label_select_its_piece_of_a_divided_face() {
    let limited = |limit: &str| {
        let mut selection = face_selection("2(E,2)", &[PAD_SOLID]);
        selection[1] = selection[1].clone().list("_Limits", &[43]);
        selection.push(label(43, limit, &[PAD_SOLID]));
        selection
    };
    let keys = ["2", "3", "4", "2"];
    let whole = face_selection("2(E,2)", &[PAD_SOLID]);
    assert_eq!(targets_of(whole, keys, &[[0, 3]]), faces(&[0, 3]));
    // Only the piece at face 0 meets the limit.
    let divided = &[[0, 3], [1, 3]];
    assert_eq!(targets_of(limited("2(E,3)"), keys, divided), faces(&[0]));
    // Both pieces meet the limit.
    assert_eq!(targets_of(limited("2(E,3)"), keys, &[[0, 3]]), []);
    // No piece meets the limit, or the limit has no current face.
    let clear = &[[0, 3], [1, 3], [0, 1]];
    assert_eq!(targets_of(limited("2(E,3)"), keys, clear), []);
    assert_eq!(targets_of(limited("2(E,9)"), keys, divided), []);
}

#[test]
fn an_edge_label_selects_the_one_chain_between_its_faces() {
    let edge = |label_record: NamedEntity| {
        vec![
            NamedEntity::new(ROOT, "BRepFtrWithContract").one("Label", 41),
            label_record.list("_Supports", &[42, 43]),
            NamedEntity::new(42, "BrpRsur").one("_Support", 44),
            NamedEntity::new(43, "BrpRsur").one("_Support", 45),
            label(44, "2(E,2)", &[PAD_SOLID]),
            label(45, "2(E,3)", &[PAD_SOLID]),
        ]
    };
    let label_record = NamedEntity::new(41, "BrpIRedge");
    let edges = |keys, apart: &[[usize; 2]]| {
        let targets = targets_of(edge(label_record.clone()), keys, apart);
        assert!(targets
            .iter()
            .all(|it| matches!(it, PmiTarget::Edge { .. })));
        targets.len()
    };
    assert_eq!(edges(["2", "3", "4", "5"], &[]), 1);
    // The two parts of a divided face continue the edge.
    assert_eq!(edges(["2", "3", "4", "2"], &[]), 2);
    // Opposite edges of the tetrahedron have no common vertex.
    assert_eq!(edges(["2", "3", "3", "2"], &[[0, 2], [1, 3]]), 0);
    assert_eq!(edges(["2", "3", "4", "5"], &[[0, 1]]), 0);
    assert_eq!(edges(["2", "4", "5", "6"], &[]), 0);
    let limited = edge(label_record.list("_BeginLimits", &[45]));
    assert_eq!(targets_of(limited, ["2", "3", "4", "5"], &[]), []);
}

#[test]
fn a_stored_name_finds_its_face_where_a_part_of_it_has_no_reading() {
    let report = |key| {
        synthetic::report(
            12,
            &[
                result(1, WIRE, &[11], &[]),
                result(2, PAD_SOLID, &[12], &[1]),
            ],
            &[
                member(11, 1, key, &[], &[]),
                member(12, 2, "", &[11], &[0x22]),
            ],
        )
    };
    let selection = || {
        let mut selection = face_selection("2(E(E,3))", &[PAD_SOLID, WIRE]);
        selection.push(NamedEntity::new(WIRE, "Skt2DWire"));
        selection
    };
    assert_eq!(targets_in(selection(), &report("3"), &[]), faces(&[1]));
    assert_eq!(targets_in(selection(), &report("4"), &[]), []);
}

#[test]
fn a_merged_name_is_the_set_of_the_names_of_its_faces() {
    let report = synthetic::report(
        12,
        &[
            result(1, PAD_SOLID, &[11, 12, 13], &[]),
            result(2, DRAFT_SOLID, &[14, 15], &[1]),
            result(3, FILLET_SOLID, &[14, 16], &[2]),
        ],
        &[
            member(11, 1, "1", &[], &[]),
            member(12, 1, "2", &[], &[]),
            member(13, 1, "3", &[], &[]),
            member(14, 2, "", &[12, 11], &[0x21]),
            member(15, 2, "", &[13], &[]),
            member(16, 3, "", &[14, 15], &[0x23]),
        ],
    );
    let of = |text, entities: &[u8]| targets_in(face_selection(text, entities), &report, &[]);
    let pad = [PAD_SOLID; 4];
    assert_eq!(of("2(S(E,1)(E,2))", &pad[..2]), faces(&[0]));
    // A merged face of a merged face has the faces of both.
    assert_eq!(of("2(S(E,3)(E,1)(E,2))", &pad[..3]), faces(&[2]));
    assert_eq!(of("2(S(S(E,1)(E,2))(E,3))", &pad[..3]), faces(&[2]));
    assert_eq!(of("2(S(E,1)(E,3))", &pad[..2]), []);
}

#[test]
fn a_face_label_of_a_plane_selects_the_plane_feature() {
    let select = |class| {
        let mut selection = face_selection("2(E)", &[PLANE]);
        selection.push(NamedEntity::new(PLANE, class));
        targets_of(selection, ["2", "3", "4", "5"], &[])
    };
    let plane = PmiTarget::Feature { feature: id(PLANE) };
    assert_eq!(select("GSMPlane"), [plane]);
    assert_eq!(select("GSMPoint"), []);
}

#[test]
fn rect_pattern_three_part_key_copies_owned_hole_wire_face() {
    const HOLE: u8 = 70;
    const OTHER_HOLE: u8 = 71;
    const WIRE_CHILD: u8 = 72;
    const OTHER_WIRE: u8 = 77;
    const LINE_DIR: u8 = 73;
    const PAT: u8 = 74;
    const PAT_AMBIG: u8 = 75;
    const PAT_PAD: u8 = 76;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(LINE_DIR, "GSMLine"),
        NamedEntity::new(HOLE, "Hole"),
        NamedEntity::new(OTHER_HOLE, "Hole"),
        NamedEntity::new(WIRE_CHILD, "Skt2DWire").owned_by(HOLE),
        NamedEntity::new(OTHER_WIRE, "Skt2DWire").owned_by(OTHER_HOLE),
        NamedEntity::new(PAT, "RectPattern")
            .one("Item", HOLE)
            .one("Line1", LINE_DIR),
        NamedEntity::new(PAT_AMBIG, "RectPattern")
            .list("ListSpec", &[HOLE, OTHER_HOLE])
            .one("Line1", LINE_DIR),
        NamedEntity::new(PAT_PAD, "RectPattern")
            .one("Item", PAD)
            .one("Line1", LINE_DIR),
    ]);
    let stream = named_part(
        &[
            PAD, HOLE, OTHER_HOLE, PAT, PAT_AMBIG, PAT_PAD, DRAFT, FILLET, PATTERN,
        ],
        records,
    );
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let mut st = stated();
    for entity in [HOLE, OTHER_HOLE, PAT, PAT_AMBIG, PAT_PAD] {
        st.features.insert(u32::from(entity), id(entity));
    }
    let hole = id(HOLE);
    let pat = id(PAT);
    let wire_cell = Rc::new(Cell::Element(None));
    let key_0 = CodecName::new(&cadmpeg_ir::codec_id!("catia"), "key:0").expect("key:0");
    let expected = TopoName::Instance {
        feature: pat,
        instance: InstanceIndex(vec![1]),
        of: Box::new(generated(
            NameKind::Face,
            &hole,
            Some(GenerationRole::Other(key_0)),
            None,
        )),
    };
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
        // Positive: "0-1-0" with unique Hole seed owning the Skt2DWire child.
        let cell = names
            .cell(
                u32::from(PAT),
                "0-1-0",
                &[&wire_cell],
                &[Some(u32::from(WIRE_CHILD))],
                NameKind::Face,
                &mut 100,
            )
            .expect("three-part hole wire pattern copy resolves");
        let Cell::Entity(entity) = cell.as_ref() else {
            panic!("expected entity");
        };
        assert!(!entity.assumed);
        assert!(!entity.partial);
        assert_eq!(entity.nodes, 2);
        assert_eq!(entity.depth, 2);
        assert_eq!(entity.name, expected);

        // Negative: zero step "0-0-0" is rejected.
        assert!(names
            .cell(
                u32::from(PAT),
                "0-0-0",
                &[&wire_cell],
                &[Some(u32::from(WIRE_CHILD))],
                NameKind::Face,
                &mut 100,
            )
            .is_none());
        // Negative: ambiguous seeds are rejected.
        assert!(names
            .cell(
                u32::from(PAT_AMBIG),
                "0-1-0",
                &[&wire_cell],
                &[Some(u32::from(WIRE_CHILD))],
                NameKind::Face,
                &mut 100,
            )
            .is_none());
        // Negative: non-Hole seed is rejected.
        assert!(names
            .cell(
                u32::from(PAT_PAD),
                "0-1-0",
                &[&wire_cell],
                &[Some(u32::from(WIRE_CHILD))],
                NameKind::Face,
                &mut 100,
            )
            .is_none());
        // Negative: Skt2DWire owned by a different Hole is rejected.
        assert!(names
            .cell(
                u32::from(PAT),
                "0-1-0",
                &[&wire_cell],
                &[Some(u32::from(OTHER_WIRE))],
                NameKind::Face,
                &mut 100,
            )
            .is_none());
    });
}

#[test]
fn gsmloft_with_multiple_sketch_elements_generates_partial_unassumed_face() {
    const LOFT: u8 = 70;
    const SK_A: u8 = 71;
    const SK_B: u8 = 72;
    const EDGE_SRC: u8 = 73;
    const PRIOR: u8 = 74;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(LOFT, "GSMLoft"),
        NamedEntity::new(SK_A, "PRTSketch"),
        NamedEntity::new(SK_B, "PRTSketch"),
        NamedEntity::new(EDGE_SRC, "FeatureWIREREDGE"),
        NamedEntity::new(PRIOR, "Pad"),
    ]);
    let stream = named_part(
        &[
            PAD, LOFT, SK_A, SK_B, EDGE_SRC, PRIOR, DRAFT, FILLET, PATTERN,
        ],
        records,
    );
    let native = CatiaNative::decode(&stream);
    let named_records = NamedRecords::new(&stream, &native);
    let graph = native.object_graphs[0].id.as_str();
    let loft = id(LOFT);
    let prior = id(PRIOR);
    let mut st = stated();
    st.features.insert(u32::from(LOFT), loft.clone());
    st.features.insert(u32::from(PRIOR), prior.clone());
    let elem = |sk: u8, ent: u32| {
        Rc::new(Cell::Element(Some(Element {
            sketch: u32::from(sk),
            entity: ent,
            pick: SketchPick {
                sketch: cadmpeg_ir::design::ids::SketchId::mint(format!("catia:outer:sketch#{sk}"))
                    .expect("sketch id"),
                target: PickTarget::SketchEntity(
                    SketchEntityId::mint(format!("catia:outer:sketch-entity#{ent}"))
                        .expect("entity id"),
                ),
            },
        })))
    };
    let el_a = elem(SK_A, 100);
    let el_b = elem(SK_B, 101);
    let el_missing = Rc::new(Cell::Element(None));
    let edge_ok = Rc::new(Cell::Entity(Entity {
        name: generated(NameKind::Edge, &prior, None, None),
        origin: generated(NameKind::Edge, &prior, None, None),
        kind: Some(NameKind::Edge),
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
        // Two decoded sketch elements -> partial, unassumed generated face.
        let two = names
            .cell(
                u32::from(LOFT),
                "",
                &[&el_a, &el_b],
                &[Some(u32::from(SK_A)), Some(u32::from(SK_B))],
                NameKind::Face,
                &mut 100,
            )
            .expect("two-section loft face");
        assert!(matches!(
            two.as_ref(),
            Cell::Entity(Entity {
                kind: Some(NameKind::Face),
                partial: true,
                assumed: false,
                name,
                ..
            }) if *name == generated(NameKind::Face, &loft, None, None)
        ));
        // Sketch elements plus unassumed edge entity -> partial, unassumed generated face.
        let mixed = names
            .cell(
                u32::from(LOFT),
                "",
                &[&el_a, &el_missing, &edge_ok],
                &[
                    Some(u32::from(SK_A)),
                    Some(u32::from(SK_B)),
                    Some(u32::from(EDGE_SRC)),
                ],
                NameKind::Face,
                &mut 100,
            )
            .expect("mixed loft face");
        assert!(matches!(
            mixed.as_ref(),
            Cell::Entity(Entity {
                kind: Some(NameKind::Face),
                partial: true,
                assumed: false,
                ..
            })
        ));
        // Negative: assumed source face falls back to partly (assumed).
        let with_assumed = names
            .cell(
                u32::from(LOFT),
                "",
                &[&el_a, &face_assumed],
                &[Some(u32::from(SK_A)), Some(u32::from(PRIOR))],
                NameKind::Face,
                &mut 100,
            )
            .expect("assumed-source loft fallback");
        assert!(matches!(
            with_assumed.as_ref(),
            Cell::Entity(Entity { assumed: true, .. })
        ));
        // Negative: all unindexed elements fall back to partly (assumed).
        let no_decoded = names
            .cell(
                u32::from(LOFT),
                "",
                &[&el_missing, &el_missing],
                &[Some(u32::from(SK_A)), Some(u32::from(SK_B))],
                NameKind::Face,
                &mut 100,
            )
            .expect("unindexed loft fallback");
        assert!(matches!(
            no_decoded.as_ref(),
            Cell::Entity(Entity { assumed: true, .. })
        ));
    });
}

#[test]
fn rect_pattern_generative_tool_copy_names_keyed_faces_and_copy_sketches() {
    const RECT: u8 = 60;
    const GEN_TOOL: u8 = 61;
    const COPY_PAD_1: u8 = 62;
    const COPY_PAD_2: u8 = 63;
    const COPY_SKETCH_1: u8 = 64;
    const COPY_SKETCH_DIRECT: u8 = 65;
    const LINE_DIR: u8 = 66;
    const NB1: u8 = 67;
    let mut records = part(
        label(FIRST, "2(E,0(E,3))", &[COPY_PAD_2, COPY_SKETCH_DIRECT]),
        label(SECOND, "2(E,2)", &[COPY_PAD_1]),
    );
    records.extend([
        NamedEntity::new(LINE_DIR, "GSMLine"),
        NamedEntity::new(NB1, "Integer").stores(Stored::Integer(3)),
        NamedEntity::new(RECT, "RectPattern")
            .list("ListSpec", &[PAD, SKETCH])
            .one("Line1", LINE_DIR)
            .one("Nb1", NB1),
        NamedEntity::new(GEN_TOOL, "GenerativeTool")
            .owned_by(RECT)
            .roster("_FtrList", &[COPY_PAD_1, COPY_PAD_2]),
        NamedEntity::new(COPY_PAD_1, "Pad")
            .owned_by(GEN_TOOL)
            .copy_of(PAD),
        NamedEntity::new(COPY_PAD_2, "Pad")
            .owned_by(GEN_TOOL)
            .copy_of(PAD),
        NamedEntity::new(COPY_SKETCH_1, "PRTSketch")
            .named("Sketch")
            .owned_by(COPY_PAD_1)
            .copy_of(SKETCH),
        NamedEntity::new(COPY_SKETCH_DIRECT, "PRTSketch")
            .named("Sketch")
            .owned_by(GEN_TOOL)
            .copy_of(SKETCH),
    ]);
    let stream = named_part(&[PAD, RECT, DRAFT, FILLET, PATTERN], records);
    let result = decode(
        outer_container_catpart(&stream).0,
        &DecodeOptions::default(),
    );
    assert_eq!(design_findings(&result), Vec::<String>::new());
    let ir = result.ir();
    let rect = feature(ir, RECT);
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
    let copy = |step: i32, of: TopoName| TopoName::Instance {
        feature: rect.clone(),
        instance: InstanceIndex(vec![step]),
        of: Box::new(of),
    };
    assert_eq!(picked(ir).1, edge_of(copy(2, seed_side), copy(1, seed_end)));
    assert!(!has_loss(&result, CatiaLossCode::DesignNamesUnstated, ""));
    assert!(!has_loss(&result, CatiaLossCode::DesignNameFormAssumed, ""));
}

#[test]
fn rect_pattern_generative_tool_copy_rejects_mismatched_count_and_non_first_seed() {
    const RECT: u8 = 60;
    const GEN_TOOL: u8 = 61;
    const COPY_PAD: u8 = 62;
    const LINE_DIR: u8 = 63;
    const LINE_2: u8 = 64;
    const NB1: u8 = 65;
    const NB2: u8 = 66;
    const POS_I: u8 = 67;
    let run = |nb1: u8, nb2: Option<u8>, pos_i: Option<u8>, dup: bool, listed: bool| {
        let mut records = part(label(FIRST, "2(E,2)", &[COPY_PAD]), end(SECOND));
        let mut pat = NamedEntity::new(RECT, "RectPattern")
            .list("ListSpec", if listed { &[PAD] } else { &[DRAFT] })
            .one("Line1", LINE_DIR)
            .one("Nb1", NB1);
        records.push(NamedEntity::new(LINE_DIR, "GSMLine"));
        records.push(NamedEntity::new(NB1, "Integer").stores(Stored::Integer(nb1)));
        if let Some(nb2) = nb2 {
            pat = pat.one("Line2", LINE_2).one("Nb2", NB2);
            records.push(NamedEntity::new(LINE_2, "GSMLine"));
            records.push(NamedEntity::new(NB2, "Integer").stores(Stored::Integer(nb2)));
        }
        if let Some(pos_i) = pos_i {
            pat = pat.one("i", POS_I);
            records.push(NamedEntity::new(POS_I, "Integer").stores(Stored::Integer(pos_i)));
        }
        let roster: &[u8] = if dup {
            &[COPY_PAD, COPY_PAD]
        } else {
            &[COPY_PAD]
        };
        records.extend([
            pat,
            NamedEntity::new(GEN_TOOL, "GenerativeTool")
                .owned_by(RECT)
                .roster("_FtrList", roster),
            NamedEntity::new(COPY_PAD, "Pad")
                .owned_by(GEN_TOOL)
                .copy_of(PAD),
        ]);
        let stream = named_part(&[PAD, RECT, DRAFT, FILLET, PATTERN], records);
        decode(
            outer_container_catpart(&stream).0,
            &DecodeOptions::default(),
        )
    };
    // Nb2 == 1 with Line2 present is still one-dimensional and uses [1, 0].
    let two_axis = run(2, Some(1), None, false, true);
    assert!(!has_loss(&two_axis, CatiaLossCode::DesignNamesUnstated, ""));
    let ir = two_axis.ir();
    let seed_end = generated(
        NameKind::Face,
        &feature(ir, PAD),
        Some(GenerationRole::End),
        None,
    );
    assert_eq!(
        picked(ir).1,
        edge_of(
            TopoName::Instance {
                feature: feature(ir, RECT),
                instance: InstanceIndex(vec![1, 0]),
                of: Box::new(seed_end.clone()),
            },
            seed_end,
        )
    );
    // Mismatched Nb1 count stays unstated.
    assert!(has_loss(
        &run(3, None, None, false, true),
        CatiaLossCode::DesignNamesUnstated,
        ""
    ));
    // Two-dimensional pattern (Nb2 == 2) stays unstated.
    assert!(has_loss(
        &run(2, Some(2), None, false, true),
        CatiaLossCode::DesignNamesUnstated,
        ""
    ));
    // Non-first seed (i == 2) stays unstated.
    assert!(has_loss(
        &run(2, None, Some(2), false, true),
        CatiaLossCode::DesignNamesUnstated,
        ""
    ));
    // Duplicate copy entry in _FtrList stays unstated.
    assert!(has_loss(
        &run(2, None, None, true, true),
        CatiaLossCode::DesignNamesUnstated,
        ""
    ));
    // Seed absent from ListSpec/Item stays unstated.
    assert!(has_loss(
        &run(2, None, None, false, false),
        CatiaLossCode::DesignNamesUnstated,
        ""
    ));
}

/// An empty-source, empty-key selector result (`FeatureFSUR`) later in the
/// naming report must not shadow a real feature member sharing the same face
/// tag. When the empty selector is the only member carrying a face's tag, it
/// remains the fallback so `design.names-unstated` is still reported.
#[test]
fn empty_selector_does_not_shadow_feature_face_name() {
    const UDF: u8 = 70;
    const SELECTOR: u8 = 71;
    let mut records = part(side(FIRST), end(SECOND));
    records.extend([
        NamedEntity::new(UDF, "UdfFeature"),
        NamedEntity::new(SELECTOR, "FeatureFSUR"),
    ]);
    let stream = named_part(&[PAD, UDF, DRAFT, FILLET, PATTERN], records);
    let native = CatiaNative::decode(&stream);
    let records = NamedRecords::new(&stream, &native);
    let data = synthetic::segment(&synthetic::report(
        12,
        &[
            result(1, PAD, &[11], &[]),
            result(2, UDF, &[12], &[1]),
            result(3, SELECTOR, &[13, 14], &[]),
            // A selector member with a source is not an empty selector and keeps precedence.
            result(4, SELECTOR, &[15], &[1]),
        ],
        &[
            member(11, 1, "2", &[], &[0x21]),
            member(12, 2, "", &[11], &[0x21]),
            member(13, 3, "", &[], &[0x21]),
            member(14, 3, "", &[], &[0x22]),
            member(15, 4, "", &[11], &[0x23]),
        ],
    ));
    let segments = crate::container::finjpl_segments(&crate::container::BodyExtent::whole(&data));
    let reports = crate::naming_report::read(&data, &segments);
    let (ir, faces) = tagged_tetrahedron();
    let mut features = stated();
    features.features.insert(u32::from(UDF), id(UDF));
    let (table, unnamed) = with_service_context(|ctx| {
        let mut names = Names::new(
            ctx,
            &records,
            native.object_graphs[0].id.as_str(),
            &reports,
            &BTreeMap::new(),
            &HashMap::new(),
            features,
        );
        names.place(&ir.geometry);
        let table = names.current().expect("current name table");
        (table, names.unnamed)
    });
    // Tag 0x21 resolves to the UdfFeature member rather than the later empty FeatureFSUR.
    let expected = TopoName::Modified {
        feature: id(UDF),
        from: Box::new(generated(
            NameKind::Face,
            &id(PAD),
            Some(GenerationRole::End),
            None,
        )),
    };
    assert_eq!(
        table
            .entries()
            .get(&EntityRef::Face(faces[0].0.clone()))
            .and_then(|entry| entry.name.as_ref()),
        Some(&expected)
    );
    // Tag 0x22 has only the empty FeatureFSUR, so it stays in the table as unstated.
    assert!(table
        .entries()
        .get(&EntityRef::Face(faces[1].0.clone()))
        .is_some_and(|entry| entry.name.is_none()));
    assert!(unnamed.contains(faces[1].0.as_str()));
    // Tag 0x23 has a FeatureFSUR member with a source, so it passes through PAD's end face.
    assert_eq!(
        table
            .entries()
            .get(&EntityRef::Face(faces[2].0.clone()))
            .and_then(|entry| entry.name.as_ref()),
        Some(&generated(
            NameKind::Face,
            &id(PAD),
            Some(GenerationRole::End),
            None,
        ))
    );
}
