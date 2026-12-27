// SPDX-License-Identifier: Apache-2.0
//! Occurrences written as bodies.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::losses::charged;

use super::occurrences_as_bodies;
use crate::test_support::with_desktop_context;
use crate::IgesCodec;

fn definition(name: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("test:model:product-definition#{name}"))
        .expect("a definition id")
}

fn occurrence(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("an occurrence id")
}

/// The cube as a part that the root shows at each distance in `along_x`.
fn assembly(along_x: &[f64]) -> CadIr {
    let mut ir = unit_cube().expect("the example cube builds");
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    let mut part = ProductDefinition::new(definition("part"), Storage::Embedded);
    part.bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    for (at, x) in along_x.iter().enumerate() {
        let id = occurrence(&at.to_string());
        let place = Transform::affine([
            [1.0, 0.0, 0.0, *x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("a translation");
        root.occurrences.push(id.clone());
        ir.model
            .occurrences
            .push(Occurrence::new(id, definition("part"), Some(place)));
    }
    ir.model.product_definitions = vec![root, part];
    ir
}

fn instanced(ir: &CadIr) -> (CadIr, Vec<LossNote>) {
    with_desktop_context(|ctx| {
        let (instanced, losses) = occurrences_as_bodies(ctx, ir).expect("state the bodies");
        (instanced.into_owned(), losses)
    })
}

#[test]
fn each_occurrence_is_read_back_at_its_place() {
    let ir = assembly(&[0.0, 50.0]);
    let mut bytes = Vec::new();
    IgesCodec
        .plan(EncodeInput::new(&ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("write the assembly");
    let (read, ..) = IgesCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("read the file")
        .into_parts();
    let faces = ir.geometry.faces.len();
    assert_eq!(read.geometry.bodies.len(), 2);
    assert_eq!(read.geometry.faces.len(), 2 * faces);
    let least = |ir: &CadIr, from: f64| {
        ir.geometry
            .points
            .iter()
            .map(|point| point.position().get().x)
            .filter(|x| *x >= from)
            .fold(f64::INFINITY, f64::min)
    };
    let own = least(&ir, f64::NEG_INFINITY);
    assert!((least(&read, f64::NEG_INFINITY) - own).abs() < 1.0e-9);
    assert!((least(&read, 25.0) - own - 50.0).abs() < 1.0e-9);
}

#[test]
fn a_body_that_no_occurrence_shows_is_left_out() {
    let mut ir = assembly(&[0.0]);
    ir.model.occurrences[0].suppressed = Some(true);
    let (instanced, losses) = instanced(&ir);
    assert!(instanced.geometry.bodies.is_empty());
    assert!(instanced.geometry.faces.is_empty());
    assert_eq!(
        charged(&losses, "iges/writer.unplaced-body-omitted").len(),
        1
    );
}

#[test]
fn an_assembly_that_contains_itself_is_written_without_placements() {
    let mut ir = assembly(&[50.0]);
    let itself = occurrence("itself");
    ir.model.product_definitions[1]
        .occurrences
        .push(itself.clone());
    ir.model
        .occurrences
        .push(Occurrence::new(itself, definition("part"), None));
    let (instanced, losses) = instanced(&ir);
    assert_eq!(instanced, ir);
    assert_eq!(
        charged(&losses, "iges/writer.placement-unresolved").len(),
        1
    );
}
