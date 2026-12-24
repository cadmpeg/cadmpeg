// SPDX-License-Identifier: Apache-2.0
//! Structural extraction contracts over [`SegmentTree`].

use super::Structure;
use crate::dialect::Grammar;
use crate::hsf::tree::{Object, SegmentTree};
use crate::test_support::hsf::{
    box_shells, translation, BodySpec, Item, ModelSpec, NodeSpec, Stream,
};
use crate::test_support::models::{
    solidworks_assembly, SW_DEEP_SEGMENT, SW_DEFAULT_HIDDEN_SEGMENT, SW_HIDDEN_SUB_SEGMENT,
};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

fn collect(bytes: &[u8], grammar: Grammar) -> (SegmentTree<'_>, Structure) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, View::over_retained(bytes), grammar).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    (tree, structure)
}

fn part(segment: &str, name: &str, body: usize, user_name: bool) -> NodeSpec {
    NodeSpec::Part {
        segment: segment.into(),
        name: name.into(),
        body,
        matrix: Some(translation([0.001, 0.0, 0.0])),
        user_name,
    }
}

fn spec() -> ModelSpec {
    let cube = BodySpec {
        colour: Some([10, 20, 30]),
        subs: vec![box_shells([0.01; 3])],
    };
    ModelSpec {
        document: "doc.sldasm".into(),
        bodies: vec![cube.clone(), cube],
        tree: vec![
            NodeSpec::Sub {
                segment: "subassem1".into(),
                name: "inner".into(),
                children: vec![part("assempart2", "second", 1, false)],
                matrix: None,
            },
            part("assempart0", "first", 0, true),
        ],
        state: Some((
            "disp0".into(),
            vec![("config0/includes/assempart0".into(), false)],
        )),
    }
}

#[test]
fn the_tree_bodies_names_and_slots_are_collected() {
    let bytes = spec().stream();
    let (tree, structure) = collect(&bytes, Grammar::new(19, 10));
    assert_eq!(structure.bodies.len(), 2);
    assert_eq!(
        structure
            .bodies
            .iter()
            .map(|b| b.slots.len())
            .collect::<Vec<_>>(),
        [6, 6]
    );
    let nodes: Vec<_> = structure
        .nodes
        .iter()
        .map(|n| (n.segment.as_str(), n.parent, n.is_instance))
        .collect();
    assert_eq!(
        nodes,
        [
            ("subassem1", None, false),
            ("assempart2", Some(0), true),
            ("assempart0", None, true)
        ]
    );
    let name = |index: usize| {
        let node = structure.nodes.get(index).unwrap();
        tree.text(node.refname_slot.unwrap()).unwrap()
    };
    assert_eq!((name(0), name(1), name(2)), ("inner", "second", "first"));
    let inner = structure.nodes.first().unwrap();
    assert_eq!(tree.text(inner.name_slot.unwrap()), Some("inner"));
    assert_eq!(inner.user_name.as_deref(), Some("inner"));
    assert_eq!(structure.nodes.get(1).unwrap().user_name, None);
    assert_eq!(
        tree.text(structure.document_slot.unwrap()),
        Some("doc.sldasm")
    );
    assert!(structure.nodes.get(1).unwrap().matrix.is_some());
    assert_eq!(
        structure
            .nodes
            .get(1)
            .unwrap()
            .body_path_ids
            .iter()
            .map(|&id| structure.body_path(id))
            .collect::<Vec<_>>(),
        ["/include library/model_1_include/shared/body1"]
    );
    assert_eq!(structure.current_state.as_deref(), Some("disp0"));
    assert_eq!(structure.components.len(), 1);
    assert!(!structure.components.first().unwrap().visible);
    assert!(structure.orphan_slots.is_empty());
    assert!(tree.duplicate_objects.is_empty());
}

#[test]
fn shared_bodies_are_defined_once() {
    let mut s = spec();
    s.tree = vec![
        part("assempart0", "a", 0, false),
        part("assempart1", "b", 0, false),
    ];
    let bytes = s.stream();
    let (_, structure) = collect(&bytes, Grammar::new(19, 10));
    assert_eq!(structure.bodies.len(), 1);
    assert_eq!(structure.bodies.first().unwrap().slots.len(), 6);
    assert_eq!(
        structure
            .nodes
            .iter()
            .filter(|n| !n.body_path_ids.is_empty())
            .count(),
        2
    );
}

