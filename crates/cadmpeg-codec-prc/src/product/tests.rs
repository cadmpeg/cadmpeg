// SPDX-License-Identifier: Apache-2.0
//! The product structure as the decoder states it, from streams written bit by
//! bit.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{Body, BodyKind};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::PrcLossCode;
use crate::model::common::prc_type;
use crate::product::{
    add_layers, apply_view_nodes, attach_meshes, complete_root, node_path, Channels, ItemBinding,
    NodeTarget, ProductTree, ViewNode,
};
use crate::test_writer::{BitWriter, PrcFixtureBuilder};
use crate::PrcCodec;

const UUID: [u32; 4] = [0x0102_0304, 0x0506_0708, 0x0000_0002, 0xA5A5_5A5A];
const SHOW: u16 = 0x0001;
const REMOVED: u16 = 0x2000;

/// A representation item of a part.
enum Item {
    Points {
        name: &'static str,
        uid: u32,
        bits: u16,
        system: u32,
        points: &'static [[f64; 3]],
    },
    Set {
        name: &'static str,
        uid: u32,
        bits: u16,
        items: Vec<Item>,
    },
    Direction {
        name: &'static str,
        uid: u32,
    },
    Brep {
        name: &'static str,
        uid: u32,
        context: u32,
        body: u32,
    },
    /// An exact model that states neither a body nor a mesh.
    Empty {
        uid: u32,
    },
}

struct Part {
    name: &'static str,
    uid: u32,
    items: Vec<Item>,
}

