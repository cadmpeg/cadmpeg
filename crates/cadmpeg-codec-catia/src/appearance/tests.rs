// SPDX-License-Identifier: Apache-2.0
//! Appearance bindings of faces, bodies and design records.

use crate::native::named_records::NamedRecords;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceDimension,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearancePrecedence, AppearanceTarget};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::ids::{BodyId, FaceId, Identity, ShellId, SurfaceId};
use cadmpeg_ir::topology::{Body, BodyKind, Face, Sense};
use cadmpeg_ir::CadIr;

use super::{
    bind_faces, bind_faces_of_one_store, bind_records, design_records, Appearances, RecordColors,
    SelectedFaces,
};
use crate::container::scene_tree::SceneTree;
use crate::decode::ModelingGraphScope;
use crate::native::display::BlockDisplay;
use crate::native::CatiaNative;
use crate::presentation::{places, Part};
use crate::test_support::test_feature_tree::{
    display_value, displayed_part, VP_ASM, VP_EDGE, VP_LINE, VP_MESH,
};
use crate::test_support::test_product::{displayed_stream, nested_frame};
use crate::test_support::test_scene_tree::{
    build_rep95_leaf, face_starts, mds_from_body, scene_node,
};

fn model(face_count: usize) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("catia:standard:body#0").expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    for index in 0..face_count {
        ir.geometry.faces.push(Face {
            id: FaceId::mint(format!("catia:standard:face#{index}")).expect("identity grammar"),
            shell: ShellId::mint("catia:test:shell#shell").expect("identity grammar"),
            surface: SurfaceId::mint(format!("catia:test:surface#surface-{index}"))
                .expect("identity grammar"),
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    ir
}

fn six_face_brep(rgba: [u8; 4]) -> Vec<u8> {
    (0..6)
        .flat_map(|_| [0xb0, 4, 4, 0xff, rgba[3], rgba[2], rgba[1], rgba[0]])
        .collect()
}

fn population_model(counts: &[usize]) -> CadIr {
    let mut ir = model(0);
    for (population, count) in counts.iter().copied().enumerate() {
        for index in 0..count {
            let id = if population == 0 {
                format!("catia:standard:face#{index}")
            } else {
                format!("catia:standard:population-{population}/face#{index}")
            };
            ir.geometry.faces.push(Face {
                id: FaceId::mint(id).expect("identity grammar"),
                shell: ShellId::mint("catia:test:shell#shell").expect("identity grammar"),
                surface: SurfaceId::mint(format!(
                    "catia:test:surface#surface-{population}-{index}"
                ))
                .expect("identity grammar"),
                sense: Sense::Forward,
                loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
                name: None,
                color: None,
                tolerance: None,
            });
        }
    }
    ir
}

fn two_population_brep() -> Vec<u8> {
    let mut bytes = six_face_brep([0xd2, 0xd2, 0xff, 0xff]);
    bytes.push(0x00);
    bytes.extend(six_face_brep([0xd1, 0x1a, 0x1f, 0xff]));
    bytes
}

/// Binds the record colors of `stream` to `ir`, where the scene tree displays
/// import 5 of body 3.
fn record_bindings(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    stream: &[u8],
    selected: &SelectedFaces,
) -> Result<RecordColors, CodecError> {
    let native = CatiaNative::decode(stream);
    let displays = BlockDisplay::all(&native);
    let part = Part::read(&native, &displays, &ModelingGraphScope::Unscoped);
    let import = scene_node(5, true, &[build_rep95_leaf(100, 2)]);
    let mut root = scene_node(2, true, &[scene_node(3, true, &[import])]);
    root.extend(1.0_f32.to_le_bytes());
    let mds = mds_from_body(root);
    let tree = SceneTree::read(&mds).expect("the tree has a reading");
    let places = places(ir, Some(&tree), part.as_ref(), &face_starts(&mds));
    bind_records(
        ctx,
        ir,
        appearances,
        &displays,
        (part.as_ref(), &places),
        None,
        selected,
    )
}

/// Binds the face rows of `brep` to `ir`. The number of rows without a face.
fn unbound_faces(ir: &mut CadIr, brep: &[u8]) -> usize {
    crate::test_support::with_service_context(|ctx| {
        bind_faces(ctx, ir, &mut Appearances::default(), brep)
    })
    .expect("the service profile admits the bindings")
    .unbound
}

/// The target, the source entity and the color of each binding.
fn stated(ir: &CadIr) -> Vec<(AppearanceTarget, Option<&str>, &str)> {
    ir.model
        .appearance_bindings
        .iter()
        .map(|binding| {
            assert!(binding.native_ref.is_some());
            (
                binding.target.entity.clone(),
                binding.source_entity_id.as_deref(),
                binding
                    .appearance
                    .as_str()
                    .strip_prefix("catia:appearance:rgba#")
                    .expect("a color appearance"),
            )
        })
        .collect()
}

/// A model with the one solid of the part and the design record of `entity`.
fn part_model(stream: &[u8], entity: u32) -> (CadIr, Identity) {
    let native = CatiaNative::decode(stream);
    let id = Identity::new(format!(
        "catia:outer:container#{:010}-{entity:010}",
        native.object_graphs[0].byte_offset
    ))
    .expect("identity grammar");
    let mut ir = model(0);
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: id.clone().into(),
        kind: UnorderedKind::GeometricalSet,
        members: std::collections::BTreeSet::new(),
    });
    (ir, id)
}