#[test]
fn orphan_shell_slots_are_listed() {
    let mut s = Stream::new();
    s.shell_placeholder().slot();
    s.shell(0, &[[0.0; 3]; 3], &[vec![0, 1, 2]]);
    s.raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.orphan_slots, [0]);
}

#[test]
fn an_unused_item_type_still_walks() {
    let item = Item::Instance {
        source: 0,
        matrix: [0.0; 12],
    };
    let body = BodySpec {
        colour: None,
        subs: vec![vec![item]],
    };
    let bytes = ModelSpec {
        document: "d".into(),
        bodies: vec![body],
        tree: vec![part("instance0", "p", 0, false)],
        state: None,
    }
    .stream();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    assert!(
        SegmentTree::collect(&ctx, View::over_retained(&bytes), Grammar::new(19, 10))
            .unwrap()
            .stop
            .is_none()
    );
}

#[test]
fn a_solidworks_scene_collects_bodies_and_states() {
    let bytes = solidworks_assembly().stream();
    let (tree, structure) = collect(&bytes, Grammar::new(18, 0));
    assert_eq!(structure.bodies.len(), 3);
    assert_eq!(structure.bodies.get(1).unwrap().slots.len(), 6);

    let node = |segment: &str| {
        structure
            .nodes
            .iter()
            .find(|n| n.segment == segment)
            .unwrap()
    };
    assert_eq!(
        node(SW_DEFAULT_HIDDEN_SEGMENT)
            .body_path_ids
            .iter()
            .map(|&id| structure.body_path(id))
            .collect::<Vec<_>>(),
        [
            "/include library/shared/body0",
            "/include library/shared/body2"
        ]
    );
    assert!(node(SW_DEFAULT_HIDDEN_SEGMENT).hidden_by_default);
    assert!(!node(SW_DEEP_SEGMENT).hidden_by_default);
    assert_eq!(
        structure
            .nodes
            .iter()
            .find(|n| n.segment == "subassem3")
            .unwrap()
            .parent,
        structure
            .nodes
            .iter()
            .position(|n| n.segment == "subassem2")
    );
    assert!(!node(SW_HIDDEN_SUB_SEGMENT).is_instance);
    assert_eq!(structure.current_state.as_deref(), Some("disp0"));
    assert_eq!(structure.components.len(), 5);
    assert!(structure.orphan_slots.is_empty());
    assert!(tree.duplicate_objects.is_empty());
}

#[test]
fn a_solidworks_stream_without_a_default_state_has_no_current_state() {
    let mut model = solidworks_assembly();
    model.default_state = None;
    let bytes = model.stream();
    let (_, structure) = collect(&bytes, Grammar::new(18, 0));
    assert_eq!(structure.current_state, None);
}

#[test]
fn a_cross_body_instance_resolves_through_the_global_object_table() {
    let bytes = solidworks_assembly().stream();
    let (tree, structure) = collect(&bytes, Grammar::new(18, 0));
    let source_body = structure.bodies.first().unwrap();
    let instancing = structure.bodies.get(1).unwrap();
    let Some(Object::Instance(instance)) = instancing
        .slots
        .iter()
        .filter_map(|id| tree.objects.get(id))
        .map(|stored| stored.object)
        .find(|object| matches!(object, Object::Instance(_)))
    else {
        panic!("no instance in the second body");
    };
    let source = u32::try_from(instance.source).unwrap();
    assert!(source_body.slots.contains(&source));
    assert!(matches!(
        tree.objects.get(&source).map(|stored| stored.object),
        Some(Object::Shell(_))
    ));
}

#[test]
fn reads_materials_and_default_states_across_versions() {
    let mut s = Stream::new();
    s.open("/include library/model_1_include/shared/body0")
        .material("diffuse color=(r=1.0 g=0.0 b=0.0)")
        .close();
    s.open("displaystates")
        .user_option("default=disp0")
        .open("disp0")
        .close()
        .close();
    s.raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.bodies.len(), 1);
    assert_eq!(structure.current_state.as_deref(), Some("disp0"));
}