#[derive(Default)]
struct Product {
    name: &'static str,
    uid: u32,
    layer: u32,
    part: u32,
    prototype: u32,
    children: Vec<u32>,
    behavior: i8,
    flags: i8,
    unit_from_cad: Option<f64>,
    translation: Option<[f64; 3]>,
    /// `(behavior bits, coordinate system, entity type, unique id)`.
    references: Vec<(u16, u32, u32, u32)>,
    /// Layers of one active inclusive display filter.
    layers: Option<Vec<u32>>,
    attributes: Vec<(&'static str, f64)>,
    /// Title of one attribute that holds a 64-bit timestamp.
    long_time: Option<&'static str>,
    /// Whether the display filter also names an entity.
    filtered_entity: bool,
}

fn write_item(w: &mut BitWriter, cur: &mut String, item: &Item) {
    match item {
        Item::Points {
            name,
            uid,
            bits,
            system,
            points,
        } => {
            w.write_u32(prc_type::RI_POINT_SET);
            w.write_base_with_graphics(name, *uid, 0, 0, *bits, cur);
            w.write_u32(*system);
            w.write_u32(0);
            w.write_u32(u32::try_from(points.len()).expect("count"));
            for point in *points {
                w.write_vec3(*point);
            }
        }
        Item::Set {
            name,
            uid,
            bits,
            items,
        } => {
            w.write_u32(prc_type::RI_SET);
            w.write_base_with_graphics(name, *uid, 0, 0, *bits, cur);
            w.write_u32(0);
            w.write_u32(0);
            w.write_u32(u32::try_from(items.len()).expect("count"));
            for item in items {
                write_item(w, cur, item);
            }
        }
        Item::Direction { name, uid } => {
            w.write_u32(prc_type::RI_DIRECTION);
            w.write_base_with_graphics(name, *uid, 0, 0, SHOW, cur);
            w.write_u32(0);
            w.write_u32(0);
            w.write_bool(false);
            w.write_vec3([0.0, 0.0, 1.0]);
        }
        Item::Brep {
            name,
            uid,
            context,
            body,
        } => {
            w.write_u32(prc_type::RI_BREP_MODEL);
            w.write_base_with_graphics(name, *uid, 0, 0, SHOW, cur);
            w.write_u32(0);
            w.write_u32(0);
            w.write_bool(true);
            w.write_u32(*context);
            w.write_u32(*body);
            w.write_bool(false);
        }
        Item::Empty { uid } => {
            w.write_u32(prc_type::RI_BREP_MODEL);
            w.write_base_with_graphics("", *uid, 0, 0, SHOW, cur);
            w.write_u32(0);
            w.write_u32(0);
            w.write_bool(false);
            w.write_bool(false);
        }
    }
    w.write_user_data(&[]);
}

fn write_translation(w: &mut BitWriter, translation: [f64; 3]) {
    w.write_u32(prc_type::MISC_CARTESIAN_TRANSFORMATION);
    w.write_u8(0x01);
    w.write_vec3(translation);
}

fn write_product(w: &mut BitWriter, cur: &mut String, product: &Product) {
    w.write_u32(prc_type::ASM_PRODUCT_OCCURRENCE);
    let attributes = product.attributes.len() + usize::from(product.long_time.is_some());
    w.write_u32(u32::try_from(attributes).expect("count"));
    for (title, value) in &product.attributes {
        w.write_u32(prc_type::MISC_ATTRIBUTE);
        w.write_bool(false);
        w.write_string(title);
        w.write_u32(1);
        w.write_bool(false);
        w.write_string("");
        w.write_u32(2);
        w.write_double(*value);
    }
    if let Some(title) = product.long_time {
        w.write_u32(prc_type::MISC_ATTRIBUTE);
        w.write_bool(false);
        w.write_string(title);
        w.write_u32(1);
        w.write_bool(false);
        w.write_string("");
        w.write_u32(5);
        w.write_i32(1);
        w.write_u32(2);
    }
    w.write_name(product.name, cur);
    w.write_u32(0);
    w.write_u32(0);
    w.write_u32(product.uid);
    w.write_bool(false);
    w.write_u32(product.layer);
    w.write_u32(0);
    w.write_u16_le(SHOW);

    w.write_u32(product.part);
    w.write_u32(product.prototype);
    if product.prototype != 0 {
        w.write_bool(true);
    }
    w.write_u32(0);
    w.write_u32(u32::try_from(product.children.len()).expect("count"));
    for child in &product.children {
        w.write_u32(*child);
    }
    w.write_i8(product.behavior);
    w.write_bool(product.unit_from_cad.is_some());
    w.write_double(product.unit_from_cad.unwrap_or(1.0));
    w.write_i8(product.flags);
    w.write_i32(0);
    w.write_bool(product.translation.is_some());
    if let Some(translation) = product.translation {
        write_translation(w, translation);
    }
    w.write_u32(u32::try_from(product.references.len()).expect("count"));
    for reference in &product.references {
        write_reference(w, cur, *reference);
    }
    for _ in 0..5 {
        w.write_u32(0);
    }
    w.write_bool(false);
    w.write_u32(u32::from(product.layers.is_some()));
    if let Some(layers) = &product.layers {
        w.write_u32(prc_type::ASM_FILTER);
        w.write_content_prc_ref_base("", 0, cur);
        w.write_bool(true);
        w.write_bool(true);
        w.write_u32(u32::try_from(layers.len()).expect("count"));
        for layer in layers {
            w.write_u32(*layer);
        }
        w.write_bool(false);
        w.write_u32(u32::from(product.filtered_entity));
        if product.filtered_entity {
            write_reference(w, cur, (SHOW, 0, prc_type::RI_POINT_SET, 1));
        }
        w.write_user_data(&[]);
    }
    w.write_u32(0);
    w.write_user_data(&[]);
}

fn write_reference(w: &mut BitWriter, cur: &mut String, reference: (u16, u32, u32, u32)) {
    let (bits, system, target_type, uid) = reference;
    w.write_u32(prc_type::MISC_ENTITY_REFERENCE);
    w.write_base_with_graphics("", 0, 0, 0, bits, cur);
    w.write_u32(system);
    w.write_bool(true);
    w.write_u32(prc_type::MISC_REFERENCE_ON_PRC_BASE);
    w.write_u32(target_type);
    w.write_bool(true);
    w.write_u32(uid);
    w.write_user_data(&[]);
}

/// A stream whose model file takes the last product as its root.
fn stream(parts: &[Part], products: &[Product], systems: &[[f64; 3]]) -> Vec<u8> {
    let root = u32::try_from(products.len()).expect("count");
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_TREE);
    w.write_content_prc_base("", &mut cur);
    w.write_u32(u32::try_from(parts.len()).expect("count"));
    for part in parts {
        w.write_u32(prc_type::ASM_PART_DEFINITION);
        w.write_base_with_graphics(part.name, part.uid, 0, 0, SHOW, &mut cur);
        w.write_vec3([0.0; 3]);
        w.write_vec3([1.0; 3]);
        w.write_u32(u32::try_from(part.items.len()).expect("count"));
        for item in &part.items {
            write_item(&mut w, &mut cur, item);
        }
        for _ in 0..5 {
            w.write_u32(0);
        }
        w.write_user_data(&[]);
    }
    w.write_u32(root);
    for product in products {
        write_product(&mut w, &mut cur, product);
    }
    w.write_u32(prc_type::ASM_FILE_STRUCTURE);
    w.write_content_prc_base("", &mut cur);
    w.write_u32(root + 1);
    w.write_u32(root);
    w.write_user_data(&[]);

