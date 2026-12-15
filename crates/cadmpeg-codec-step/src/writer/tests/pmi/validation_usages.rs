// SPDX-License-Identifier: Apache-2.0
//! The item usages of a geometric validation property of several bodies.

use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::DeclaredMeasureId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::polyhedron::{box_faces, polyhedron};

use super::{read, write};
use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::{StepSchema, StepWriteOptions};

/// A unit cube and a cube of side 3 beside it, both bodies of the document's
/// one product definition; the second is a sheet body with `sheet`.
fn two_bodies(sheet: bool) -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
    let second = polyhedron(
        &[
            [20.0, 0.0, 0.0],
            [23.0, 0.0, 0.0],
            [23.0, 3.0, 0.0],
            [20.0, 3.0, 0.0],
            [20.0, 0.0, 3.0],
            [23.0, 0.0, 3.0],
            [23.0, 3.0, 3.0],
            [20.0, 3.0, 3.0],
        ],
        &box_faces([0, 1, 2, 3, 4, 5, 6, 7])
            .iter()
            .map(<[usize; 4]>::as_slice)
            .collect::<Vec<_>>(),
    )
    .expect("second cube");
    ir.geometry.bodies.extend(second.geometry.bodies);
    ir.geometry.regions.extend(second.geometry.regions);
    ir.geometry.shells.extend(second.geometry.shells);
    ir.geometry.faces.extend(second.geometry.faces);
    ir.geometry.loops.extend(second.geometry.loops);
    ir.geometry.coedges.extend(second.geometry.coedges);
    ir.geometry.edges.extend(second.geometry.edges);
    ir.geometry.vertices.extend(second.geometry.vertices);
    ir.geometry.points.extend(second.geometry.points);
    ir.geometry.curves.extend(second.geometry.curves);
    ir.geometry.surfaces.extend(second.geometry.surfaces);
    ir.geometry.bodies[0].name = Some("first".to_owned());
    ir.geometry.bodies[1].name = Some("second".to_owned());
    if sheet {
        ir.geometry.bodies[1].kind = cadmpeg_ir::topology::BodyKind::Sheet;
    }
    ir
}

/// `ir` with one validation volume of all its bodies.
fn measured(mut ir: CadIr) -> CadIr {
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    ir.model.declared_measures = vec![DeclaredMeasure::new(
        DeclaredMeasureId::mint("synthetic:test:declared_measure#both").expect("identity"),
        DeclaredTarget::Bodies { bodies },
        DeclaredQuantity::Volume {
            value: FiniteReal::new(28.0).expect("finite"),
        },
    )
    .with_basis(MeasureBasis::Validation)];
    ir
}

fn written(ir: &CadIr, schema: StepSchema) -> String {
    let (text, report) = write(ir, schema);
    assert!(
        !report
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::DeclaredMeasureNotWritten.kind()),
        "{:#?}",
        report.losses
    );
    text
}

/// A measure of two solid bodies whose items one shape representation holds
/// identifies both items in one usage of its aspect in that representation,
/// as `item_identified_representation_usage` UR1 requires (`write` checks the
/// rules), and reads back as a measure of both bodies.
#[test]
fn a_measure_of_two_bodies_identifies_both_items_in_one_usage() {
    let ir = measured(two_bodies(false));
    let text = written(&ir, StepSchema::Ap242Edition3);
    assert_eq!(
        text.matches("SET_REPRESENTATION_ITEM(").count(),
        1,
        "{text}"
    );
    let reread = read(&text);
    let [measure] = reread.model.declared_measures.as_slice() else {
        panic!("one measure: {:?}", reread.model.declared_measures);
    };
    let DeclaredTarget::Bodies { bodies } = &measure.target else {
        panic!("a measure of bodies: {measure:?}");
    };
    assert_eq!(bodies.len(), 2, "{measure:?}");
}

/// A measure of a solid and a sheet body, whose items two representations
/// hold, identifies each item in its own representation.
#[test]
fn a_measure_of_items_in_two_representations_has_a_usage_in_each() {
    let ir = measured(two_bodies(true));
    let text = written(&ir, StepSchema::Ap242Edition3);
    assert!(!text.contains("SET_REPRESENTATION_ITEM("), "{text}");
    assert_eq!(
        text.matches("GEOMETRIC_ITEM_SPECIFIC_USAGE(").count(),
        2,
        "{text}"
    );
}

/// In AP214 the writer gives no `SET_REPRESENTATION_ITEM`, so each item keeps
/// its own usage, as before.
#[test]
fn an_ap214_measure_of_two_bodies_has_a_usage_per_item() {
    let ir = measured(two_bodies(false));
    let mut output = Vec::new();
    write_step(
        &ir,
        &mut output,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .expect("write");
    let text = String::from_utf8(output).expect("STEP text");
    assert!(!text.contains("SET_REPRESENTATION_ITEM("), "{text}");
    assert_eq!(
        text.matches("GEOMETRIC_ITEM_SPECIFIC_USAGE(").count(),
        2,
        "{text}"
    );
}
