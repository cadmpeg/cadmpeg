// SPDX-License-Identifier: Apache-2.0
//! Where the components of a written assembly stand.

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::queries::placed::placed_instances;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions, ExternalDocument};
use cadmpeg_test_support::assembly::{part_definition, translation};
use cadmpeg_test_support::losses::charged_local;

use crate::FcstdCodec;

/// The box of a placed body, lower corner first, and whether it is shown.
type Placed = ([f64; 6], bool);

const SHOWN: bool = true;
const HIDDEN: bool = false;

/// The unit cube of the examples has an edge of 10 and a corner at the origin.
fn cube_at(x: f64, y: f64, z: f64) -> [f64; 6] {
    [x, y, z, x + 10.0, y + 10.0, z + 10.0]
}

/// The cylinder of the test support has radius 10, height 30, and the center
/// of its base at the origin.
fn cylinder_at(x: f64, y: f64, z: f64) -> [f64; 6] {
    [x - 10.0, y - 10.0, z, x + 10.0, y + 10.0, z + 30.0]
}

fn definition(key: &str) -> String {
    format!("test:model:product_definition#{key}")
}

/// A document with a cube, the body of `box`, and a cylinder, the body of
/// `pin`. The root `top` holds no body.
fn box_and_pin() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let cube = ir.geometry.bodies[0].id.clone();
    let pin = cadmpeg_test_support::solids::solid_cylinder().geometry;
    let cylinder = pin.bodies[0].id.clone();
    macro_rules! extend {
        ($($arena:ident),*) => {$(ir.geometry.$arena.extend(pin.$arena);)*};
    }
    extend!(
        bodies, regions, shells, faces, loops, coedges, edges, vertices, points, curves, surfaces
    );
    let part = |key: &str, bodies| {
        let mut part = part_definition(&definition(key), bodies);
        part.label = Some(key.to_owned());
        part
    };
    ir.model.product_definitions = vec![
        ProductDefinition::root(
            ProductDefinitionId::mint(definition("top")).unwrap(),
            ExternalDocument::default(),
        ),
        part("box", vec![cube]),
        part("pin", vec![cylinder]),
    ];
    ir
}

/// Places the definition `prototype` in the definition `owner`.
fn place<'ir>(
    ir: &'ir mut CadIr,
    key: &str,
    owner: &str,
    prototype: &str,
    transform: Transform,
) -> &'ir mut Occurrence {
    let id = OccurrenceId::mint(format!("test:model:occurrence#{key}")).unwrap();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|row| row.id.as_str() == definition(owner))
        .unwrap()
        .occurrences
        .push(id.clone());
    let prototype = ProductDefinitionId::mint(definition(prototype)).unwrap();
    ir.model
        .occurrences
        .push(Occurrence::new(id, prototype, Some(transform)));
    ir.model.occurrences.last_mut().unwrap()
}

