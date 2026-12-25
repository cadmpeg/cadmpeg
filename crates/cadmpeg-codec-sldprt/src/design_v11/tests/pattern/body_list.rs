// SPDX-License-Identifier: Apache-2.0
//! The bodies that the body list of a pattern names.

use super::*;
use crate::records::FeatureInputLane;
use crate::resolved_features::profiles::ExactProfiles;

/// Keeps in `exact` the bodies of the features `bodies` in a body list that starts at 24.
pub(super) fn insert(exact: &mut ExactProfiles, lane: &FeatureInputLane, bodies: &[u32]) {
    let body = |number: &u32| Some(WalkedEntity::Body(Some(vec![74, *number, 7, 0, 1])));
    let bodies = (25..).zip(bodies.iter().map(body)).collect();
    exact.insert_entities(&lane.id, bodies);
}

/// The body list of a pattern names its seed bodies. A list with a body of an
/// unknown feature, or with fewer components than its count, keeps the native
/// references.
#[test]
fn the_body_list_of_a_pattern_names_its_seed_bodies() {
    for (number, count, known) in [(8, 1, true), (999, 1, false), (999, 2, false)] {
        let stored = Stored {
            body_sources: Some((24, count)),
            bodies: vec![number],
            ..Stored::default()
        };
        let dimensions = [("D1", "6"), ("D2", "360")];
        pattern("moCirPattern_c", &dimensions, stored, |pattern, _, _| {
            let PatternSeeds::Bodies { bodies, .. } = &pattern.seeds else {
                panic!("body seeds");
            };
            let Picks::Named(picks) = &bodies.picks else {
                panic!("the bodies are named");
            };
            assert_eq!(picks.as_slice().len(), count);
            let named = matches!(picks.as_slice()[0].target, PickTarget::Entity(_));
            assert_eq!(named, known);
            assert_eq!(bodies.native.is_some(), known);
        });
    }
}
