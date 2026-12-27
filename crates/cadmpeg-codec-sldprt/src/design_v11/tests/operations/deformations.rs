// SPDX-License-Identifier: Apache-2.0
//! The faces that a deform or a freeform shapes.

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

#[test]
fn a_deformation_moves_the_faces_that_its_object_names() {
    let face = |source: u32| Some(WalkedEntity::Face(vec![40, source, 7, 0, 1]));
    for class in ["moDeform_c", "moPPGordonFeature_c"] {
        // The curves and points of the deformation give no face.
        for (entities, known) in [
            (vec![None, Some(WalkedEntity::Datum(5)), face(5)], true),
            (vec![face(5), face(999)], false),
            (vec![None], false),
        ] {
            let ir = part_with_history(
                br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Feature Name="Last" id="9"/></Keywords>"#,
                &[("moExtrusion_c", "Boss", 5), (class, "Last", 9)],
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
            let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
            let Operation::MoveFaces(moved) =
                &timeline_feature(&timeline, "Last").definition.operation
            else {
                panic!("a face move")
            };
            assert_eq!(matches!(moved.faces.picks, Picks::Named(_)), known);
            let code = SldprtLossCode::DesignDeformationNative.kind();
            assert!(typed.operations.iter().any(|note| note.code == code));
        }
    }
}