fn write(ir: &CadIr) -> (Vec<u8>, ExportReport) {
    let mut bytes = Vec::new();
    let report = FcstdCodec
        .plan(EncodeInput::new(ir, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    (bytes, report)
}

fn read(bytes: Vec<u8>) -> CadIr {
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone()
}

fn placed(ir: &CadIr) -> Vec<Placed> {
    let boxes = cadmpeg_measure::body_boxes(ir).unwrap();
    let mut placed = placed_instances(ir, &mut |_| {})
        .map_err(|failure| failure.refusal.message())
        .unwrap()
        .into_iter()
        .map(|instance| {
            let instance = instance.or_as_held();
            let own = boxes
                .iter()
                .find(|row| row.body() == instance.body.as_str())
                .unwrap()
                .bbox()
                .measured()
                .unwrap()
                .value();
            let (low, high) = (own.min.get(), own.max.get());
            let mut bounds = [
                f64::INFINITY,
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for x in [low.x, high.x] {
                for y in [low.y, high.y] {
                    for z in [low.z, high.z] {
                        for (axis, row) in (instance.placement.or_from_origins())
                            .affine_rows()
                            .into_iter()
                            .enumerate()
                        {
                            let at = row[0] * x + row[1] * y + row[2] * z + row[3];
                            bounds[axis] = bounds[axis].min(at);
                            bounds[axis + 3] = bounds[axis + 3].max(at);
                        }
                    }
                }
            }
            let steps = instance
                .chain
                .iter()
                .map(|id| PathStep::new(StepRef::Occurrence((*id).clone())))
                .collect::<Vec<_>>();
            let shown = ir
                .effective_visibility(&InstanceTarget {
                    entity: AppearanceTarget::Body(instance.body.clone()),
                    path: (!steps.is_empty()).then_some(OccurrencePath(steps)),
                    state: None,
                })
                .unwrap();
            (bounds, shown)
        })
        .collect::<Vec<_>>();
    placed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    placed
}

/// `expected` is in the order of the lower corners.
#[track_caller]
fn assert_placed(ir: &CadIr, expected: &[Placed]) {
    let found = placed(ir);
    let agree = found.len() == expected.len()
        && found.iter().zip(expected).all(|(found, expected)| {
            found.1 == expected.1
                && (found.0.iter().zip(expected.0)).all(|(a, b)| (a - b).abs() < 1.0e-6)
        });
    assert!(agree, "found {found:?}, expected {expected:?}");
}

/// The bodies of `ir` stand at `expected`, and so do those of the document
/// written from it and of the document written from that one.
#[track_caller]
fn assert_written(ir: &CadIr, expected: &[Placed]) -> CadIr {
    assert_placed(ir, expected);
    let once = read(write(ir).0);
    assert_placed(&once, expected);
    let mut neutral = once.clone();
    neutral.native = cadmpeg_ir::Native::default();
    assert_placed(&read(write(&neutral).0), expected);
    once
}

/// The objects of `Document.xml` that no group holds, with the types that
/// stand in the 3D view.
fn top_objects(bytes: &[u8]) -> Vec<String> {
    let xml = member(bytes, "Document.xml");
    let document = roxmltree::Document::parse(&xml).unwrap();
    let held = document
        .descendants()
        .filter(|node| node.attribute("name") == Some("Group"))
        .flat_map(|group| group.descendants())
        .filter_map(|node| node.attribute("value"))
        .collect::<Vec<_>>();
    document
        .descendants()
        .filter(|node| node.has_tag_name("Object"))
        .filter(|node| {
            matches!(
                node.attribute("type"),
                Some("App::Part" | "App::Link" | "Part::Feature")
            )
        })
        .filter_map(|node| node.attribute("name"))
        .filter(|name| !held.contains(name))
        .map(str::to_owned)
        .collect()
}

fn member(bytes: &[u8], name: &str) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn each_component_stands_where_it_is_placed_and_nowhere_else() {
    let mut ir = box_and_pin();
    place(&mut ir, "box", "top", "box", Transform::identity());
    place(&mut ir, "pin", "top", "pin", translation(40.0, 0.0, 0.0));
    assert_written(
        &ir,
        &[
            (cube_at(0.0, 0.0, 0.0), SHOWN),
            (cylinder_at(40.0, 0.0, 0.0), SHOWN),
        ],
    );
    assert_eq!(top_objects(&write(&ir).0), ["Product0"]);
}

#[test]
fn a_part_placed_twice_is_one_part_and_a_link_to_it() {
    let mut ir = box_and_pin();
    let turned = Transform::affine([
        [0.0, -1.0, 0.0, 50.0],
        [1.0, 0.0, 0.0, 7.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    place(&mut ir, "first", "top", "box", translation(20.0, 0.0, 0.0));
    place(&mut ir, "second", "top", "box", turned);
    place(&mut ir, "pin", "top", "pin", translation(100.0, 0.0, 0.0));
    let written = assert_written(
        &ir,
        &[
            (cube_at(20.0, 0.0, 0.0), SHOWN),
            // The quarter turn takes the cube to x from -10 to 0.
            (cube_at(40.0, 7.0, 0.0), SHOWN),
            (cylinder_at(100.0, 0.0, 0.0), SHOWN),
        ],
    );
    assert_eq!(
        written.geometry.bodies.len(),
        2,
        "the second box is the first one again"
    );
}

#[test]
fn a_subassembly_placed_twice_shows_its_content_twice() {
    let mut ir = box_and_pin();
    ir.model
        .product_definitions
        .push(part_definition(&definition("unit"), Vec::new()));
    place(&mut ir, "low", "top", "unit", translation(0.0, 100.0, 0.0));
    place(&mut ir, "high", "top", "unit", translation(0.0, 0.0, 200.0));
    place(&mut ir, "box", "unit", "box", translation(1.0, 2.0, 3.0));
    place(&mut ir, "pin", "unit", "pin", translation(40.0, 0.0, 0.0));
    // The box also stands beside the unit that holds its first use.
    place(&mut ir, "loose", "top", "box", translation(-50.0, 0.0, 0.0));
    assert_written(
        &ir,
        &[
            (cube_at(-50.0, 0.0, 0.0), SHOWN),
            (cube_at(1.0, 2.0, 203.0), SHOWN),
            (cube_at(1.0, 102.0, 3.0), SHOWN),
            (cylinder_at(40.0, 0.0, 200.0), SHOWN),
            (cylinder_at(40.0, 100.0, 0.0), SHOWN),
        ],
    );
    assert_eq!(top_objects(&write(&ir).0), ["Product0"]);
}

#[test]
fn a_nested_override_moves_the_part_in_one_use_of_a_subassembly() {
    let mut ir = box_and_pin();
    ir.model
        .product_definitions
        .push(part_definition(&definition("unit"), Vec::new()));
    place(&mut ir, "low", "top", "unit", translation(0.0, 100.0, 0.0));
    place(&mut ir, "box", "unit", "box", translation(1.0, 2.0, 3.0));
    place(&mut ir, "pin", "unit", "pin", translation(40.0, 0.0, 0.0));
    let high = place(&mut ir, "high", "top", "unit", translation(0.0, 0.0, 200.0));
    high.overrides.push(NestedOverride {
        transform: Some(translation(-30.0, 0.0, 0.0)),
        ..NestedOverride::new(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            OccurrenceId::mint("test:model:occurrence#box").unwrap(),
        ))]))
    });

    let (bytes, _) = write(&ir);
    // The written document holds the two placements in two definitions, so
    // its paths differ from those of the source; the bodies stand as stated.
    assert_placed(
        &read(bytes),
        &[
            (cube_at(-30.0, 0.0, 200.0), SHOWN),
            (cube_at(1.0, 102.0, 3.0), SHOWN),
            (cylinder_at(40.0, 0.0, 200.0), SHOWN),
            (cylinder_at(40.0, 100.0, 0.0), SHOWN),
        ],
    );
}

/// `box` and `pin` in a `unit` that `top` places low and high, with `change`
/// stated by the high use on the occurrence `target` inside it. With
/// `own_box` the unit holds the cube itself in place of the occurrence `box`.
fn two_uses(own_box: bool, target: &str, change: NestedOverride) -> CadIr {
    let mut ir = box_and_pin();
    let cube = ir.model.product_definitions[1].bodies[0].clone();
    ir.model
        .product_definitions
        .push(part_definition(&definition("unit"), Vec::new()));
    place(&mut ir, "low", "top", "unit", translation(0.0, 100.0, 0.0));
    if own_box {
        ir.model.product_definitions.remove(1);
        ir.model.product_definitions[2].bodies = vec![cube];
    } else {
        place(&mut ir, "box", "unit", "box", translation(1.0, 2.0, 3.0));
    }
    place(&mut ir, "pin", "unit", "pin", translation(40.0, 0.0, 0.0));
    let high = place(&mut ir, "high", "top", "unit", translation(0.0, 0.0, 200.0));
    high.overrides.push(NestedOverride {
        path: OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            OccurrenceId::mint(format!("test:model:occurrence#{target}")).unwrap(),
        ))]),
        ..change
    });
    ir
}

