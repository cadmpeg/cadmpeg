// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::ids::mint;
use std::collections::HashSet;

use crate::design_read::sketches::{
    Helper, SketchEntity, SketchGeometry, SketchGeometryDefinition,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;

use super::marker_sketch_profiles;
use crate::design_read::sketches::SketchEntityUse;

fn marker_profiles(
    entities: &[SketchEntity],
    record_read: impl Fn(&SketchEntityId) -> bool,
    outside_profile: &HashSet<SketchEntityId>,
) -> Vec<Vec<SketchEntityUse>> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("profile fixture fits service policy");
    marker_sketch_profiles(&ctx, entities, record_read, outside_profile)
        .expect("profile fixture fits service policy")
}

const CORNERS: [(&str, [f64; 2]); 5] = [
    ("a", [0.0, 0.0]),
    ("b", [1.0, 0.0]),
    ("c", [1.0, 1.0]),
    ("d", [0.0, 1.0]),
    ("e", [0.0, -1.0]),
];

fn id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#line-{name}")).unwrap()
}

fn line(name: &str, start: &str, end: &str) -> SketchEntity {
    let at = |corner: &str| {
        let [u, v] = CORNERS
            .iter()
            .find(|(name, _)| *name == corner)
            .map(|(_, position)| *position)
            .unwrap();
        Point2::new(u, v)
    };
    SketchEntity::new(
        id(name),
        mint::<SketchId>("synthetic:test:id#sketch"),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: at(start),
            end: at(end),
        })
        .unwrap(),
    )
    .with_endpoint_refs(vec![start.to_owned(), end.to_owned()])
}

fn square() -> Vec<SketchEntity> {
    vec![
        line("ab", "a", "b"),
        line("bc", "b", "c"),
        line("cd", "c", "d"),
        line("da", "d", "a"),
    ]
}

fn members(profiles: &[Vec<crate::design_read::sketches::SketchEntityUse>]) -> Vec<Vec<String>> {
    profiles
        .iter()
        .map(|profile| {
            let mut names = profile
                .iter()
                .map(|entity_use| {
                    entity_use
                        .entity
                        .as_str()
                        .rsplit('-')
                        .next()
                        .unwrap()
                        .to_owned()
                })
                .collect::<Vec<_>>();
            names.sort();
            names
        })
        .collect()
}

#[test]
fn record_read_curves_that_close_more_profiles_alone_give_the_profiles() {
    let mut entities = square();
    entities.push(line("ae", "a", "e"));
    let record_read = square()
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<HashSet<_>>();
    let profiles = marker_profiles(&entities, |id| record_read.contains(id), &HashSet::new());
    assert_eq!(members(&profiles), [["ab", "bc", "cd", "da"]]);
}

#[test]
fn a_curve_outside_the_profile_joins_none() {
    let mut entities = square();
    entities.push(line("ac", "a", "c"));
    let profiles = marker_profiles(&entities, |_| true, &HashSet::new());
    assert!(profiles.is_empty());
    let profiles = marker_profiles(&entities, |_| true, &HashSet::from([id("ac")]));
    assert_eq!(members(&profiles), [["ab", "bc", "cd", "da"]]);
}

#[test]
fn a_deleted_curve_joins_no_profile() {
    let mut entities = square();
    let mut deleted = line("ac", "a", "c");
    deleted.helper = Some(Helper::Deleted);
    entities.push(deleted);
    let profiles = marker_profiles(&entities, |_| true, &HashSet::new());
    assert_eq!(members(&profiles), [["ab", "bc", "cd", "da"]]);
}
