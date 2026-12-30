// SPDX-License-Identifier: Apache-2.0
//! Names, visibility, colors and materials of bodies over synthetic parts.

use std::collections::BTreeMap;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::{Body, BodyKind, Color};
use cadmpeg_ir::{AnnotationBuilder, CadIr};

use super::{
    body_colors, body_name, body_visible, materials, places, state_bodies, state_materials,
    Lacking, Materials, Part, Place,
};
use crate::container::scene_tree::SceneTree;
use crate::face_family::FaceFamilies;
use crate::native::display::BlockDisplay;
use crate::native::material::{Described, Rendering, StoredDensity, StoredRendering};
use crate::native::named_records::NamedRecords;
use crate::native::CatiaNative;
use crate::object_graph::ModelingGraphScope;
use crate::test_support::test_face_family::face_families;
use crate::test_support::test_feature_tree::{
    display_value, displayed_part, DISPLAYED, VP_GLOBAL, VP_LINE, VP_MESH,
};
use crate::test_support::test_scene_tree::{
    build_rep95_leaf, face_starts, mds_from_body, scene_node,
};
use crate::test_support::with_service_context;

fn body(id: &str, kind: BodyKind) -> Body {
    Body::new(BodyId::mint(id.to_owned()).expect("id"), kind)
}

fn model(bodies: &[(&str, BodyKind)]) -> CadIr {
    let mut ir = CadIr::empty();
    ir.geometry
        .bodies
        .extend(bodies.iter().map(|(id, kind)| body(id, *kind)));
    ir
}

const POPULATIONS: [(&str, BodyKind); 2] = [
    ("catia:standard:body#0", BodyKind::Solid),
    ("catia:standard:population-1/body#0", BodyKind::Solid),
];

fn displayed_bodies(second_shown: bool) -> Vec<u8> {
    let leaf = |slot| build_rep95_leaf(slot, 2);
    let mut root = scene_node(
        2,
        true,
        &[
            scene_node(3, true, &[scene_node(5, true, &[leaf(100)])]),
            scene_node(8, second_shown, &[scene_node(6, true, &[leaf(200)])]),
        ],
    );
    root.extend(1.0_f32.to_le_bytes());
    mds_from_body(root)
}