    let mut fixture = PrcFixtureBuilder::new(8137, 8137, "Model");
    fixture.tree = w.finish_zlib();
    fixture.model_file =
        crate::test_writer::build_model_file("Model", 1.0, UUID, 1, &[(root, true)]);
    if !systems.is_empty() {
        fixture.globals = globals(systems);
    }
    fixture.build()
}

fn globals(systems: &[[f64; 3]]) -> Vec<u8> {
    let mut w = BitWriter::new();
    let mut cur = String::new();
    w.write_u32(0);
    w.write_u32(prc_type::ASM_FILE_STRUCTURE_GLOBALS);
    w.write_content_prc_base("", &mut cur);
    w.write_u32(0);
    w.write_double(0.001);
    w.write_double(40.0);
    w.write_string("");
    for _ in 0..8 {
        w.write_u32(0);
    }
    w.write_u32(u32::try_from(systems.len()).expect("count"));
    for system in systems {
        w.write_u32(prc_type::RI_COORDINATE_SYSTEM);
        w.write_base_with_graphics("", 0, 0, 0, SHOW, &mut cur);
        w.write_u32(0);
        w.write_u32(0);
        write_translation(&mut w, *system);
        w.write_user_data(&[]);
    }
    w.write_user_data(&[]);
    w.finish_zlib()
}

fn decode(bytes: &[u8]) -> DecodeResult {
    PrcCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn has_loss(result: &DecodeResult, code: PrcLossCode) -> bool {
    result.report().losses.iter().any(|note| code.matches(note))
}

fn occurrences<'a>(result: &'a DecodeResult, name: &str) -> Vec<&'a Occurrence> {
    result
        .ir()
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.name.as_deref() == Some(name))
        .collect()
}

fn definition<'a>(result: &'a DecodeResult, name: &str) -> &'a ProductDefinition {
    result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.source_name.as_deref() == Some(name))
        .expect("definition")
}

fn translation(occurrence: &Occurrence) -> [f64; 3] {
    let rows = occurrence.transform.expect("transform").affine_rows();
    [rows[0][3], rows[1][3], rows[2][3]]
}

fn close(found: [f64; 3], expected: [f64; 3]) -> bool {
    found
        .iter()
        .zip(expected)
        .all(|(a, b)| (a - b).abs() < 1.0e-9)
}

fn points(name: &'static str, uid: u32, bits: u16, system: u32) -> Item {
    Item::Points {
        name,
        uid,
        bits,
        system,
        points: &[[1.0, 0.0, 0.0]],
    }
}

fn part(items: Vec<Item>) -> Part {
    Part {
        name: "Part",
        uid: 7,
        items,
    }
}

/// A part placed twice by sons of the root; son indices count from zero.
fn assembly(first: Product, second: Product, root: Product, parts: &[Part]) -> Vec<u8> {
    stream(
        parts,
        &[
            first,
            second,
            Product {
                children: vec![0, 1],
                uid: 30,
                name: "Root",
                ..root
            },
        ],
        &[],
    )
}