const MULTI_KEY_OPTION: &str =
    "name=`\u{c9}l\u{e9}ment,\u{65e5}`,mbd_comp_name=`a=b`,showbits0=1,componentdescription=`x`";

#[test]
fn a_wide_and_a_narrow_option_name_a_node_alike() {
    let mut narrow = Stream::new();
    narrow
        .open("assempart0")
        .user_option("name=`part,one`,mbd_comp_name=`m`,showbits0=1")
        .close()
        .raw(b"z");
    let mut wide = Stream::new();
    wide.open("assempart0")
        .wide_user_option(MULTI_KEY_OPTION)
        .close()
        .raw(b"z");
    let name = |stream: &Stream| {
        let (_, structure) = collect(stream.bytes(), Grammar::new(19, 10));
        structure.nodes.first().unwrap().user_name.clone()
    };
    assert_eq!(name(&narrow).as_deref(), Some("part,one"));
    assert_eq!(name(&wide).as_deref(), Some("\u{c9}l\u{e9}ment,\u{65e5}"));
}

#[test]
fn the_late_solidworks_grammar_keeps_the_solidworks_tree_rules() {
    let bytes = solidworks_assembly().stream();
    let (_, early) = collect(&bytes, Grammar::new(18, 0));
    let (_, late) = collect(&bytes, Grammar::new(19, 0));
    assert_eq!(early.nodes.len(), late.nodes.len());
    assert_eq!(early.bodies.len(), late.bodies.len());
    assert_eq!(early.current_state, late.current_state);
    assert_eq!(early.components.len(), late.components.len());
    assert!(late.nodes.iter().any(|node| node.hidden_by_default));
}

#[test]
fn relative_library_paths_define_bodies_and_a_part_keeps_every_include() {
    let first = "../../../model_4_include/shared/body3";
    let second = "../../../model_4_include/shared/body4";
    let mut s = Stream::new();
    s.open("assempart0")
        .open("part")
        .modelling_matrix(&translation([0.001, 0.0, 0.0]));
    for path in [first, second] {
        s.open(path)
            .colour([1, 2, 3])
            .open("sub0")
            .shell_placeholder()
            .slot()
            .close()
            .close()
            .include(path);
    }
    s.close().close().raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert!(structure.orphan_slots.is_empty());
    assert_eq!(structure.bodies.len(), 2);
    assert_eq!(structure.bodies.first().map(|b| b.slots.len()), Some(1));
    assert_eq!(
        structure
            .nodes
            .first()
            .unwrap()
            .body_path_ids
            .iter()
            .map(|&id| structure.body_path(id))
            .collect::<Vec<_>>(),
        [
            "/include library/model_4_include/shared/body3",
            "/include library/model_4_include/shared/body4"
        ]
    );
}