fn change() -> NestedOverride {
    NestedOverride::new(OccurrencePath(Vec::new()))
}

fn assert_expansion_is_valid(ir: &CadIr) {
    let expanded = cadmpeg_ir::queries::instances::without_nested_overrides(ir).unwrap();
    let report = cadmpeg_check::validate::validate_neutral(&expanded).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn a_use_that_only_hides_a_part_is_written_with_the_part_hidden() {
    let ir = two_uses(
        false,
        "pin",
        NestedOverride {
            visible: Some(false),
            ..change()
        },
    );
    assert_expansion_is_valid(&ir);

    assert_placed(
        &read(write(&ir).0),
        &[
            (cube_at(1.0, 2.0, 203.0), SHOWN),
            (cube_at(1.0, 102.0, 3.0), SHOWN),
            (cylinder_at(40.0, 0.0, 200.0), HIDDEN),
            (cylinder_at(40.0, 100.0, 0.0), SHOWN),
        ],
    );
}

#[test]
fn a_moved_part_leaves_the_bodies_of_the_subassembly_in_one_definition() {
    let ir = two_uses(
        true,
        "pin",
        NestedOverride {
            transform: Some(translation(-30.0, 0.0, 0.0)),
            ..change()
        },
    );
    assert_expansion_is_valid(&ir);

    let decoded = read(write(&ir).0);

    assert_eq!(decoded.geometry.bodies.len(), ir.geometry.bodies.len());
    assert_placed(
        &decoded,
        &[
            (cylinder_at(-30.0, 0.0, 200.0), SHOWN),
            (cube_at(0.0, 0.0, 200.0), SHOWN),
            (cube_at(0.0, 100.0, 0.0), SHOWN),
            (cylinder_at(40.0, 100.0, 0.0), SHOWN),
        ],
    );
}

#[test]
fn the_bodies_that_no_use_shows_are_written_hidden() {
    use cadmpeg_ir::products::InstanceBodies;

    let mut ir = two_uses(
        true,
        "pin",
        NestedOverride {
            transform: Some(translation(-30.0, 0.0, 0.0)),
            ..change()
        },
    );
    ir.model
        .occurrences
        .retain(|occurrence| !occurrence.id.as_str().ends_with("#low"));
    ir.model.product_definitions[0]
        .occurrences
        .retain(|id| !id.as_str().ends_with("#low"));
    let high = ir.model.product_definitions[0].occurrences[0].clone();
    ir.model.product_definitions[0]
        .instance_bodies
        .push(InstanceBodies::new(OccurrencePath(vec![PathStep::new(
            StepRef::Occurrence(high),
        )])));
    assert_expansion_is_valid(&ir);

    let (bytes, report) = write(&ir);

    let omitted = charged_local(&report.losses, "writer.record-omitted");
    assert!(
        omitted.iter().all(|loss| !loss.contains("instance_bodies")),
        "{omitted:?}"
    );
    let decoded = read(bytes);
    let shown = cadmpeg_ir::display::DisplayIndex::of(&decoded);
    let visible = decoded
        .geometry
        .bodies
        .iter()
        .filter(|body| shown.is_shown(&body.id))
        .count();
    assert_eq!((decoded.geometry.bodies.len(), visible), (2, 1));
}

#[test]
fn a_hidden_occurrence_is_written_hidden_and_its_other_uses_are_shown() {
    for hidden in ["first", "second"] {
        let mut ir = box_and_pin();
        place(&mut ir, "first", "top", "box", Transform::identity());
        place(&mut ir, "second", "top", "box", translation(20.0, 0.0, 0.0));
        place(&mut ir, "pin", "top", "pin", translation(60.0, 0.0, 0.0));
        ir.model
            .occurrences
            .iter_mut()
            .find(|row| row.id.as_str().ends_with(hidden))
            .unwrap()
            .visible = Some(false);
        assert_written(
            &ir,
            &[
                (cube_at(0.0, 0.0, 0.0), hidden != "first"),
                (cube_at(20.0, 0.0, 0.0), hidden != "second"),
                (cylinder_at(60.0, 0.0, 0.0), SHOWN),
            ],
        );
    }
}

#[test]
fn a_part_whose_only_occurrence_is_hidden_is_written_hidden() {
    let mut ir = box_and_pin();
    place(&mut ir, "box", "top", "box", Transform::identity());
    place(&mut ir, "pin", "top", "pin", translation(40.0, 0.0, 0.0)).visible = Some(false);
    assert_written(
        &ir,
        &[
            (cube_at(0.0, 0.0, 0.0), SHOWN),
            (cylinder_at(40.0, 0.0, 0.0), HIDDEN),
        ],
    );
}

#[test]
fn a_suppressed_occurrence_leaves_the_part_to_the_next_one() {
    let mut ir = box_and_pin();
    place(&mut ir, "out", "top", "box", Transform::identity()).suppressed = Some(true);
    place(&mut ir, "in", "top", "box", translation(20.0, 0.0, 0.0));
    place(&mut ir, "pin", "top", "pin", translation(60.0, 0.0, 0.0)).suppressed = Some(true);
    assert_written(&ir, &[(cube_at(20.0, 0.0, 0.0), SHOWN)]);
}

#[test]
fn a_definition_that_nothing_places_is_written_at_the_top_with_a_loss() {
    let mut ir = box_and_pin();
    place(&mut ir, "box", "top", "box", translation(20.0, 0.0, 0.0));
    let (bytes, report) = write(&ir);
    assert_eq!(top_objects(&bytes), ["Product0", "Product2"]);
    assert_placed(
        &read(bytes),
        &[
            (cylinder_at(0.0, 0.0, 0.0), SHOWN),
            (cube_at(20.0, 0.0, 0.0), SHOWN),
        ],
    );
    let charged = charged_local(&report.losses, "definition.placed");
    assert_eq!(charged.len(), 1);
    assert!(charged[0].contains(&definition("pin")));
    assert!(!charged[0].contains(&definition("box")));
}

#[test]
fn a_plain_part_is_shown_once() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    let mut part = ProductDefinition::root(
        ProductDefinitionId::mint(definition("part")).unwrap(),
        ExternalDocument::default(),
    );
    part.bodies = vec![body];
    ir.model.product_definitions = vec![part];
    assert_written(&ir, &[(cube_at(0.0, 0.0, 0.0), SHOWN)]);
    assert!(charged_local(&write(&ir).1.losses, "definition.placed").is_empty());
}

