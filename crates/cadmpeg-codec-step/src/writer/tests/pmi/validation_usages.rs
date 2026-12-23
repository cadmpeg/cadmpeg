// SPDX-License-Identifier: Apache-2.0
//! The item usages of a geometric validation property of several bodies.

use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::ids::DeclaredMeasureId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::CadIr;

use super::{read, write};
use crate::loss::StepLossCode;
use crate::test_support::exchange::written_step;
use crate::test_support::two_cubes::named_two_cubes;
use crate::StepSchema;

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
    let ir = measured(named_two_cubes(false));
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
    let ir = measured(named_two_cubes(true));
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
    let ir = measured(named_two_cubes(false));
    let text = written_step(&ir, StepSchema::Ap214).0;
    assert!(!text.contains("SET_REPRESENTATION_ITEM("), "{text}");
    assert_eq!(
        text.matches("GEOMETRIC_ITEM_SPECIFIC_USAGE(").count(),
        2,
        "{text}"
    );
}