#[test]
fn names_precedence_preserves_utf8_index_commas_and_mbd_leaf() {
    let mut s = Stream::new();
    s.open("model_root");
    let mut doc_entry = Vec::new();
    doc_entry.extend_from_slice(&1_u32.to_le_bytes());
    doc_entry.extend_from_slice(b"name");
    let doc = "doc_\u{03c6}.easm\0".as_bytes();
    doc_entry.extend_from_slice(&u32::try_from(doc.len()).unwrap().to_le_bytes());
    doc_entry.extend_from_slice(doc);
    s.raw(b"m").raw(&doc_entry).close();

    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes")
        // Node 0: UTF-8 UserIndexData beats wide option.
        .open("assempart0")
        .wide_user_option("name=`bad`");
    let mut node_entry = Vec::new();
    node_entry.extend_from_slice(&1_u32.to_le_bytes());
    node_entry.extend_from_slice(b"name");
    let jp = "\u{30d4}\u{30f3}_\u{03c6}4\0".as_bytes();
    node_entry.extend_from_slice(&u32::try_from(jp.len()).unwrap().to_le_bytes());
    node_entry.extend_from_slice(jp);
    s.raw(b"m").raw(&node_entry).close();

    // Node 1: comma-bearing name= beats truncated refname= option.
    s.open("assempart1")
        .user_option("name=`Plate, 2mm`,mbd_comp_name=`top/sub/Fallback@1`")
        .open("reference")
        .user_option("refname=Plate")
        .close()
        .close();

    // Node 2: mbd_comp_name leaf before '@'.
    s.open("assempart2")
        .user_option("mbd_comp_name=`root/sub/Bracket@2`")
        .close();

    // Node 3: direct include without part segment + relative path.
    // config0/sheet0/view0/3dmodel/includes/instance3 has depth 6, so 7 `../`
    // steps out to `/include library/`.
    s.open("instance3")
        .open("../../../../../../../model_0_include/shared/body0/sub0")
        .close()
        .include("../../../../../../../model_0_include/shared/body0/sub0")
        .close();

    s.close().close().close().close().close().raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(
        structure.document_index_name.as_deref(),
        Some("doc_\u{03c6}.easm")
    );
    assert_eq!(
        structure.nodes[0].index_name.as_deref(),
        Some("\u{30d4}\u{30f3}_\u{03c6}4")
    );
    assert_eq!(structure.nodes[1].user_name.as_deref(), Some("Plate, 2mm"));
    assert_eq!(structure.nodes[1].refname_option.as_deref(), Some("Plate"));
    assert_eq!(structure.nodes[2].mbd_name.as_deref(), Some("Bracket"));
    assert!(structure.nodes[3].is_instance);
    assert_eq!(
        structure.body_path(structure.bodies[0].path_id),
        "/include library/model_0_include/shared/body0/sub0"
    );
    assert_eq!(
        structure.nodes[3]
            .body_path_ids
            .iter()
            .map(|&id| structure.body_path(id))
            .collect::<Vec<_>>(),
        ["/include library/model_0_include/shared/body0/sub0"]
    );
}

#[test]
fn display_state_fallback_and_duplicate_segment_paths_resolve() {
    let mut s = Stream::new();
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes")
        .open("subassem0")
        .open("assempart0")
        .close()
        .close()
        .open("subassem1")
        .open("assempart0")
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .open("displaystates")
        .user_option("default_linked=disp1")
        .open("disp1")
        .user_option("name=`Saved State`")
        .open("comp0")
        .user_option("path=`/config0/sheet0/view0/3dmodel/includes/subassem1/assempart0`,vis=off")
        .close()
        .close()
        .close()
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.current_state.as_deref(), Some("disp1"));
    assert_eq!(structure.states[0].name.as_deref(), Some("Saved State"));
    assert_eq!(structure.node_includes_path(1), "subassem0/assempart0");
    assert_eq!(structure.node_includes_path(3), "subassem1/assempart0");
}

#[test]
fn node_and_part_matrices_compose_in_row_vector_order() {
    use crate::test_support::hsf::matrix;
    // Rotate +90° around Z on `part` (x' = -y, y' = x), translate (1, 2, 3) on
    // `part`, then rotate +90° around Z and translate (10, 0, 0) on the node.
    let node_mat = matrix(
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [10.0, 0.0, 0.0],
    );
    let part_mat = matrix(
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [1.0, 2.0, 3.0],
    );
    let mut s = Stream::new();
    s.open("assempart0")
        .modelling_matrix(&node_mat)
        .open("part")
        .modelling_matrix(&part_mat)
        .close()
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    let got = structure.nodes[0].matrix.unwrap();
    // Row-vector composition: (p * part_mat) * node_mat gives 180° around Z and
    // translation (1, 2, 3) * R_node + (10, 0, 0) = (8, 1, 3).
    let expected = matrix(
        [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]],
        [8.0, 1.0, 3.0],
    );
    for (g, e) in got.iter().zip(expected) {
        assert!((g - e).abs() < 1e-5, "{got:?} != {expected:?}");
    }
    assert_eq!(structure.ignored_matrices, 0);
}

