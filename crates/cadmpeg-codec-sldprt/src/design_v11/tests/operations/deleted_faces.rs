//! The faces that a face deletion names.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::WalkedEntity;
use crate::resolved_features::profiles::ExactProfiles;

/// How many faces a deletion whose object holds `entities` names.
fn deleted(entities: Vec<Option<WalkedEntity>>) -> Option<usize> {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss1" id="7"/><Feature Name="Delete1" id="9"/></Keywords>"#,
        &[("moExtrusion_c", "Boss1", 7), ("moDelFace_c", "Delete1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Delete1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    let entities = entities.into_iter().enumerate();
    let entities = entities.map(|(index, entity)| (at + 1 + index, entity));
    walk_of(&mut exact, &lane.id).entities = entities.collect();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Delete1");
    let Operation::DeleteFaces(delete) = &feature.definition.operation else {
        panic!("expected a deletion")
    };
    match &delete.faces.picks {
        Picks::Named(picks) => Some(picks.as_slice().len()),
        _ => None,
    }
}

#[test]
fn a_face_deletion_names_every_face_of_its_object() {
    let face = |local| Some(WalkedEntity::Face(vec![74, 7, 1, 0, local]));
    assert_eq!(deleted(vec![face(1), face(2), face(3)]), Some(3));
    assert_eq!(deleted(vec![face(1), None]), None);
    assert_eq!(deleted(vec![face(1), Some(WalkedEntity::Datum(7))]), None);
    assert_eq!(deleted(Vec::new()), None);
    // The edges around the faces can follow them, and no face follows an edge.
    let edge = || Some(WalkedEntity::Edge(vec![vec![74, 7, 1, 0, 1]; 2]));
    assert_eq!(deleted(vec![face(1), face(2), edge(), None]), Some(2));
    assert_eq!(deleted(vec![face(1), edge(), face(2)]), None);
}
