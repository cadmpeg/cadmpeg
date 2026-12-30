// SPDX-License-Identifier: Apache-2.0
//! Bodies that a feature names by their identifiers.

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::body::PatternSeeds;

/// The last identifier is the first one that the body had, so the feature that lists it made the
/// body.
#[test]
fn a_mirrored_body_is_that_of_the_feature_that_lists_its_last_identifier() {
    for (lists, known) in [
        (vec![("Boss", vec![42]), ("Cut", vec![43])], true),
        // No feature lists the identifier, or two do.
        (vec![("Cut", vec![43])], false),
        (vec![("Boss", vec![42]), ("Cut", vec![42, 43])], false),
    ] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Extrusion Name="Cut" id="7"/><Feature Name="Last" id="9"/></Keywords>"#,
            &[
                ("moExtrusion_c", "Boss", 5),
                ("moICE_c", "Cut", 7),
                ("moMirrorSolid_c", "Last", 9),
            ],
        );
        let mut native = crate::test_support::native::sldprt_native(&ir);
        let mut other = native.feature_input_lanes[0].clone();
        other.id.push_str("-other");
        native.feature_input_lanes.push(other);
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Last");
        let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
        let mut exact = ExactProfiles::default();
        let body = WalkedEntity::BodyIds(vec![43, 42]);
        walk_of(&mut exact, &lane.id).entities = vec![(at, Some(body))];
        let lists = lists.into_iter().map(|(name, ids)| (name.to_owned(), ids));
        walk_of(&mut exact, &lane.id).made_bodies = lists.collect();
        // The lane of another configuration does not answer for this one.
        let other = &native.feature_input_lanes[1].id;
        walk_of(&mut exact, other).made_bodies = vec![("Boss".to_owned(), vec![42])];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let boss = timeline_feature(&timeline, "Boss").id.clone();
        let Operation::Pattern(mirror) = &timeline_feature(&timeline, "Last").definition.operation
        else {
            panic!("a mirror")
        };
        let PatternSeeds::Bodies { bodies, .. } = &mirror.seeds else {
            panic!("bodies")
        };
        let maker = match &bodies.picks {
            Picks::Named(picks) => match &picks.as_slice()[0].target {
                PickTarget::Entity(TopoName::Generated { feature, .. }) => Some(feature.clone()),
                _ => None,
            },
            _ => None,
        };
        assert_eq!(maker, known.then_some(boss));
    }
}