fn with_places<T>(
    stream: &[u8],
    mds: Option<&[u8]>,
    ir: &CadIr,
    read: impl FnOnce(&Part<'_>, &[Place]) -> T,
) -> T {
    let native = CatiaNative::decode(stream);
    let displays = BlockDisplay::all(&native);
    let part = Part::read(&native, &displays, &ModelingGraphScope::Unscoped).expect("one part");
    let tree = mds.map(|mds| SceneTree::read(mds).expect("the tree has a reading"));
    let mut families = face_families(ir);
    families.population_starts = mds.map(face_starts).unwrap_or_default();
    let places = places(ir, tree.as_ref(), Some(&part), &families);
    read(&part, &places)
}

fn stated(
    stream: &[u8],
    mds: Option<&[u8]>,
    ir: &mut CadIr,
) -> Vec<(Option<String>, Option<bool>)> {
    let read = ir.clone();
    with_places(stream, mds, &read, |part, places| {
        with_service_context(|ctx| {
            state_bodies(ctx, ir, &mut AnnotationBuilder::default(), part, places)
        })
        .expect("the service profile admits the names");
    });
    ir.geometry
        .bodies
        .iter()
        .map(|body| (body.name.clone(), body.visible))
        .collect()
}

#[test]
fn a_body_has_the_name_of_its_set_or_else_of_its_imported_solid() {
    let mut ir = model(&POPULATIONS);
    let mds = displayed_bodies(true);
    let stream = displayed_part(None, &[]);
    let owners = with_places(&stream, Some(&mds), &ir, |_, places| {
        places.iter().map(|place| place.owner).collect::<Vec<_>>()
    });
    assert_eq!(owners, [Some(3), Some(8)]);
    assert_eq!(
        stated(&stream, Some(&mds), &mut ir),
        [
            (Some("Rotor".to_owned()), Some(true)),
            (Some("Import1".to_owned()), Some(true)),
        ]
    );
}

#[test]
fn a_body_below_a_hidden_node_is_hidden_and_keeps_its_name() {
    let mut ir = model(&POPULATIONS);
    assert_eq!(
        stated(
            &displayed_part(None, &[]),
            Some(&displayed_bodies(false)),
            &mut ir
        ),
        [
            (Some("Rotor".to_owned()), Some(true)),
            (Some("Import1".to_owned()), Some(false)),
        ]
    );
    assert_eq!(ir.geometry.bodies.len(), 2);
}

fn designed(stream: &[u8]) -> CadIr {
    let mut ir = model(&[("catia:e5:body#7", BodyKind::Solid)]);
    let native = CatiaNative::decode(stream);
    with_service_context(|ctx| {
        crate::design_v11::project(
            ctx,
            &mut ir,
            &native,
            &ModelingGraphScope::Unscoped,
            &crate::design_v11::Records {
                named: &NamedRecords::new(&[], &native),
                reports: &crate::naming_report::NamingReports::default(),
                elements: &std::collections::BTreeMap::new(),
                symbols: &std::collections::BTreeMap::new(),
                parameters: &[],
                programs: &[],
                table: None,
                constraints: &[],
                operations: &[],
                stale: &crate::design_v11::StaleRecords::default(),
            },
            &mut Vec::new(),
        )
    })
    .expect("the service profile admits the design");
    ir
}

#[test]
fn the_one_solid_is_the_main_body_where_no_other_set_is_displayed() {
    let hidden = [display_value(VP_GLOBAL, &[0x09])];
    let shown = [display_value(VP_GLOBAL, &[0x01])];
    for (properties, visible) in [(&hidden, false), (&shown, true)] {
        let stream = displayed_part(None, &[(3, properties)]);
        assert_eq!(
            stated(&stream, None, &mut designed(&stream)),
            [(Some("Rotor".to_owned()), Some(visible))]
        );
    }
    let stream = displayed_part(None, &[]);
    assert_eq!(
        stated(
            &stream,
            Some(&displayed_bodies(true)),
            &mut designed(&stream)
        ),
        [(None, None)]
    );
    let sheet = [("catia:e5:body#7", BodyKind::Sheet)];
    assert_eq!(stated(&stream, None, &mut model(&sheet)), [(None, None)]);
}

#[test]
fn a_body_outside_the_populations_is_in_the_one_set_that_is_displayed() {
    let mut root = scene_node(2, true, &[scene_node(7, true, &[build_rep95_leaf(100, 0)])]);
    root.extend(1.0_f32.to_le_bytes());
    let mds = mds_from_body(root);
    let stream = displayed_part(None, &[]);
    let mut ir = model(&[
        ("catia:e5:body#7", BodyKind::Sheet),
        ("catia:e5:body#8", BodyKind::Wire),
    ]);
    let owners = with_places(&stream, Some(&mds), &ir, |_, places| {
        places.iter().map(|place| place.owner).collect::<Vec<_>>()
    });
    assert_eq!(owners, [None, None]);
    assert_eq!(
        stated(&stream, Some(&mds), &mut ir),
        [(Some("Wall".to_owned()), Some(true)), (None, None)]
    );
}

#[test]
fn the_one_solid_is_the_one_body_with_a_result_where_the_main_body_has_none() {
    let stream = displayed_part(None, &[(8, &[display_value(VP_GLOBAL, &[0x09])])]);
    let mut ir = designed(&stream);
    ir.design
        .features
        .retain(|feature| !feature.id.as_str().ends_with("-0000000005"));
    assert_eq!(stated(&stream, None, &mut ir), [(None, Some(false))]);
}

#[test]
fn a_stated_name_and_a_hidden_state_hold() {
    let mut ir = model(&POPULATIONS);
    ir.geometry.bodies[0].name = Some("Stated".to_owned());
    ir.geometry.bodies[0].visible = Some(false);
    assert_eq!(
        stated(
            &displayed_part(None, &[]),
            Some(&displayed_bodies(true)),
            &mut ir
        )[0],
        (Some("Stated".to_owned()), Some(false))
    );
}

#[test]
fn a_record_is_hidden_with_the_set_that_holds_it() {
    let hidden = [display_value(VP_GLOBAL, &[0x09])];
    let unset = [display_value(VP_GLOBAL, &[0x08])];
    let ir = model(&[]);
    let states = |properties: &[(u32, &[Vec<u8>])]| {
        with_places(&displayed_part(None, properties), None, &ir, |part, _| {
            DISPLAYED.map(|entity| part.hidden(entity) == Some(true))
        })
    };
    let holds = |hidden: &[u32]| DISPLAYED.map(|entity| hidden.contains(&entity));
    assert_eq!(states(&[(7, &hidden)]), holds(&[7, 9]));
    assert_eq!(states(&[(7, &unset)]), holds(&[]));
    assert_eq!(states(&[(2, &hidden)]), holds(&[]));
}

#[test]
fn a_body_has_the_mesh_color_of_the_innermost_record_that_stores_one() {
    let mesh = |red| [display_value(VP_MESH, &[0x01, red, 2, 3])];
    let line = [display_value(VP_LINE, &[0x01, 9, 9, 9])];
    let ir = model(&POPULATIONS);
    let colors = |properties: &[(u32, &[Vec<u8>])]| {
        with_places(
            &displayed_part(None, properties),
            Some(&displayed_bodies(true)),
            &ir,
            body_colors,
        )
    };
    assert_eq!(
        colors(&[(2, &mesh(1)), (3, &mesh(3)), (5, &mesh(5)), (6, &line)]),
        [Some((5, [5, 2, 3, 0xff])), None]
    );
    assert_eq!(
        colors(&[(3, &mesh(3)), (8, &mesh(8))]),
        [Some((3, [3, 2, 3, 0xff])), Some((8, [8, 2, 3, 0xff]))]
    );
}

#[test]
fn a_material_belongs_to_the_part_or_to_the_bodies_of_its_set() {
    let ir = model(&POPULATIONS);
    let mds = displayed_bodies(true);
    for (owner, part_material, bodies, untransferred) in [
        (None, None, vec![], 1),
        (Some(2), Some("Steel"), vec![], 0),
        (Some(8), None, vec![(1, "Steel")], 0),
        (Some(7), None, vec![], 1),
    ] {
        let stream = displayed_part(owner, &[]);
        with_places(&stream, Some(&mds), &ir, |part, places| {
            assert_eq!(
                materials(part, places),
                Materials {
                    part: part_material,
                    bodies: bodies.into_iter().collect(),
                    untransferred,
                },
                "{owner:?}"
            );
        });
    }
}

#[test]
fn one_material_record_serves_each_target_of_its_name() {
    let mut ir = model(&POPULATIONS);
    let root = ProductDefinitionId::mint("catia:model:product-definition#root").expect("id");
    let density = PositiveReal::new(7.86e-6).expect("a density");
    let stated = Materials {
        part: Some("Steel"),
        bodies: [(0, "Wood"), (1, "Steel")].into_iter().collect(),
        untransferred: 0,
    };
    let look = Rendering {
        diffuse: Color::new(0.25, 0.5, 0.75, 1.0),
        properties: BTreeMap::new(),
        textured: true,
        unread: true,
    };
    let lacking = with_service_context(|ctx| {
        state_materials(
            ctx,
            &mut ir,
            root.clone(),
            &stated,
            &[
                (
                    "Steel",
                    Described {
                        density: StoredDensity::Stated(density),
                        rendering: StoredRendering::Stated(Box::new(look.clone())),
                    },
                ),
                (
                    "Wood",
                    Described {
                        density: StoredDensity::Unread,
                        rendering: StoredRendering::Unread,
                    },
                ),
            ]
            .into_iter()
            .collect(),
        )
    })
    .expect("the service profile admits the materials");
    assert_eq!(
        lacking,
        Lacking {
            density: 1,
            rendering: 1,
            values: 1,
            texture: 1,
        }
    );
    let [appearance] = ir.model.appearances.as_slice() else {
        panic!("one rendering");
    };
    assert_eq!(
        (appearance.name.as_deref(), appearance.base_color),
        (Some("Steel"), look.diffuse)
    );
    let [binding] = ir.model.appearance_bindings.as_slice() else {
        panic!("one binding");
    };
    assert_eq!(binding.appearance, appearance.id);
    assert_eq!(
        binding.target.entity,
        AppearanceTarget::Record {
            arena: cadmpeg_core::nonblank_literal!("physical_materials"),
            id: ir.model.physical_materials[0].id.clone().into(),
        }
    );
    let [steel, wood] = ir.model.physical_materials.as_slice() else {
        panic!("one record for each name");
    };
    assert_eq!(
        (steel.name.as_deref(), steel.density),
        (Some("Steel"), Some(density))
    );
    assert_eq!((wood.name.as_deref(), wood.density), (Some("Wood"), None));
    let targets = ir
        .model
        .mass_properties
        .iter()
        .map(|record| (record.target.entity.clone(), record.material.clone()))
        .collect::<Vec<_>>();
    let body = |index: usize| PhysicsTarget::Body {
        body: ir.geometry.bodies[index].id.clone(),
    };
    assert_eq!(
        targets,
        [
            (
                PhysicsTarget::Definition { definition: root },
                Some(steel.id.clone())
            ),
            (body(0), Some(wood.id.clone())),
            (body(1), Some(steel.id.clone())),
        ]
    );
}

#[test]
fn an_e5_body_uses_its_unique_allocation_end_scene_chain() {
    let rep = |allocation_end: u32| {
        let mut inner = vec![0x04, 0xfd, 0xff];
        inner.extend(1_u32.to_be_bytes());
        inner.extend([0; 21]);
        inner.extend(allocation_end.to_le_bytes());
        let mut span = vec![0x00, 0x95, u8::try_from(inner.len()).expect("short rep")];
        span.extend(inner);
        span
    };
    let mut root = scene_node(
        2,
        true,
        &[
            scene_node(3, true, &[scene_node(5, true, &[rep(40)])]),
            scene_node(8, false, &[scene_node(6, true, &[rep(300)])]),
        ],
    );
    root.extend(1.0_f32.to_le_bytes());
    let mds = mds_from_body(root);
    let stream = displayed_part(None, &[]);
    let ir = model(&[
        ("catia:e5:body#42", BodyKind::Solid),
        ("catia:e5:body#302", BodyKind::Solid),
    ]);
    let mut families = FaceFamilies::default();
    families.record_e5_allocation(ir.geometry.bodies[0].id.clone(), 40);
    families.record_e5_allocation(ir.geometry.bodies[1].id.clone(), 300);
    let tree = SceneTree::read(&mds).expect("scene tree");
    let native = CatiaNative::decode(&stream);
    let part = Part::read(&native, &[], &ModelingGraphScope::Unscoped);
    let found = places(&ir, Some(&tree), part.as_ref(), &families);
    assert_eq!(found[0].owner, Some(3));
    assert_eq!(found[1].owner, Some(8));
    assert_eq!(
        body_name(part.as_ref().expect("part"), &found[0]),
        Some("Rotor")
    );
    assert_eq!(
        body_name(part.as_ref().expect("part"), &found[1]),
        Some("Import1")
    );
    assert_eq!(
        body_visible(part.as_ref().expect("part"), &found[0]),
        Some(true)
    );
    assert_eq!(
        body_visible(part.as_ref().expect("part"), &found[1]),
        Some(false)
    );
}