fn placed(name: &'static str, uid: u32) -> Product {
    Product {
        name,
        uid,
        part: 1,
        ..Product::default()
    }
}

#[test]
fn sons_share_one_part_definition_and_keep_their_placements() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let bytes = assembly(
        Product {
            translation: Some([10.0, 0.0, 0.0]),
            ..placed("A", 10)
        },
        Product {
            translation: Some([0.0, 20.0, 0.0]),
            ..placed("B", 20)
        },
        Product::default(),
        &parts,
    );
    let result = decode(&bytes);

    let a = occurrences(&result, "A")[0];
    let b = occurrences(&result, "B")[0];
    assert!(close(translation(a), [10.0, 0.0, 0.0]));
    assert!(close(translation(b), [0.0, 20.0, 0.0]));
    assert_eq!(a.prototype, b.prototype);
    assert_eq!(result.ir().model.point_clouds.len(), 1);
    assert_eq!(definition(&result, "Root").occurrences.len(), 2);
    let report = cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn a_prototype_gives_name_part_and_placement_the_instance_does_not_state() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let prototype = Product {
        name: "Proto",
        translation: Some([1.0, 0.0, 0.0]),
        ..placed("Proto", 10)
    };
    let instance = Product {
        uid: 20,
        prototype: 1,
        translation: Some([5.0, 0.0, 0.0]),
        ..Product::default()
    };
    let bare = Product {
        uid: 21,
        prototype: 1,
        ..Product::default()
    };
    let root = Product {
        name: "Root",
        uid: 30,
        children: vec![1, 2],
        ..Product::default()
    };
    let result = decode(&stream(&parts, &[prototype, instance, bare, root], &[]));

    let sons = occurrences(&result, "Proto");
    assert_eq!(sons.len(), 2);
    assert!(close(translation(sons[0]), [5.0, 0.0, 0.0]));
    assert!(close(translation(sons[1]), [1.0, 0.0, 0.0]));
}

#[test]
fn an_item_with_a_local_system_is_placed_below_its_part() {
    let parts = [part(vec![points("P", 1, SHOW, 1)])];
    let bytes = stream(&parts, &[placed("Root", 10)], &[[0.0, 3.0, 0.0]]);
    let result = decode(&bytes);

    let cloud = &result.ir().model.point_clouds[0];
    let point = cloud.positions[0].get();
    assert!(close([point.x, point.y, point.z], [1.0, 3.0, 0.0]));
}

#[test]
fn the_cad_unit_of_an_occurrence_scales_lengths_when_the_model_file_states_none() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let son = Product {
        translation: Some([1.0, 0.0, 0.0]),
        unit_from_cad: Some(25.4),
        ..placed("A", 10)
    };
    let root = Product {
        name: "Root",
        uid: 30,
        children: vec![0],
        ..Product::default()
    };
    let result = decode(&stream(&parts, &[son, root], &[]));

    assert!(close(
        translation(occurrences(&result, "A")[0]),
        [25.4, 0.0, 0.0]
    ));
    assert!(!has_loss(&result, PrcLossCode::TreeUnitUnstated));
    let unstated = decode(&stream(&parts, &[placed("Root", 10)], &[]));
    assert!(has_loss(&unstated, PrcLossCode::TreeUnitUnstated));
}

#[test]
fn suppressed_views_and_other_configurations_are_hidden_not_dropped() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let son = |name, uid, behavior, flags| Product {
        behavior,
        flags,
        ..placed(name, uid)
    };
    let products = [
        son("Suppressed", 1, 0x01, 0),
        son("Other", 2, 0, 0x08),
        son("Default", 3, 0, 0x08 | 0x01),
        son("View", 4, 0, 0x10),
        son("Plain", 5, 0, 0),
        Product {
            name: "Root",
            uid: 30,
            children: vec![0, 1, 2, 3, 4],
            ..Product::default()
        },
    ];
    let result = decode(&stream(&parts, &products, &[]));

    let visible = |name| occurrences(&result, name)[0].visible;
    assert_eq!(visible("Suppressed"), Some(false));
    assert_eq!(occurrences(&result, "Suppressed")[0].suppressed, Some(true));
    assert_eq!(visible("Other"), Some(false));
    assert_eq!(visible("Default"), Some(true));
    assert_eq!(visible("View"), Some(false));
    assert_eq!(visible("Plain"), Some(true));
    assert_eq!(result.ir().model.point_clouds[0].visible, Some(true));
}

