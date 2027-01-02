// SPDX-License-Identifier: Apache-2.0
//! Standalone `BRep` files decoded by `cadmpeg-brep` and written through the
//! shape writer of `cadmpeg-codec-freecad`.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{CadIr, DecodeOptions};
use cadmpeg_test_support::product_state::{
    self, assert_marks_named, documents, partly_stated, Extent, StatedProduct,
};

use crate::{build_encoder, DetectionOutcome, Format, InputCatalog};

fn cube(at: f64) -> CadIr {
    let corners = [0.0, 10.0]
        .into_iter()
        .flat_map(|z| {
            [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|[x, y]| [x + at, y, z])
        })
        .collect::<Vec<_>>();
    cadmpeg_test_support::polyhedron::polyhedron(
        &corners,
        &[
            &[0, 3, 2, 1],
            &[4, 5, 6, 7],
            &[0, 1, 5, 4],
            &[1, 2, 6, 5],
            &[2, 3, 7, 6],
            &[3, 0, 4, 7],
        ],
    )
    .expect("cube")
}

fn write(ir: &CadIr) -> Vec<u8> {
    let mut bytes = Vec::new();
    build_encoder(Format::Brep)
        .plan(EncodeInput::new(ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("write B-rep file");
    bytes
}

fn read(bytes: &[u8]) -> CadIr {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default())
        .expect("admit B-rep file");
    let catalog = InputCatalog::with_builtins();
    let DetectionOutcome::Detected { codec, .. } =
        catalog.detect(&ctx, root).expect("detect B-rep file")
    else {
        panic!("the file is not detected")
    };
    codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("read B-rep file")
        .into_parts()
        .0
}

/// The curves and the surfaces that a file states, in one order. The order of
/// the records in a file follows the ids of the document, which state no order.
fn carriers(file: &[u8]) -> Vec<&str> {
    let text = std::str::from_utf8(file).expect("utf-8");
    let (tables, _) = text.split_once("TShapes ").expect("shape table");
    let mut lines = tables.lines().collect::<Vec<_>>();
    lines.sort_unstable();
    lines
}

#[test]
fn a_solid_survives_the_file() {
    let bytes = write(&cube(5.0));
    let ir = read(&bytes);
    assert_eq!(ir.source.as_ref().expect("source").format(), "brep");
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert!(ir.native.namespace_any("fcstd").is_none());
    assert_eq!(carriers(&write(&ir)), carriers(&bytes));
}

#[test]
fn placed_instances_write_a_compound() {
    let mut ir = cube(0.0);
    let body_id = ir.geometry.bodies[0].id.clone();
    let part_id = ProductDefinitionId::mint("brep:test:part#0").expect("part id");
    let root_id = ProductDefinitionId::mint("brep:test:root#0").expect("root id");
    let occ_a = OccurrenceId::mint("brep:test:occ#a").expect("occ a");
    let occ_b = OccurrenceId::mint("brep:test:occ#b").expect("occ b");

    let mut part = ProductDefinition::new(part_id.clone(), Storage::Embedded);
    part.bodies.push(body_id);
    let tx = Transform::affine([
        [1.0, 0.0, 0.0, 20.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("tx");
    let ty = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 30.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("ty");
    let occ1 = Occurrence::new(occ_a.clone(), part_id.clone(), Some(tx));
    let occ2 = Occurrence::new(occ_b.clone(), part_id, Some(ty));
    let mut root = ProductDefinition::new(
        root_id,
        Storage::File {
            document: ExternalDocument::default(),
            source: None,
        },
    );
    root.occurrences = vec![occ_a, occ_b];
    ir.model.product_definitions = vec![root, part];
    ir.model.occurrences = vec![occ1, occ2];

    let bytes = write(&ir);
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(text.contains("Locations 2\n"), "{text}");

    let decoded = read(&bytes);
    // One body per root shape: a compound of solids is a solid with one region
    // for each of them (`freecad_fcstd.md` §7).
    let [body] = decoded.geometry.bodies.as_slice() else {
        panic!("the compound is not one body")
    };
    assert_eq!(body.kind, BodyKind::Solid);
    assert_eq!(decoded.geometry.regions.len(), 2);
    assert_eq!(decoded.geometry.faces.len(), 12);
    let mut corners = decoded
        .geometry
        .points
        .iter()
        .map(|point| {
            let at = point.position().get();
            [at.x, at.y, at.z]
        })
        .collect::<Vec<_>>();
    let mut expected = [[20.0, 0.0], [0.0, 30.0]]
        .into_iter()
        .flat_map(|[x, y]| {
            [0.0, 10.0].into_iter().flat_map(move |z| {
                [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]].map(|[u, v]| [x + u, y + v, z])
            })
        })
        .collect::<Vec<_>>();
    corners.sort_by(|a, b| a.partial_cmp(b).expect("finite corner"));
    expected.sort_by(|a, b| a.partial_cmp(b).expect("finite corner"));
    assert_eq!(corners, expected);
}

/// The corners of the boxes that a file of `ir` holds.
fn written_corners(ir: &CadIr) -> BTreeSet<[i64; 3]> {
    let read = read(&write(ir));
    let points = read.geometry.points.iter();
    points
        .map(|point| {
            let at = point.position().get();
            Extent::of([[at.x, at.y, at.z]], true).low
        })
        .collect()
}

fn corners(boxes: &[Extent]) -> BTreeSet<[i64; 3]> {
    let corners = boxes.iter().flat_map(|held| {
        (0..8).map(|corner| {
            std::array::from_fn(|axis| [held.low, held.high][(corner >> axis) & 1][axis])
        })
    });
    corners.collect()
}

/// Whether a file can show each instance that `stated` states.
fn placed(stated: &StatedProduct) -> bool {
    let mut current = stated.current.iter();
    current.all(|held| held.visible && held.placement.is_some())
}

#[test]
fn a_file_shows_the_product_that_the_document_states() {
    for stated in documents().into_iter().filter(placed) {
        assert_eq!(
            written_corners(&stated.ir),
            corners(&product_state::extents(&stated.current)),
            "{}",
            stated.name
        );
    }
}

/// A marked record leaves values open and keeps what it states
/// (`cadir-v11.md` §3.4), so the file shows what the document without the
/// marks shows.
#[test]
fn a_document_with_marked_records_shows_what_they_state_with_a_loss_for_each() {
    for (stated, marked) in partly_stated() {
        if !placed(&stated) {
            continue;
        }
        let at = format!("{}: {marked:?}", stated.name);
        let expected = corners(&product_state::extents(&stated.current));
        assert_eq!(written_corners(&stated.ir), expected, "{at}");
        let losses = |ir: &CadIr| {
            let plan = build_encoder(Format::Brep).plan(EncodeInput::new(ir, None));
            plan.expect("plan").report().losses.clone()
        };
        assert_marks_named(&stated.ir, losses, &at);
    }
}

/// The sub-assembly `arm-1` states no placement, and the file takes the
/// origin of the root for it.
#[test]
fn an_instance_without_a_placement_stands_at_the_origin_of_its_owner_with_a_loss() {
    let stated = documents()
        .into_iter()
        .find(|stated| stated.name == "an unstated placement")
        .expect("the document");
    let short = Extent::of([[0.0; 3], [10.0, 20.0, 10.0]], true);
    let tall = Extent::of([[40.0, 0.0, 0.0], [50.0, 20.0, 20.0]], true);
    assert_eq!(written_corners(&stated.ir), corners(&[short, tall]));
    let plan = build_encoder(Format::Brep)
        .plan(EncodeInput::new(&stated.ir, None))
        .expect("plan");
    let mut codes = plan
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string());
    assert!(codes.any(|code| code == "fcstd/writer.placement-assumed"));
}
