// SPDX-License-Identifier: Apache-2.0
//! Dimensions that take a length that a display object of their feature shows.

use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, Readings};
use crate::resolved_features::profiles::ExactProfiles;

/// The kind of the dimension `Wall` of the sketch `Sketch1`, whose text is `2`
/// and under whose name its lane holds no scalar, where the display objects of
/// the sketch show `displayed` in metres, with whether the join is charged.
fn wall(displayed: &[Option<f64>]) -> (Option<ValueKind>, bool) {
    let ir = part_with_history(
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="Wall">2</Dimension></Sketch></Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let (histories, lanes) = (&native.feature_histories, &native.feature_input_lanes);
    let read = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        histories,
    )
    .unwrap();
    let objects = crate::resolved_features::scalars::FeatureObjects::new(histories, &lanes[0]);
    let span = objects.span(&histories[0].features[0]).unwrap();
    let mut exact = ExactProfiles::default();
    let displayed = displayed.iter().map(|length| (span.start, *length));
    exact.insert_displayed(&lanes[0].id, displayed.collect());
    let configurations = std::collections::HashMap::default();
    let mut decoded = Decoded::new(&read, lanes, &configurations);
    decoded.hold_displayed_dimensions(histories, lanes, &exact);
    let unit = Some(UnitSymbol::Mm);
    let readings = Readings::new(decoded, unit, Some(2), std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let (parameters, notes, _) = Entries::new(histories, histories, &timeline)
        .unwrap()
        .parameters(&ir.design.scopes[0].definition, &readings);
    let [wall] = &parameters[..] else {
        panic!("one dimension");
    };
    let charged = notes
        .iter()
        .any(|note| note.code == SldprtLossCode::DesignParameterOwnerAssumed.kind());
    (wall.kind.clone().filter(|_| wall.value.is_some()), charged)
}

/// A dimension takes the length that shows its number. A display object of
/// another class can hold that number as well, so the feature then gives none.
#[test]
fn a_dimension_without_a_scalar_takes_the_displayed_length_that_shows_its_number() {
    let length = Some(ValueKind::Quantity(Quantity::LENGTH));
    assert_eq!(wall(&[Some(0.027), Some(0.002)]), (length, true));
    assert_eq!(wall(&[Some(0.027)]), (None, false));
    assert_eq!(wall(&[Some(0.002), None]), (None, false));
    assert_eq!(wall(&[]), (None, false));
}