#[test]
fn a_reference_of_an_ancestor_hides_one_instance_and_removes_an_item() {
    let parts = [part(vec![
        points("Kept", 1, SHOW, 0),
        points("Gone", 2, SHOW, 0),
    ])];
    let bytes = assembly(
        placed("A", 10),
        placed("B", 20),
        Product {
            references: vec![
                (0, 0, prc_type::ASM_PRODUCT_OCCURRENCE, 20),
                (REMOVED | SHOW, 0, prc_type::RI_POINT_SET, 2),
            ],
            ..Product::default()
        },
        &parts,
    );
    let result = decode(&bytes);

    assert_eq!(occurrences(&result, "A")[0].visible, Some(true));
    assert_eq!(occurrences(&result, "B")[0].visible, Some(false));
    let cloud = |name: &str| {
        result
            .ir()
            .model
            .point_clouds
            .iter()
            .find(|cloud| cloud.name.as_ref().is_some_and(|n| n.as_str() == name))
            .expect("cloud")
    };
    assert_eq!(cloud("Kept").visible, Some(true));
    assert_eq!(cloud("Gone").visible, Some(false));
}

#[test]
fn a_layer_filter_hides_what_is_on_other_layers() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let bytes = assembly(
        Product {
            layer: 1,
            ..placed("Kept", 10)
        },
        Product {
            layer: 3,
            ..placed("Out", 20)
        },
        Product {
            layers: Some(vec![0]),
            ..Product::default()
        },
        &parts,
    );
    let result = decode(&bytes);

    assert_eq!(occurrences(&result, "Kept")[0].visible, Some(true));
    assert_eq!(occurrences(&result, "Out")[0].visible, Some(false));
}

#[test]
fn hidden_sets_hide_their_items_and_construction_items_become_attributes() {
    let parts = [part(vec![
        Item::Set {
            name: "S",
            uid: 3,
            bits: SHOW | 0x0002,
            items: vec![points("Inside", 1, 0, 0)],
        },
        Item::Set {
            name: "H",
            uid: 4,
            bits: 0x0002,
            items: vec![points("Hidden", 2, SHOW, 0)],
        },
        Item::Direction { name: "D", uid: 5 },
    ])];
    let result = decode(&stream(&parts, &[placed("Root", 10)], &[]));

    let visible: Vec<_> = result
        .ir()
        .model
        .point_clouds
        .iter()
        .map(|cloud| cloud.visible)
        .collect();
    assert_eq!(visible, [Some(true), Some(false)]);
    assert!(has_loss(
        &result,
        PrcLossCode::TreeConstructionItemNotGeometry
    ));
    assert!(result
        .ir()
        .model
        .attributes
        .iter()
        .any(|attribute| attribute.name == "prc.construction.direction"));
}

#[test]
fn known_attribute_titles_state_the_volume_of_the_definition() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let son = Product {
        attributes: vec![("NX_Volume", 12.5)],
        ..placed("A", 10)
    };
    let result = decode(&stream(&parts, &[son], &[]));

    assert_eq!(result.ir().model.declared_measures.len(), 1);
    assert!(result.ir().model.attributes.iter().any(|attribute| {
        attribute.name == "NX_Volume"
            && matches!(
                attribute.target.current(),
                Some(AttributeTarget::Occurrence(_))
            )
            && matches!(
                attribute.values.first(),
                Some(Some(AttributeValue::Float(_)))
            )
    }));
}