#[test]
fn a_record_color_binds_to_its_body_and_to_its_design_record() {
    let stream = displayed_part(
        None,
        &[
            (2, &[display_value(VP_ASM, &[0x21, 9, 9, 9, 1])]),
            (3, &[display_value(VP_MESH, &[0x03, 1, 2, 3, 0x80])]),
            (
                7,
                &[
                    display_value(VP_LINE, &[0x01, 7, 7, 7]),
                    display_value(VP_MESH, &[0x01, 4, 5, 6]),
                ],
            ),
            (9, &[display_value(VP_LINE, &[0x05, 8, 8, 8, 1])]),
        ],
    );
    let (mut ir, set) = part_model(&stream, 7);
    let colors = crate::test_support::with_service_context(|ctx| {
        record_bindings(
            ctx,
            &mut ir,
            &mut Appearances::default(),
            &stream,
            &SelectedFaces::new(),
        )
    })
    .expect("the service profile admits the bindings");
    assert_eq!(
        stated(&ir),
        [
            (
                AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
                Some("3"),
                "01020380"
            ),
            (AppearanceTarget::Unresolved, Some("2"), "090909ff"),
            (
                AppearanceTarget::Record {
                    arena: cadmpeg_core::nonblank_literal!("containers"),
                    id: set,
                },
                Some("7"),
                "040506ff"
            ),
            (AppearanceTarget::Unresolved, Some("7"), "070707ff"),
            (AppearanceTarget::Unresolved, Some("9"), "080808ff"),
        ]
    );
    assert_eq!(
        colors,
        RecordColors {
            transferred: 2,
            components: 0,
            unresolved: 3,
            unbound: [("GSMTool VPLine", 2), ("MechanicalPart VPAsm", 1)]
                .map(|(record, count)| (record.to_owned(), count))
                .into(),
            left_out: 0,
        }
    );
}

/// The color of the edges of a set is no color of its container. Black is the
/// one that no user chose.
#[test]
fn an_edge_color_does_not_color_a_container() {
    for (color, unbound) in [([0, 0, 0], None), ([0, 0, 9], Some(1))] {
        let [red, green, blue] = color;
        let edges = [display_value(VP_EDGE, &[0x19, red, green, blue, 1, 2])];
        let stream = displayed_part(None, &[(8, &edges)]);
        let (mut ir, _) = part_model(&stream, 8);
        let colors = crate::test_support::with_service_context(|ctx| {
            record_bindings(
                ctx,
                &mut ir,
                &mut Appearances::default(),
                &stream,
                &SelectedFaces::new(),
            )
        })
        .expect("the service profile admits the bindings");
        let [binding] = ir.model.appearance_bindings.as_slice() else {
            panic!("one binding");
        };
        assert_eq!(binding.target.entity, AppearanceTarget::Unresolved);
        assert_eq!((colors.transferred, colors.unresolved), (0, 1));
        assert_eq!(colors.unbound.get("HybridBody VPEdge").copied(), unbound);
    }
}

