// SPDX-License-Identifier: Apache-2.0
//! Dimensions that take a length that a display object of their feature shows.

use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, Readings};
use crate::resolved_features::profiles::ExactProfiles;

/// [`wall_of`] for a walk that read the whole lane.
fn wall(displayed: &[Option<f64>]) -> (Option<ValueKind>, bool) {
    wall_of(displayed, None, false)
}

/// The kind of the dimension `Wall` of the sketch `Sketch1`, whose text is `2`
/// and under whose name its lane holds no scalar, where the display objects of
/// the sketch show `displayed` in metres, with whether the join is charged.
/// The equation manager stores the length `managed` in metres for it where
/// stated, and the walk ends in the sketch where `stopped`.
fn wall_of(
    displayed: &[Option<f64>],
    managed: Option<f64>,
    stopped: bool,
) -> (Option<ValueKind>, bool) {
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
    if stopped {
        let stop = crate::carchive::WalkStop {
            at: span.start + 1,
            counter: 0,
        };
        exact.insert_walk_stop(&lanes[0].id, Some(stop));
    }
    let configurations = std::collections::HashMap::default();
    let mut decoded = Decoded::new(&read, lanes, &configurations);
    decoded.hold_displayed_dimensions(histories, lanes, &exact);
    let unit = Some(UnitSymbol::Mm);
    let mut readings = Readings::new(decoded, unit, Some(2), std::collections::HashMap::default());
    let timeline = crate::design_v11::tree::timeline(histories).unwrap();
    let entries = Entries::new(histories, histories, &timeline).unwrap();
    if let Some(managed) = managed {
        let owner = &timeline.features[0].id;
        let wall = entries.owned(owner, "Wall").unwrap().clone();
        readings.manager.insert(wall, managed);
    }
    let (parameters, notes, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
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

/// Another display object can stand after the place where the walk stopped.
#[test]
fn a_stopped_walk_gives_no_displayed_length() {
    assert_eq!(wall_of(&[Some(0.002)], None, true), (None, false));
}

/// The join is charged only where the displayed length gives the value.
#[test]
fn a_length_from_the_equation_manager_charges_no_displayed_length() {
    let length = Some(ValueKind::Quantity(Quantity::LENGTH));
    let managed = Some(0.002);
    assert_eq!(wall_of(&[Some(0.027)], managed, false), (length, false));
}