#[test]
fn self_referencing_sons_and_prototypes_end_with_a_loss() {
    let son = Product {
        name: "Loop",
        uid: 1,
        children: vec![0],
        ..Product::default()
    };
    let result = decode(&stream(&[], &[son], &[]));
    assert!(has_loss(&result, PrcLossCode::TreeReferenceCycle));

    let prototype = Product {
        name: "Twin",
        uid: 1,
        prototype: 1,
        ..Product::default()
    };
    let result = decode(&stream(&[], &[prototype], &[]));
    assert!(has_loss(&result, PrcLossCode::TreeReferenceCycle));

    let dangling = Product {
        name: "Root",
        uid: 1,
        children: vec![9],
        part: 4,
        ..Product::default()
    };
    let result = decode(&stream(&[], &[dangling], &[]));
    assert!(has_loss(&result, PrcLossCode::TreeReferenceUnresolved));
}

#[test]
fn the_default_pdf_view_hides_the_nodes_it_names() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let bytes = assembly(placed("A", 10), placed("B", 20), Product::default(), &parts);
    let reference = node_path::encode_reference(UUID, prc_type::ASM_PRODUCT_OCCURRENCE, 20);
    let node = node_path::occurrence_node_name("B", &reference);

    let mut pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
    pdf.extend_from_slice(
        format!(
            "3 0 obj\n<< /Type /3D /Subtype /PRC /VA [5 0 R] /Length {} >>\nstream\n",
            bytes.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&bytes);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    pdf.extend_from_slice(
        b"4 0 obj\n<< /Type /Annot /Subtype /3D /3DD 3 0 R /3DV 5 0 R >>\nendobj\n",
    );
    pdf.extend_from_slice(
        format!(
            "5 0 obj\n<< /Type /3DView /XN (Default) /NA [<< /Type /3DNode /N ({node}) /V false >>] >>\nendobj\n%%EOF\n"
        )
        .as_bytes(),
    );
    let result = decode(&pdf);

    assert_eq!(occurrences(&result, "A")[0].visible, Some(true));
    assert_eq!(occurrences(&result, "B")[0].visible, Some(false));
}

#[test]
fn the_default_pdf_view_sets_the_state_of_an_item_that_is_only_a_mesh() {
    let definition = ProductDefinitionId::mint("test:model:product-definition#p").expect("id");
    let id = TessellationId::mint("test:mesh:tessellation#m").expect("id");
    let node = node_path::item_node_name("M", "0a", "0b");
    let identifier = node_path::identifier_of(&node)
        .expect("identifier")
        .to_owned();
    let points = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
    ];
    let triangles =
        TessellationMesh::from_list_lanes(points, vec![[0, 1, 2]], None).expect("triangle");
    let mesh = Tessellation::new(id.clone(), triangles, Vec::new()).expect("mesh");

    for stored in [true, false] {
        let mut tree = ProductTree {
            items: vec![ItemBinding {
                definition: definition.clone(),
                name: None,
                visible: stored,
                body: None,
                mesh: Some((id.clone(), id.clone())),
                channels: Channels::default(),
                entry: None,
                exact: None,
            }],
            nodes: [(identifier.clone(), (node.clone(), NodeTarget::Item(0)))].into(),
            ..ProductTree::default()
        };
        let mut ir = CadIr::empty();
        let arena = DecodeArena::new();
        let ctx =
            DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
        attach_meshes(&ctx, &mut ir, &tree, [(id.clone(), mesh.clone())].into()).expect("attach");
        let mut losses = Vec::new();

        let view = ViewNode {
            name: &node,
            visible: !stored,
        };
        apply_view_nodes(&mut ir, &mut tree, [view], &mut losses);

        assert!(matches!(
            ir.model.tessellations[0].of,
            Meshed::Definition { visible: Some(state), .. } if state != stored
        ));
        assert!(losses.is_empty());
    }
}