#[test]
fn a_sketch_constraint_is_the_design_record_of_its_entity_record() {
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{Operand, SketchConstraint, SketchRelation};
    use cadmpeg_ir::design::selection::PrincipalEntity;
    let id = SketchConstraintId::mint("catia:outer:sketch-constraint#1").expect("identity");
    let native = "catia:outer:entity-record#1";
    let axis = |axis| Operand::Frame(axis);
    let mut ir = model(0);
    ir.design.sketch_constraints.push(SketchConstraint {
        id: id.clone(),
        sketch: SketchId::mint("catia:outer:sketch#1").expect("identity"),
        relation: SketchRelation::Perpendicular {
            a: axis(PrincipalEntity::XAxis),
            b: axis(PrincipalEntity::YAxis),
        },
        name: None,
        active: None,
        native_options: std::collections::BTreeMap::new(),
        source_settings: std::collections::BTreeMap::new(),
        native_ref: cadmpeg_ir::native::native_record_id(native.to_owned()),
    });
    let records = design_records(&ir);
    let [(arena, record)] = records[native].as_slice() else {
        panic!("one record");
    };
    assert_eq!(arena.as_str(), "sketch_constraints");
    assert_eq!(*record, id.into());
}

/// The color of a selection of a face is the color of the face. A face with
/// another color keeps that one, and the selection names its record.
#[test]
fn a_color_of_a_selected_face_binds_to_the_face() {
    let stream = displayed_part(
        None,
        &[
            (7, &[display_value(VP_MESH, &[0x01, 210, 210, 255])]),
            (9, &[display_value(VP_MESH, &[0x01, 7, 7, 7])]),
        ],
    );
    let native = CatiaNative::decode(&stream);
    let selected = |ir: &CadIr, entity: u32, faces: std::ops::Range<usize>| {
        let faces = ir.geometry.faces[faces].iter().map(|face| face.id.clone());
        let offset = native.object_graphs[0].byte_offset;
        (
            crate::native::display::record_key(offset, entity),
            faces.collect::<Vec<_>>(),
        )
    };
    let bound = |colored: bool| {
        let mut ir = model(6);
        let selected = SelectedFaces::from([selected(&ir, 7, 0..2), selected(&ir, 9, 1..3)]);
        let colors = crate::test_support::with_service_context(|ctx| {
            let mut appearances = Appearances::default();
            if colored {
                let rows = six_face_brep([210, 210, 255, 255]);
                bind_faces(ctx, &mut ir, &mut appearances, &rows)?;
            }
            record_bindings(ctx, &mut ir, &mut appearances, &stream, &selected)
        })
        .expect("the service profile admits the bindings");
        assert_eq!((colors.transferred, colors.unresolved), (1, 1));
        let bindings = ir.model.appearance_bindings.iter();
        bindings
            .filter(|binding| binding.native_ref.is_some())
            .map(|binding| {
                (
                    binding.target.entity.clone(),
                    binding.source_entity_id.clone().expect("a source record"),
                )
            })
            .collect::<Vec<_>>()
    };
    let ir = model(6);
    let face = |index: usize| AppearanceTarget::Face(ir.geometry.faces[index].id.clone());
    let left = (AppearanceTarget::Unresolved, "9".to_owned());
    assert_eq!(bound(true), std::slice::from_ref(&left));
    assert_eq!(
        bound(false),
        [(face(0), "7".to_owned()), (face(1), "7".to_owned()), left]
    );
}