#[test]
fn unsupported_repeated_matrices_duplicate_bodies_and_stray_includes_are_recorded() {
    let shift = translation([0.005, 0.0, 0.0]);
    let body = "/include library/model_0_include/shared/body0";
    let mut s = Stream::new();
    s.open("assempart0")
        .modelling_matrix(&shift)
        .modelling_matrix(&shift)
        .open("mid")
        .modelling_matrix(&shift)
        .include(body)
        .close()
        .open("part")
        .open(body)
        .modelling_matrix(&shift)
        .open("sub0")
        .modelling_matrix(&shift)
        .close()
        .close()
        .open(body)
        .close()
        .close()
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.ignored_matrices, 4);
    assert!(structure.ignored_matrix_segments.contains("assempart0"));
    assert!(structure.ignored_matrix_segments.contains("mid"));
    assert!(structure.ignored_matrix_segments.contains(body));
    assert!(structure.ignored_matrix_segments.contains("sub0"));
    assert_eq!(structure.duplicate_bodies, [body]);
    assert_eq!(structure.ignored_includes, 1);
}

#[test]
fn drawing_view_2dmodel_detaildata_and_3dmodel_matrices_are_not_ignored() {
    let shift = translation([0.005, 0.0, 0.0]);
    let body = "/include library/model_0_include/shared/body0";
    let mut s = Stream::new();
    s.open("config0").open("sheet0");
    // Two model views promote both views to group nodes.
    s.open("view0")
        .open("2dmodel")
        .modelling_matrix(&shift)
        .open("detaildata")
        .modelling_matrix(&shift)
        .close()
        .close()
        .open("3dmodel")
        .modelling_matrix(&shift)
        .open("includes")
        .open("instance0")
        .include(body)
        .close()
        .close()
        .close()
        .open("extra")
        .modelling_matrix(&shift)
        .close()
        .close();
    s.open("view1")
        .open("2dmodel")
        .modelling_matrix(&shift)
        .close()
        .open("3dmodel")
        .modelling_matrix(&shift)
        .open("includes")
        .open("instance1")
        .include(body)
        .close()
        .close()
        .close()
        .close();
    s.close().close().raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.ignored_matrices, 1);
    assert!(structure.ignored_matrix_segments.contains("extra"));
    assert!(!structure.ignored_matrix_segments.contains("2dmodel"));
    assert!(!structure.ignored_matrix_segments.contains("3dmodel"));
    assert!(!structure.ignored_matrix_segments.contains("detaildata"));
}

#[test]
fn non_numbered_node_prefix_is_not_treated_as_a_node() {
    let mut s = Stream::new();
    s.open("instance_meta")
        .close()
        .open("assempart_extra")
        .close()
        .open("subassem00")
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert!(
        structure.nodes.is_empty(),
        "unexpected nodes: {:?}",
        structure
            .nodes
            .iter()
            .map(|n| &n.segment)
            .collect::<Vec<_>>()
    );
}

#[test]
fn nested_reference_outside_root_does_not_name_document() {
    let mut s = Stream::new();
    s.open("sheet0")
        .open("reference")
        .open("refname")
        .raw(&[b'V', 0, 0])
        .close()
        .slot()
        .close()
        .close()
        .side_text(0, "not-document")
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.document_slot, None);
}

