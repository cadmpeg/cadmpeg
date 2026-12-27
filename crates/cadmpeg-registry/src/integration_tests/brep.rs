// SPDX-License-Identifier: Apache-2.0
//! Standalone `BRep` files decoded by `cadmpeg-brep` and written through the
//! shape writer of `cadmpeg-codec-freecad`.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::EncodeInput;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, DecodeOptions};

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

#[test]
fn a_solid_survives_the_file() {
    let bytes = write(&cube(5.0));
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("admit B-rep file");
    let catalog = InputCatalog::with_builtins();
    let DetectionOutcome::Detected { codec, .. } =
        catalog.detect(&ctx, root).expect("detect B-rep file")
    else {
        panic!("the file is not detected")
    };
    let ir = codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("read B-rep file")
        .into_parts()
        .0;
    assert_eq!(ir.source.as_ref().expect("source").format(), "brep");
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert!(ir.native.namespace_any("fcstd").is_none());
    assert_eq!(write(&ir), bytes);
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

    let arena = DecodeArena::new();
    let (ctx, root_view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("admit B-rep compound");
    let catalog = InputCatalog::with_builtins();
    let DetectionOutcome::Detected { codec, .. } =
        catalog.detect(&ctx, root_view).expect("detect compound")
    else {
        panic!("compound is not detected")
    };
    let decoded = codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("read B-rep compound")
        .into_parts()
        .0;
    assert_eq!(decoded.geometry.bodies.len(), 2);
    assert_eq!(decoded.geometry.faces.len(), 12);
}