#[test]
fn a_layer_holds_the_items_of_its_number() {
    let item = |name: &str| PresentationItem::Occurrence {
        occurrence: OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("id"),
    };
    // The stored index of the second layer is 3.
    let tree = ProductTree {
        layered: vec![(3, item("a")), (3, item("b")), (1, item("c"))],
        ..ProductTree::default()
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).expect("context");
    let mut ir = CadIr::empty();

    add_layers(&ctx, &mut ir, 0, &tree).expect("layers");

    let layers = &ir.model.presentation_layers;
    assert_eq!(layers.len(), 2);
    assert_eq!(layers[0].name, "Layer 0");
    assert_eq!(layers[1].name, "Layer 2");
    assert_eq!(layers[1].items.len(), 2);
}

#[test]
fn a_mesh_shown_twice_is_repeated_under_each_identity() {
    let id = |key: &str| TessellationId::mint(format!("test:mesh:tessellation#{key}")).expect("id");
    let definition = ProductDefinitionId::mint("test:model:product-definition#p").expect("id");
    let binding = |use_: &str| ItemBinding {
        definition: definition.clone(),
        name: None,
        visible: false,
        body: None,
        mesh: Some((id("source"), id(use_))),
        channels: Channels::default(),
        entry: None,
        exact: None,
    };
    let tree = ProductTree {
        items: vec![binding("source"), binding("second")],
        ..ProductTree::default()
    };
    let mesh = |key: &str| {
        let points = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ];
        let triangles =
            TessellationMesh::from_list_lanes(points, vec![[0, 1, 2]], None).expect("triangle");
        Tessellation::new(id(key), triangles, Vec::new()).expect("mesh")
    };
    let meshes = [(id("source"), mesh("source")), (id("other"), mesh("other"))];
    let mut ir = CadIr::empty();

    let arena = DecodeArena::new();
    let ctx =
        DecodeContext::for_loaded_input(&arena, &DecodePolicy::default(), 0).expect("context");
    let unused = attach_meshes(&ctx, &mut ir, &tree, meshes.into_iter().collect()).expect("attach");

    assert_eq!(unused, [mesh("other")]);
    let attached: Vec<_> = ir
        .model
        .tessellations
        .iter()
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(attached, [id("source"), id("second")]);
    assert!(ir.model.tessellations.iter().all(|t| matches!(
        &t.of,
        Meshed::Definition { definition: owner, visible: Some(false), .. } if *owner == definition
    )));
}

#[test]
fn the_streams_of_a_pdf_stand_below_one_document_root() {
    let parts = [part(vec![points("P", 1, SHOW, 0)])];
    let bytes = stream(&parts, &[placed("Root", 10)], &[]);
    let mut pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
    for object in [3, 4] {
        pdf.extend_from_slice(
            format!(
                "{object} 0 obj\n<< /Type /3D /Subtype /PRC /Length {} >>\nstream\n",
                bytes.len()
            )
            .as_bytes(),
        );
        pdf.extend_from_slice(&bytes);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
    }
    pdf.extend_from_slice(b"%%EOF\n");
    let result = decode(&pdf);

    let definitions = &result.ir().model.product_definitions;
    assert_eq!(definitions.iter().filter(|d| d.is_root()).count(), 1);
    assert_eq!(occurrences(&result, "Root").len(), 2);
    let report = cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate");
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn an_exact_reference_to_a_body_the_geometry_does_not_hold_is_reported() {
    let parts = [part(vec![Item::Brep {
        name: "B",
        uid: 1,
        context: 1,
        body: 1,
    }])];
    let root = Product {
        name: "Root",
        part: 1,
        ..Product::default()
    };
    let result = decode(&stream(&parts, &[root], &[]));
    assert!(has_loss(&result, PrcLossCode::TreeReferenceUnresolved));
}

#[test]
fn a_loss_that_repeats_for_each_placement_is_one_note_with_a_count() {
    let lost = |name, uid| Product {
        part: 9,
        ..placed(name, uid)
    };
    let bytes = assembly(lost("A", 10), lost("B", 20), Product::default(), &[]);
    let result = decode(&bytes);

    let notes: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|note| PrcLossCode::TreeReferenceUnresolved.matches(note))
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].count, Some(2));
}