#[test]
fn a_geometry_depth_decode_leaves_out_the_colors_of_design_records() {
    let stream = displayed_part(
        None,
        &[
            (3, &[display_value(VP_MESH, &[0x01, 1, 2, 3])]),
            (7, &[display_value(VP_MESH, &[0x01, 4, 5, 6])]),
        ],
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes_at(&[], &arena, &policy, DecodeDepth::Geometry)
        .expect("an empty root");
    let mut ir = model(0);
    let colors = record_bindings(
        &ctx,
        &mut ir,
        &mut Appearances::default(),
        &stream,
        &SelectedFaces::new(),
    )
    .expect("the bindings fit");
    assert_eq!(
        stated(&ir),
        [(
            AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
            Some("3"),
            "010203ff"
        )]
    );
    assert_eq!(
        colors,
        RecordColors {
            transferred: 1,
            components: 0,
            unresolved: 0,
            unbound: std::collections::BTreeMap::new(),
            left_out: 1,
        }
    );
}

#[test]
fn a_color_without_an_entity_record_names_its_block() {
    use crate::test_support::test_object_graph::{catalog_stream, value_block_stream};
    let mut stream = value_block_stream(&[0x82, 0x37, 0x8e, 0xeb, 0x84, 0x01, 1, 2, 3]);
    stream.extend(catalog_stream(&[
        "catalogManager",
        "catalogLinks",
        "",
        "VPMesh",
    ]));
    let mut ir = model(0);
    let colors = crate::test_support::with_service_context(|ctx| {
        record_bindings(
            ctx,
            &mut ir,
            &mut Appearances::default(),
            &stream,
            &SelectedFaces::new(),
        )
    })
    .expect("the service profile admits the binding");
    assert_eq!(
        stated(&ir),
        [(AppearanceTarget::Unresolved, None, "010203ff")]
    );
    assert_eq!((colors.transferred, colors.unresolved), (0, 1));
}

#[test]
fn an_entity_limit_refuses_the_appearance_and_then_the_binding() {
    let stream = displayed_part(None, &[(3, &[display_value(VP_MESH, &[0x01, 1, 2, 3])])]);
    for (max_entities, operation, appearances) in [
        (0, "admit CATIA appearance", 0),
        (1, "admit CATIA appearance binding", 1),
    ] {
        let mut ir = model(0);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("an empty root");
        let error = record_bindings(
            &ctx,
            &mut ir,
            &mut Appearances::default(),
            &stream,
            &SelectedFaces::new(),
        )
        .expect_err("the limit refuses");
        assert!(
            matches!(&error, CodecError::ResourceLimit(limit)
                if limit.dimension == ResourceDimension::Entities && limit.operation == operation),
            "{error}"
        );
        assert_eq!(ir.model.appearances.len(), appearances);
        assert!(ir.model.appearance_bindings.is_empty());
    }
}

#[test]
fn effective_face_colors_are_independent_of_presentation_packets() {
    for (face_count, bound, unbound) in [(5, 5, 1), (6, 6, 0), (7, 0, 6)] {
        let mut ir = model(face_count);
        let rows = six_face_brep([210, 210, 255, 255]);
        assert_eq!(unbound_faces(&mut ir, &rows), unbound);
        assert_eq!(ir.model.appearance_bindings.len(), bound);
        assert_eq!(ir.model.appearances.len(), usize::from(bound != 0));
        assert!(ir.model.appearance_bindings.iter().all(|binding| {
            matches!(binding.target.entity, AppearanceTarget::Face(_))
                && binding.appearance.as_str().contains("d2d2ffff")
        }));
    }
}

/// A point-run solid has the rows of the largest run.
#[test]
fn point_run_faces_take_the_colors_of_the_largest_run() {
    let mut brep = six_face_brep([1, 2, 3, 0xff])[..16].to_vec();
    brep.extend([0; 5]);
    brep.extend((0..6).flat_map(|row| [0xb0, 4, 4, 0xff, 0xff, 0, 0, row]));
    let mut ir = model(6);
    for (row, face) in ir.geometry.faces.iter_mut().enumerate() {
        face.id = FaceId::mint(format!("catia:point_run:face#{row}")).expect("face id");
    }
    assert_eq!(unbound_faces(&mut ir, &brep), 0);
    let bound = ir.model.appearance_bindings.iter().map(|binding| {
        let AppearanceTarget::Face(face) = &binding.target.entity else {
            panic!("face target");
        };
        (
            face.as_str().to_owned(),
            binding.appearance.as_str().to_owned(),
        )
    });
    let expected = (0..6).map(|row| {
        (
            format!("catia:point_run:face#{row}"),
            format!("catia:appearance:rgba#{row:02x}0000ff"),
        )
    });
    assert_eq!(bound.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

#[test]
fn positional_colors_follow_fbb_rows_after_face_arena_sorting() {
    let mut ir = model(12);
    ir.geometry.faces.sort_by(|a, b| a.id.cmp(&b.id));
    let brep = (0..12)
        .flat_map(|row| [0xb0, 4, 4, 0xff, 0xff, 0, 0, row])
        .collect::<Vec<_>>();
    assert_eq!(unbound_faces(&mut ir, &brep), 0);
    assert_eq!(ir.model.appearance_bindings.len(), 12);
    for (row, binding) in ir.model.appearance_bindings.iter().enumerate() {
        let AppearanceTarget::Face(id) = &binding.target.entity else {
            panic!("FBB row binds to a standard face");
        };
        assert_eq!(id.as_str(), format!("catia:standard:face#{row}"));
        assert!(binding
            .appearance
            .as_str()
            .ends_with(&format!("{row:02x}0000ff")));
    }
}

#[test]
fn e5_faces_take_the_colors_of_the_only_store_with_a_row_for_each_face() {
    let store = |rows: usize, blue: u8| [0x30, 4, 4, 0xff, 0xff, blue, 0, 0].repeat(rows);
    let bind = |stores: &[Vec<u8>]| {
        let mut ir = model(4);
        for (record, face) in ir.geometry.faces.iter_mut().enumerate() {
            face.id = FaceId::mint(format!("catia:e5:face#{record}")).expect("face id");
        }
        crate::test_support::with_service_context(|ctx| {
            bind_faces_of_one_store(ctx, &mut ir, &mut Appearances::default(), stores)
        })
        .expect("transfer the appearance");
        ir.model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.appearance.as_str().ends_with("000007ff"))
            .count()
    };
    assert_eq!(bind(&[store(3, 5), store(4, 7)]), 4);
    assert_eq!(bind(&[store(4, 7), store(4, 7)]), 0);
    assert_eq!(bind(&[store(3, 7)]), 0);
}

#[test]
fn e5_faces_take_the_concatenated_row_colors_in_record_order() {
    let row = |marker: u8, rgba: [u8; 4]| [marker, 4, 4, 0xff, rgba[3], rgba[2], rgba[1], rgba[0]];
    let colors = [
        [1, 2, 3, 0xff],
        [4, 5, 6, 0xff],
        [7, 8, 9, 0xff],
        [10, 11, 12, 0xff],
    ];
    let mut brep = Vec::new();
    brep.extend(row(0xb0, colors[0]));
    brep.extend(row(0xb0, colors[1]));
    brep.extend([0; 5]);
    brep.extend(row(0x30, colors[2]));
    brep.extend(row(0x30, colors[3]));
    let records = [1000_u32, 9, 990, 1001];
    let bind = |brep: &[u8]| {
        let mut ir = model(4);
        for (face, record) in ir.geometry.faces.iter_mut().zip(records) {
            face.id = FaceId::mint(format!("catia:e5:face#{record}")).expect("face id");
        }
        let unbound = unbound_faces(&mut ir, brep);
        let bound = ir
            .model
            .appearance_bindings
            .iter()
            .map(|binding| {
                let AppearanceTarget::Face(face) = &binding.target.entity else {
                    panic!("face target");
                };
                (
                    face.as_str().to_owned(),
                    binding.appearance.as_str().to_owned(),
                )
            })
            .collect::<Vec<_>>();
        (bound, unbound)
    };
    let expected = [
        (9, "010203ff"),
        (990, "040506ff"),
        (1000, "070809ff"),
        (1001, "0a0b0cff"),
    ]
    .map(|(record, rgba)| {
        (
            format!("catia:e5:face#{record}"),
            format!("catia:appearance:rgba#{rgba}"),
        )
    });
    assert_eq!(bind(&brep), (expected.to_vec(), 0));

    brep.extend(row(0x30, colors[0]));
    assert_eq!(bind(&brep), (Vec::new(), 5));
}

#[test]
fn population_face_colors_bind_each_transferred_standard_population() {
    let mut ir = population_model(&[6, 6]);
    assert_eq!(unbound_faces(&mut ir, &two_population_brep()), 0);
    assert_eq!(ir.model.appearance_bindings.len(), 12);
    let mut seen = std::collections::BTreeSet::new();
    for binding in &ir.model.appearance_bindings {
        let AppearanceTarget::Face(id) = &binding.target.entity else {
            panic!("population FBB rows bind to standard faces");
        };
        seen.insert(id.as_str().to_owned());
        if id.as_str().starts_with("catia:standard:population-1/") {
            assert!(binding.appearance.as_str().contains("d11a1fff"));
        } else {
            assert!(id.as_str().starts_with("catia:standard:face#"));
            assert!(binding.appearance.as_str().contains("d2d2ffff"));
        }
    }
    assert_eq!(seen.len(), 12);
}

#[test]
fn a_population_binds_its_rows_where_each_of_its_faces_has_one() {
    for (counts, bound, unbound) in [([6, 5], 11, 1), ([6, 7], 6, 6)] {
        let mut ir = population_model(&counts);
        assert_eq!(unbound_faces(&mut ir, &two_population_brep()), unbound);
        assert_eq!(ir.model.appearance_bindings.len(), bound);
    }
}

/// Instance 12 is the pin 10 inside the hinge 7. Instance 14 is inside a
/// component of another document.
#[test]
fn a_component_color_binds_to_the_occurrence_or_the_definition_of_its_record() {
    let data = displayed_stream(
        nested_frame(),
        &[
            (2, "VPAsm", &[0x23, 1, 1, 1, 0x80, 3]),
            (3, "VPAsm", &[0x21, 2, 2, 2, 1]),
            (5, "VPAsm", &[0x21, 3, 3, 3, 0]),
            (12, "VPAsm", &[0x21, 4, 4, 4, 1]),
            (14, "VPAsm", &[0x21, 5, 5, 5, 1]),
        ],
    );
    let root = cadmpeg_ir::ids::ProductDefinitionId::mint("catia:model:product-definition#root")
        .expect("identity grammar");
    let mut ir = CadIr::empty();
    let colors = crate::test_support::with_service_context(|ctx| {
        let native = CatiaNative::decode(&data);
        let named = NamedRecords::new(&data, &native);
        let displays = BlockDisplay::all(&native);
        let kind = crate::V5DocumentKind::CatProduct;
        let structure =
            crate::product::read(ctx, kind, &data, &named, &displays)?.expect("product structure");
        let targets = crate::product::ColorTargets::of(&structure, &root);
        bind_records(
            ctx,
            &mut ir,
            &mut Appearances::default(),
            &displays,
            (None, &[]),
            targets.as_ref(),
            &SelectedFaces::new(),
        )
    })
    .expect("bind the component colors");
    let stated = ir
        .model
        .appearance_bindings
        .iter()
        .map(|binding| {
            let object = match &binding.target.entity {
                AppearanceTarget::Definition(id) => id.as_str(),
                AppearanceTarget::Occurrence(id) => id.as_str(),
                _ => "",
            };
            (
                object,
                binding.target.path.as_ref().map(|path| path.0.len()),
                binding.precedence,
                binding.appearance.as_str().rsplit('#').next(),
            )
        })
        .collect::<Vec<_>>();
    let (outer, nearest) = (AppearancePrecedence::Outer, AppearancePrecedence::Nearest);
    assert_eq!(
        stated,
        [
            (root.as_str(), None, Some(outer), Some("01010180")),
            (
                "catia:product:occurrence#3",
                None,
                Some(outer),
                Some("020202ff")
            ),
            (
                "catia:product:occurrence#5",
                None,
                Some(nearest),
                Some("030303ff")
            ),
            (
                "catia:product:occurrence#10",
                Some(1),
                Some(outer),
                Some("040404ff")
            ),
            ("", None, None, Some("050505ff")),
        ]
    );
    assert_eq!((colors.components, colors.unresolved), (4, 1));
}