#[test]
fn duplicate_configs_and_display_states_emit_distinct_ids() {
    let mut s = Stream::new();
    s.open("config0")
        .user_option("config name=First")
        .close()
        .open("config0")
        .user_option("config name=Second")
        .close()
        .open("displaystates")
        .user_option("current=disp0")
        .open("disp0")
        .user_option("name=One")
        .close()
        .open("disp0")
        .user_option("name=Two")
        .close()
        .close()
        .open("includes")
        .open("assempart0")
        .open("part")
        .open("/include library/m/shared/body0")
        .shell_placeholder()
        .slot()
        .close()
        .include("/include library/m/shared/body0")
        .close()
        .close()
        .open("assempart1")
        .open("part")
        .include("/include library/m/shared/body0")
        .close()
        .close()
        .close()
        .raw(b"\x01")
        .shell(
            0,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[vec![0, 1, 2]],
        )
        .raw(b"z");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(s.bytes(), &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    crate::hsf::decode_body(
        &ctx,
        crate::hsf::ModelInput {
            body: view,
            materials_xml: None,
            parsed_header: None,
            grammar: Grammar::new(19, 10),
        },
        &mut ir,
        &mut losses,
        &mut given_up,
    )
    .unwrap()
    .unwrap();
    assert_eq!(ir.design.configurations.len(), 2);
    assert_ne!(
        ir.design.configurations[0].id,
        ir.design.configurations[1].id
    );
    assert_eq!(ir.design.arrangements.len(), 2);
    assert_ne!(ir.design.arrangements[0].id, ir.design.arrangements[1].id);
}

#[test]
fn structure_charges_nested_component_paths_to_retained_bytes() {
    let long_path = format!("path={}", "a/".repeat(200));
    let mut s = Stream::new();
    s.open("displaystates").open("disp0");
    for i in 0..40 {
        s.open(&format!("comp{i}"))
            .user_option(&long_path)
            .open("nested")
            .user_option(&long_path)
            .close()
            .close();
    }
    s.close().close().raw(b"z");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 24 * 1024;
    let (ctx, view) = DecodeContext::from_root_bytes(s.bytes(), &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let err = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap_err();
    assert!(
        matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
        "expected ResourceLimit, got {err}"
    );
}

#[test]
fn duplicate_display_state_names_do_not_collide_with_explicit_suffix() {
    let mut s = Stream::new();
    s.open("displaystates")
        .user_option("current=disp0")
        .open("disp0")
        .user_option("name=First")
        .close()
        .open("disp0")
        .user_option("name=Second")
        .close()
        .open("disp0-2")
        .user_option("name=Third")
        .close()
        .close()
        .open("includes")
        .open("assempart0")
        .open("part")
        .open("/include library/m/shared/body0")
        .shell_placeholder()
        .slot()
        .close()
        .include("/include library/m/shared/body0")
        .close()
        .close()
        .open("assempart1")
        .open("part")
        .include("/include library/m/shared/body0")
        .close()
        .close()
        .close()
        .raw(b"\x01")
        .shell(
            0,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[vec![0, 1, 2]],
        )
        .raw(b"z");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(s.bytes(), &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    crate::hsf::decode_body(
        &ctx,
        crate::hsf::ModelInput {
            body: view,
            materials_xml: None,
            parsed_header: None,
            grammar: Grammar::new(19, 10),
        },
        &mut ir,
        &mut losses,
        &mut given_up,
    )
    .unwrap()
    .unwrap();
    let ids: std::collections::BTreeSet<_> = ir
        .design
        .arrangements
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(ir.design.arrangements.len(), 3);
    assert_eq!(ids.len(), 3, "expected 3 distinct arrangement ids: {ids:?}");
}

#[test]
fn repeated_config_and_state_names_disambiguate_within_two_seconds() {
    // UniqueKeyTable is private and produces identical keys with or without
    // per-name suffix tracking, so this size keeps linear work far below 2 s
    // and quadratic suffix probing far above 2 s.
    let count = 12_000_usize;
    let mut s = Stream::new();
    s.open("config0")
        .open("displaystates")
        .user_option("current=disp0");
    for _ in 0..count {
        s.open("disp0").close();
    }
    s.close()
        .open("includes")
        .open("assempart0")
        .open("part")
        .open("/include library/m/shared/body0")
        .shell_placeholder()
        .slot()
        .close()
        .include("/include library/m/shared/body0")
        .close()
        .close()
        .open("assempart1")
        .open("part")
        .include("/include library/m/shared/body0")
        .close()
        .close()
        .close()
        .close();
    for _ in 1..count {
        s.open("config0").close();
    }
    s.raw(b"\x01")
        .shell(
            0,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[vec![0, 1, 2]],
        )
        .raw(b"z");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, view) = DecodeContext::from_root_bytes(s.bytes(), &arena, &policy).unwrap();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let start = std::time::Instant::now();
    crate::hsf::decode_body(
        &ctx,
        crate::hsf::ModelInput {
            body: view,
            materials_xml: None,
            parsed_header: None,
            grammar: Grammar::new(19, 10),
        },
        &mut ir,
        &mut losses,
        &mut given_up,
    )
    .unwrap()
    .unwrap();
    let elapsed = start.elapsed();
    let config_ids: std::collections::HashSet<_> = ir
        .design
        .configurations
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    let arrangement_ids: std::collections::HashSet<_> = ir
        .design
        .arrangements
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(config_ids.len(), count);
    assert_eq!(arrangement_ids.len(), count);
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "repeated naming took {elapsed:?} for {count} entries"
    );
}

#[test]
fn tree_nodes_are_not_stopped_by_a_fixed_count_cap() {
    let count = 100_001_usize;
    let mut s = Stream::new();
    for _ in 0..count {
        s.open("assempart0").close();
    }
    s.raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.nodes.len(), count);
}