#[test]
fn placements_that_reread_one_prototype_spend_the_budget() {
    let shared = Product {
        attributes: vec![("T", 1.0); 1_000],
        ..Product::default()
    };
    let mut products = vec![shared];
    for _ in 0..40 {
        products.push(Product {
            prototype: 1,
            ..Product::default()
        });
    }
    products.push(Product {
        children: (1..=40).collect(),
        ..Product::default()
    });
    let bytes = stream(&[], &products, &[]);
    // What each placement reads, and the records it copies.
    let mut few_entities = DecodePolicy::desktop();
    few_entities.limits.max_entities = 20_000;
    let mut few_bytes = DecodePolicy::desktop();
    few_bytes.limits.max_retained_bytes = 200_000;
    for policy in [few_entities, few_bytes] {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
        assert!(matches!(
            crate::decode::decode(&ctx, root),
            Err(CodecError::ResourceLimit(_))
        ));
    }
}

#[test]
fn a_placement_that_overflows_is_reported_and_not_applied() {
    let scale = Transform::affine([
        [1.0e200, 0.0, 0.0, 0.0],
        [0.0, 1.0e200, 0.0, 0.0],
        [0.0, 0.0, 1.0e200, 0.0],
    ])
    .expect("finite");
    let far = Transform::affine([
        [1.0, 0.0, 0.0, 1.0e200],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("finite");
    let mut losses = Vec::new();
    assert!(crate::product::place::compose(Some(scale), Some(far), &"son", &mut losses).is_none());
    assert!(PrcLossCode::TreeTransformUnsupported.matches(&losses[0]));
}

#[test]
fn a_body_that_no_readable_part_lists_stands_below_a_root() {
    let mut losses = Vec::new();
    let mut ir = CadIr::empty();
    complete_root(&mut ir, &mut losses).expect("root");
    assert!(ir.model.product_definitions.is_empty() && losses.is_empty());

    let body = BodyId::mint("prc:test:body#0").expect("id");
    ir.geometry
        .bodies
        .push(Body::new(body.clone(), BodyKind::Sheet));
    complete_root(&mut ir, &mut losses).expect("root");

    let definitions = &ir.model.product_definitions;
    assert_eq!(definitions.len(), 1);
    assert!(definitions[0].is_root());
    assert_eq!(definitions[0].bodies, [body]);
    assert!(PrcLossCode::TreeReferenceUnresolved.matches(&losses[0]));
}

#[test]
fn what_a_reference_a_filter_or_a_value_cannot_apply_is_named() {
    let parts = [part(vec![points("P", 1, SHOW, 0), Item::Empty { uid: 2 }])];
    let bytes = assembly(
        Product {
            long_time: Some("Stamp"),
            ..placed("A", 10)
        },
        placed("B", 20),
        Product {
            references: vec![
                (REMOVED | SHOW, 0, prc_type::ASM_PRODUCT_OCCURRENCE, 20),
                (0, 0, prc_type::MKP_VIEW, 99),
            ],
            layers: Some(vec![0]),
            filtered_entity: true,
            ..Product::default()
        },
        &parts,
    );
    let result = decode(&bytes);

    for code in [
        PrcLossCode::TreeItemRemoved,
        PrcLossCode::TreeOverrideUnsupported,
        PrcLossCode::TreeFilterNotApplied,
        PrcLossCode::TreeAttributeUnsupported,
        PrcLossCode::TreeEntityMalformed,
    ] {
        assert!(has_loss(&result, code), "{code:?}");
    }
}

#[test]
fn sons_nested_past_the_limit_end_with_a_loss() {
    let products: Vec<_> = (0u32..70)
        .map(|index| Product {
            name: "Link",
            uid: index + 1,
            children: index.checked_sub(1).into_iter().collect(),
            ..Product::default()
        })
        .collect();
    let result = decode(&stream(&[], &products, &[]));
    assert!(has_loss(&result, PrcLossCode::TreeReferenceCycle));
}
