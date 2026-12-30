// SPDX-License-Identifier: Apache-2.0
//! The path of a sweep along edges of the model.

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

#[test]
fn a_sweep_along_edges_takes_those_of_its_second_group() {
    let side = |local: u32| vec![74, 5, 7, 0, local];
    let edge = |first| WalkedEntity::Edge(vec![side(first), side(first + 1)]);
    let face = WalkedEntity::Face(side(1));
    let section = || vec![edge(1)];
    for (groups, known) in [
        (vec![section(), vec![edge(2), edge(3)]], 2),
        (vec![section(), vec![edge(2), face]], 0),
        (vec![section()], 0),
    ] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Feature Name="Last" id="9"/></Keywords>"#,
            &[
                ("moExtrusion_c", "Boss", 5),
                ("moSweepRefSurface_c", "Last", 9),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let name = lane.names.iter().find(|name| name.value == "Last");
        let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
        let mut exact = ExactProfiles::default();
        let groups = groups.into_iter().map(|group| (at, group));
        walk_of(&mut exact, &lane.id).groups = groups.collect();
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Last").definition.operation
        else {
            panic!("a sweep")
        };
        let count = match &sweep.path.picks {
            Picks::Named(picks) => picks.as_slice().len(),
            _ => 0,
        };
        assert_eq!(count, known);
    }
}