/// The position and the quaternion that the placement `property` of `object`
/// stores.
fn stored_placement(document: &roxmltree::Document<'_>, object: &str, property: &str) -> [f64; 7] {
    let value = document
        .descendants()
        .filter(|node| node.has_tag_name("Object") && node.attribute("name") == Some(object))
        .flat_map(|node| node.descendants())
        .find(|node| node.has_tag_name("Property") && node.attribute("name") == Some(property))
        .and_then(|node| node.first_element_child())
        .unwrap_or_else(|| panic!("{object} stores no {property}"));
    ["Px", "Py", "Pz", "Q0", "Q1", "Q2", "Q3"]
        .map(|key| value.attribute(key).unwrap().parse().unwrap())
}

/// `FreeCAD` draws a link at `Placement` and computes its shape at
/// `LinkPlacement`. The reader of this crate prefers the second one, so a
/// round trip does not show that the first one is absent.
#[test]
fn a_link_stores_its_place_in_both_placement_properties() {
    let mut ir = box_and_pin();
    ir.model
        .product_definitions
        .push(part_definition(&definition("unit"), Vec::new()));
    // A quarter turn about Z has the quaternion (0, 0, sin 45, cos 45).
    let turned = Transform::affine([
        [0.0, -1.0, 0.0, 50.0],
        [1.0, 0.0, 0.0, 7.0],
        [0.0, 0.0, 1.0, 3.0],
    ])
    .unwrap();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    place(&mut ir, "first", "unit", "box", translation(20.0, 0.0, 0.0));
    place(&mut ir, "second", "unit", "box", turned);
    place(&mut ir, "low", "top", "unit", translation(0.0, 100.0, 0.0));
    place(&mut ir, "high", "top", "unit", translation(0.0, 0.0, 200.0));
    let xml = member(&write(&ir).0, "Document.xml");
    let document = roxmltree::Document::parse(&xml).unwrap();
    for (link, expected) in [
        ("Occurrence1", [50.0, 7.0, 3.0, 0.0, 0.0, half, half]),
        ("Occurrence3", [0.0, 0.0, 200.0, 0.0, 0.0, 0.0, 1.0]),
    ] {
        for property in ["Placement", "LinkPlacement"] {
            let found = stored_placement(&document, link, property);
            assert!(
                (found.iter().zip(expected)).all(|(a, b)| (a - b).abs() < 1.0e-12),
                "{link}.{property} is {found:?}, expected {expected:?}"
            );
        }
    }
}

