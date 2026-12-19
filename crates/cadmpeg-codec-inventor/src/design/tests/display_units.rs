// SPDX-License-Identifier: Apache-2.0
//! Display-unit tests: the document's stated unit against unit records.

use super::*;

fn project_inventory_display(
    inventory: &DesignInventory,
    display: &DocumentDisplayUnits,
) -> super::super::ParameterProjection {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("empty fixture view");
    let mut admitted_entities = 0;
    project_parameters(
        &ctx,
        inventory,
        &document_scopes(&[("ratio", 3)]),
        display,
        &mut admitted_entities,
    )
    .expect("fixture projects")
}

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

#[test]
fn display_unit_codes_state_their_units() {
    let units = DocumentDisplayUnits::from_codes(Some(11269), Some(11279));
    assert_eq!(units.length.map(|unit| unit.symbol), Some("mm"));
    assert_eq!(units.angle.map(|unit| unit.symbol), Some("deg"));
    let units = DocumentDisplayUnits::from_codes(Some(11272), Some(11278));
    assert_eq!(units.length.map(|unit| unit.symbol), Some("in"));
    assert_eq!(units.angle.map(|unit| unit.symbol), Some("rad"));
    let units = DocumentDisplayUnits::from_codes(Some(11268), Some(11270));
    assert_eq!(
        units.length.map(|unit| (unit.symbol, unit.settled)),
        Some(("cm", false))
    );
    assert_eq!(units.angle, None);
    assert_eq!(
        DocumentDisplayUnits::from_codes(None, None),
        DocumentDisplayUnits::default()
    );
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
    assert_eq!(projection.reads[0].symbol.as_deref(), Some("in"));
    assert_eq!(projection.reads[0].expression, "1 in");
    assert_eq!(projection.display_assumed, (0, 0));
    assert_eq!(projection.display_conflicts, (0, 0));
}

#[test]
fn angle_parameter_takes_the_document_angle_unit() {
    let inventory = dimensioned_parameter_inventory(
        PmDcUnitDimension::Angle,
        super::super::DEGREE_TYPE,
        1.0,
        "deg",
        std::f64::consts::PI / 180.0,
        1.0,
    );
    let display = DocumentDisplayUnits::from_codes(Some(11269), Some(11278));
    let projection = project_inventory_display(&inventory, &display);
    assert_eq!(projection.reads[0].symbol.as_deref(), Some("rad"));
    assert_eq!(projection.reads[0].expression, "1 rad");
    assert_eq!(projection.display_assumed, (0, 0));
    assert_eq!(projection.display_conflicts, (0, 0));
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
    assert_eq!(projection.reads[0].symbol.as_deref(), Some("in"));
    assert_eq!(projection.reads[0].expression, "25.4 mm");
    assert_eq!(projection.display_conflicts, (1, 0));
    assert_eq!(projection.display_assumed, (0, 0));
}

#[test]
fn no_document_unit_charges_the_assumed_display_unit() {
    let inventory = dimensioned_parameter_inventory(
        PmDcUnitDimension::Length,
        super::super::MILLIMETRE_TYPE,
        1.0,
        "mm",
        0.1,
        5.0,
    );
    let projection = project_inventory(&inventory);
    assert_eq!(projection.reads[0].symbol.as_deref(), Some("mm"));
    assert_eq!(projection.reads[0].expression, "50 mm");
    assert_eq!(projection.display_assumed, (1, 1));
    assert_eq!(projection.display_conflicts, (0, 0));
}

#[test]
fn unsettled_unit_code_charges_the_assumed_display_unit() {
    let inventory = dimensioned_parameter_inventory(
        PmDcUnitDimension::Length,
        super::super::MILLIMETRE_TYPE,
        1.0,
        "mm",
        0.1,
        1.0,
    );
    let display = DocumentDisplayUnits::from_codes(Some(11268), None);
    let projection = project_inventory_display(&inventory, &display);
    assert_eq!(projection.reads[0].symbol.as_deref(), Some("mm"));
    assert_eq!(projection.reads[0].expression, "10 mm");
    assert_eq!(projection.display_assumed, (1, 1));
    assert_eq!(projection.display_conflicts, (0, 0));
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
    assert_eq!(projection.reads[0].symbol.as_deref(), Some("in"));
    assert_eq!(projection.reads[0].expression, "1 in");
    assert_eq!(projection.display_assumed, (1, 0));
    assert_eq!(projection.display_conflicts, (0, 0));
}
