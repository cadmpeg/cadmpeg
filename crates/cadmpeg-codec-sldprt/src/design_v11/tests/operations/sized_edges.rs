// SPDX-License-Identifier: Apache-2.0
//! The edges of a variable fillet.

use super::*;
use crate::carchive::reader::{WalkedEntity, WalkedList};
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::ops::dressup::FilletSet as Set;

/// The second list of a variable fillet holds its sizes at vertices, so the lists are not those of
/// a fillet with one radius.
#[test]
fn a_variable_fillet_takes_the_edges_of_its_first_list() {
    let side = |local: u32| vec![74, 5, 7, 0, local];
    let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
    let face = Some(WalkedEntity::Face(side(1)));
    for (class, members, known) in [
        ("VarFillet_c", vec![edge.clone()], true),
        ("VarFillet_c", vec![None], false),
        ("VarFillet_c", vec![edge.clone(), face], false),
        ("VarFillet_c", vec![edge.clone(), None], false),
        ("Fillet_c", vec![edge], false),
    ] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Feature Name="Last" id="9"/></Keywords>"#,
            &[("moExtrusion_c", "Boss", 5), (class, "Last", 9)],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Last");
        let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
        let lists = [members, vec![None, None], vec![], vec![], vec![]].into_iter();
        let lists = lists.map(|members| WalkedList { at, members });
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lane.id).fillet_lists = lists.collect();
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let Operation::Fillet(fillet) = &timeline_feature(&timeline, "Last").definition.operation
        else {
            panic!("a fillet")
        };
        let [Set::Edges { edges, .. }] = &fillet.sets[..] else {
            panic!("one set of edges")
        };
        assert_eq!(matches!(edges.picks, Picks::Named(_)), known, "{class}");
    }
}