#[test]
fn an_external_definition_that_nothing_places_is_not_reported_as_shown() {
    let mut ir = box_and_pin();
    place(&mut ir, "box", "top", "box", Transform::identity());
    place(&mut ir, "pin", "top", "pin", translation(40.0, 0.0, 0.0));
    let mut unread = part_definition(&definition("unread"), Vec::new());
    unread.storage = Storage::External(ExternalDocument::default());
    ir.model.product_definitions.push(unread);
    assert!(charged_local(&write(&ir).1.losses, "definition.placed").is_empty());
}

/// `FreeCAD` 1.1 hides each object that `GuiDocument.xml` does not name.
#[test]
fn the_gui_document_states_the_visibility_of_each_component() {
    let mut ir = box_and_pin();
    place(&mut ir, "first", "top", "box", Transform::identity());
    place(&mut ir, "second", "top", "box", translation(20.0, 0.0, 0.0)).visible = Some(false);
    let xml = member(&write(&ir).0, "GuiDocument.xml");
    let gui = roxmltree::Document::parse(&xml).unwrap();
    let data = gui
        .descendants()
        .find(|node| node.has_tag_name("ViewProviderData"))
        .unwrap();
    let mut shown = data
        .children()
        .filter(|node| node.has_tag_name("ViewProvider"))
        .map(|provider| {
            let flag = provider
                .descendants()
                .find(|node| node.attribute("name") == Some("Visibility"))
                .and_then(|property| property.first_element_child())
                .and_then(|flag| flag.attribute("value"));
            (provider.attribute("name").unwrap(), flag.unwrap())
        })
        .collect::<Vec<_>>();
    shown.sort_unstable();
    assert_eq!(
        data.attribute("Count"),
        Some(shown.len().to_string().as_str())
    );
    assert_eq!(
        shown,
        [
            ("Body0", "true"),
            ("Body1", "true"),
            ("Occurrence1", "false"),
            ("Product0", "true"),
            ("Product1", "true"),
            ("Product2", "true"),
        ]
    );
}

