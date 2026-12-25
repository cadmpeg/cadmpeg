// SPDX-License-Identifier: Apache-2.0
//! Display-unit tests: the document's stated unit against unit records.

use super::project_inventory_display;
use super::*;

/// The single-parameter fixture as a parameter of `dimension` whose base
/// unit record is `base_type` with `magnitude`, reading `symbol` at
/// `scale_to_internal` internal units per displayed unit, and whose root
/// literal and model value are `number` internal units.
fn dimensioned_parameter_inventory(
    dimension: PmDcUnitDimension,
    base_type: [u8; 16],
    magnitude: f64,
    symbol: &str,
    scale_to_internal: f64,
    number: f64,
) -> DesignInventory {
    let mut inventory = single_parameter_inventory();
    inventory.units[0].identity.type_id =
        crate::record_identity::RecordTypeId::from_bytes(base_type);
    inventory.units[0].edit(|unit| {
        if let PmDcUnitKind::Base {
            dimension: base_dimension,
            symbol: base_symbol,
            scale_to_internal: scale,
            magnitude: base_magnitude,
            ..
        } = &mut unit.kind
        {
            *base_dimension = dimension;
            *base_symbol = symbol.to_owned();
            *scale = real(scale_to_internal);
            *base_magnitude = real(magnitude);
        }
    });
    inventory.expressions[0].edit(|expression| {
        if let PmDcExpressionKind::Value { value, .. } = &mut expression.kind {
            *value = real(number);
        }
    });
    inventory.parameters[0].edit(|parameter| {
        parameter.nominal_value = real(number);
        parameter.model_value = real(number);
    });
    inventory
}

/// Asserts the display symbol and expression of the first read, and the
/// assumed and conflicting display-unit counts.
#[track_caller]
fn assert_display(
    projection: &super::super::ParameterProjection,
    symbol: &str,
    expression: &str,
    assumed: (usize, usize),
    conflicts: (usize, usize),
) {
    assert_eq!(projection.reads[0].symbol.as_deref(), Some(symbol));
    assert_eq!(projection.reads[0].formula.text, expression);
    assert_eq!(projection.display_assumed, assumed);
    assert_eq!(projection.display_conflicts, conflicts);
}

#[test]
fn parameter_takes_the_document_display_unit() {
    let inventory = dimensioned_parameter_inventory(
        PmDcUnitDimension::Length,
        super::super::MILLIMETRE_TYPE,
        1.0,
        "mm",
        0.1,
        2.54,
    );
    let display = DocumentDisplayUnits::from_codes(Some(11272), Some(11279));
    let projection = project_inventory_display(&inventory, &display);
    assert_display(&projection, "in", "1 in", (0, 0), (0, 0));
}

#[test]
fn stating_record_against_the_document_unit_charges_a_conflict() {
    let inventory = dimensioned_parameter_inventory(
        PmDcUnitDimension::Length,
        super::super::METRE_TYPE,
        0.001,
        "mm",
        0.1,
        2.54,
    );
    let display = DocumentDisplayUnits::from_codes(Some(11272), Some(11279));
    let projection = project_inventory_display(&inventory, &display);
    assert_display(&projection, "in", "25.4 mm", (0, 0), (1, 0));
}

#[test]
fn a_stating_record_under_an_unsettled_code_takes_its_own_unit() {
    let inventory = dimensioned_parameter_inventory(
        PmDcUnitDimension::Length,
        super::super::INCH_TYPE,
        1.0,
        "in",
        2.54,
        2.54,
    );
    let display = DocumentDisplayUnits::from_codes(Some(11268), None);
    let projection = project_inventory_display(&inventory, &display);
    assert_display(&projection, "in", "1 in", (1, 0), (0, 0));
}