#[test]
fn relative_include_under_slashed_segment_matches_absolute_body_path() {
    let abs_body = "/include library/m/shared/body0";
    let mut s = Stream::new();
    s.open("/include library/m")
        .open("assempart0")
        .open(abs_body)
        .shell_placeholder()
        .slot()
        .close()
        .include("../shared/body0")
        .close()
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.bodies.len(), 1);
    assert_eq!(
        structure.nodes[0].body_path_ids,
        [structure.bodies[0].path_id]
    );
}

#[test]
fn structure_charges_configurations_to_retained_bytes() {
    let long_name = format!("config name={}", "c".repeat(256));
    let mut s = Stream::new();
    for _ in 0..100 {
        s.open("config0").user_option(&long_name).close();
    }
    s.raw(b"z");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 24 * 1024;
    let (ctx, view) = DecodeContext::from_root_bytes(s.bytes(), &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let err = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap_err();
    assert!(
        matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
        "expected ResourceLimit, got {err}"
    );
}

#[test]
fn component_path_alternating_lengths_charge_capacity_once() {
    let long_path = format!("path={}", "a/".repeat(1_000));
    let mut s = Stream::new();
    s.open("displaystates").open("disp0").open("comp0");
    for _ in 0..20 {
        s.user_option(&long_path).user_option("path=x");
    }
    s.close().close().close().raw(b"z");
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 16 * 1024;
    let (ctx, view) = DecodeContext::from_root_bytes(s.bytes(), &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    assert_eq!(structure.components[0].path, "x");
}

#[test]
fn single_hidden_configuration_is_not_ambiguous() {
    let mut s = Stream::new();
    s.open("config0")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.configurations.len(), 1);
    assert!(structure.active_config.is_some());
    assert!(!structure.configuration_ambiguous);
}

#[test]
fn inactive_and_active_ds_overrides_count_per_component_across_records() {
    let mut s = Stream::new();
    // Inactive config0 carries component records split across separate U records.
    s.open("config0")
        .raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00])
        .open("displaystates")
        .open("disp0")
        // Split path, colour, transmission across 3 records -> 1 override.
        .open("comp0")
        .user_option("path=assempart0")
        .user_option("color=1 0 0")
        .user_option("transmission=0.25")
        .open("name")
        .open("ignored_child")
        .user_option("path=assempart9,color=0 1 0,texscaleu=2")
        .close()
        .close()
        .close()
        // Valid colour overwritten by invalid colour, no transmission -> 0 overrides.
        .open("comp1")
        .user_option("path=assempart1")
        .user_option("color=1 0 0")
        .user_option("color=invalid")
        .close()
        // Valid path overwritten by empty path -> 0 overrides.
        .open("comp2")
        .user_option("path=assempart2")
        .user_option("transmission=0.5")
        .user_option("path=")
        .close()
        // texscaleu and texscalev in separate records -> 1 texscale count.
        .open("comp3")
        .user_option("texscaleu=2")
        .user_option("texscalev=3")
        .close()
        .close()
        .close()
        .close();
    // Active config1 matches the same per-component rule for texscale and name child.
    s.open("config1")
        .open("displaystates")
        .open("disp0")
        .open("comp0")
        .user_option("texscaleu=2")
        .user_option("texscalev=3")
        .open("name")
        .open("ignored_child")
        .user_option("path=assempart9,color=0 1 0,texscaleu=2")
        .close()
        .close()
        .close()
        .close()
        .close()
        .close()
        .raw(b"z");
    let (_, structure) = collect(s.bytes(), Grammar::new(19, 10));
    assert_eq!(structure.inactive_config_overrides, 1);
    assert_eq!(structure.texscale_overrides, 2);
}
