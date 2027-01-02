// SPDX-License-Identifier: Apache-2.0
//! Dimensions that take a length that a display object of their feature shows.

use crate::test_support::carchive::{stop_walk, walk_of};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};

use super::*;
use crate::design_v11::parameters::{Decoded, Entries, Readings};
use crate::resolved_features::profiles::ExactProfiles;

fn wall(displayed: &[Option<f64>]) -> (Option<ValueKind>, bool) {
    wall_of(displayed, None, false)
}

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
    walk_of(&mut exact, &lanes[0].id).displayed = displayed.collect();
    if stopped {
        stop_walk(&mut exact, &lanes[0].id, span.start + 1);
    }
    let configurations = std::collections::HashMap::default();
    let mut decoded = Decoded::new(&read, lanes, &configurations);
    decoded.hold_displayed_dimensions(
        histories,
        lanes,
        &exact,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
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

#[test]
fn a_dimension_without_a_scalar_takes_the_displayed_length_that_shows_its_number() {
    let length = Some(ValueKind::Quantity(Quantity::LENGTH));
    assert_eq!(wall(&[Some(0.027), Some(0.002)]), (length, true));
    assert_eq!(wall(&[Some(0.027)]), (None, false));
    assert_eq!(wall(&[Some(0.002), None]), (None, false));
    assert_eq!(wall(&[]), (None, false));
}

#[test]
fn a_stopped_walk_gives_no_displayed_length() {
    assert_eq!(wall_of(&[Some(0.002)], None, true), (None, false));
}

#[test]
fn a_length_from_the_equation_manager_charges_no_displayed_length() {
    let length = Some(ValueKind::Quantity(Quantity::LENGTH));
    let managed = Some(0.002);
    assert_eq!(wall_of(&[Some(0.027)], managed, false), (length, false));
}

#[test]
fn lanes_that_show_different_lengths_state_none() {
    let ir = part_with_history(
        br#"<Keywords><Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="Wall">2</Dimension></Sketch></Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let histories = &native.feature_histories;
    let mut lanes = vec![native.feature_input_lanes[0].clone(); 2];
    lanes[1].id = "other".into();
    let read = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        histories,
    )
    .unwrap();
    let objects = crate::resolved_features::scalars::FeatureObjects::new(histories, &lanes[0]);
    let span = objects.span(&histories[0].features[0]).unwrap();
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lanes[0].id).displayed = vec![(span.start, Some(0.002))];
    walk_of(&mut exact, &lanes[1].id).displayed = vec![(span.start, Some(0.027))];
    let configurations = std::collections::HashMap::default();
    let mut decoded = Decoded::new(&read, &lanes, &configurations);
    decoded.hold_displayed_dimensions(
        histories,
        &lanes,
        &exact,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(decoded.shown.is_empty());
}
