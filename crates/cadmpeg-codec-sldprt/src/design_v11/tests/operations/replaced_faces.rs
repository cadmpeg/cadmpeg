// SPDX-License-Identifier: Apache-2.0
//! The operands of a face replacement.

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

#[test]
fn a_face_replacement_names_the_replaced_faces_and_then_the_surface() {
    let face = |source: u32| Some(WalkedEntity::Face(vec![40, source, 7, 0, 1]));
    let body = Some(WalkedEntity::Body(Some(vec![77, 7, 3, 0, 1])));
    for (entities, known) in [
        (vec![face(5), face(7), body.clone()], true),
        (vec![face(5), face(7)], false),
        (vec![body.clone()], false),
        (vec![face(5), body.clone(), face(7)], false),
        (vec![face(5), None, body], false),
    ] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Extrusion Name="Surface" id="7"/><Feature Name="Last" id="9"/></Keywords>"#,
            &[
                ("moExtrusion_c", "Boss", 5),
                ("moExtruRefSurface_c", "Surface", 7),
                ("moReplaceFace_c", "Last", 9),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Last");
        let at = usize::try_from(name.unwrap().offset).unwrap();
        let entities = entities.into_iter().map(|entity| (at + 1, entity));
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lane.id).entities = entities.collect();
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let Operation::ReplaceFaces(replaced) =
            &timeline_feature(&timeline, "Last").definition.operation
        else {
            panic!("a face replacement")
        };
        let count = |selection: &Selection<_>| match &selection.picks {
            Picks::Named(picks) => picks.as_slice().len(),
            _ => 0,
        };
        let counts = (count(&replaced.faces), count(&replaced.replacement));
        assert_eq!(counts, if known { (2, 1) } else { (0, 0) });
    }
}