/// A cycle of definitions has no top, and `FreeCAD` holds no group inside
/// itself.
#[test]
fn definitions_that_place_each_other_are_not_written_as_groups_in_a_cycle() {
    let mut ir = box_and_pin();
    place(&mut ir, "pin", "box", "pin", translation(40.0, 0.0, 0.0));
    place(&mut ir, "box", "pin", "box", translation(0.0, 40.0, 0.0));
    assert_eq!(top_objects(&write(&ir).0), ["Product0", "Product1"]);
}

/// Per-instance body overrides cannot be written as plain `FreeCAD` links, so
/// the export report names them in a loss.
#[test]
fn instance_body_overrides_are_named_in_export_losses() {
    use cadmpeg_ir::products::InstanceBodies;

    let mut ir = box_and_pin();
    let body = ir.model.product_definitions[1].bodies[0].clone();
    place(&mut ir, "box", "top", "box", translation(0.0, 0.0, 0.0));
    let occ_id = ir.model.occurrences[0].id.clone();
    let path = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occ_id))]);
    ir.model.product_definitions[0]
        .instance_bodies
        .push(InstanceBodies {
            bodies: vec![body],
            ..InstanceBodies::new(path)
        });
    let (_, report) = write(&ir);
    assert!(
        report.losses.iter().any(|loss| loss
            .message
            .contains("per-instance body overrides (instance_bodies)")),
        "expected instance_bodies loss, got: {:?}",
        report.losses
    );
}
