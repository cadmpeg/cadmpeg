//! The boundary of fill surfaces.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds, PatchEdge};
use cadmpeg_ir::design::options::SectionCondition;
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedCurveContact, WalkedEntity};
use crate::carchive::references::ReferenceList;
use crate::resolved_features::profiles::ExactProfiles;

fn side(local: u32) -> Vec<u32> {
    vec![74, 7, 1, 0, local]
}

fn edge() -> WalkedEntity {
    WalkedEntity::Edge(vec![side(1), side(2)])
}

/// The fill surface whose object holds `contacts` and then the list `constraints`.
fn filled(contacts: &[(Option<WalkedEntity>, u32)], constraints: Option<WalkedEntity>) -> Patch {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="7"/><Feature Name="Fill1" id="9"/></Keywords>"#,
        &[
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moFillRefSurface_c", "Fill1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fill1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let contacts = contacts.iter().enumerate();
    let contacts = contacts.map(|(index, (curve, condition))| WalkedCurveContact {
        end: at + 1 + index,
        curve: curve.clone(),
        condition: Some(*condition),
    });
    let mut exact = ExactProfiles::default();
    exact.insert_curve_contacts(&lane.id, contacts.collect());
    let lists = constraints.map(|curve| ReferenceList {
        at: at + 6,
        items: Some(vec![Some(curve)]),
    });
    exact.insert_reference_lists(&lane.id, lists.into_iter().collect());
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Fill1");
    let Operation::Patch(patch) = &feature.definition.operation else {
        panic!("expected a patch")
    };
    (**patch).clone()
}

fn outer(patch: &Patch) -> &[PatchEdge] {
    let PatchBounds::Loops { outer, .. } = &patch.bounds else {
        panic!("expected loops")
    };
    outer
}

#[test]
fn a_fill_surface_meets_each_curve_with_the_condition_of_its_contact() {
    let contacts = [0x10, 0x11, 0x12, 0x17].map(|word| (Some(edge()), word));
    let patch = filled(&contacts, None);
    assert!(matches!(
        outer(&patch)
            .iter()
            .map(|edge| &edge.condition)
            .collect::<Vec<_>>()[..],
        [
            Some(SectionCondition::Free { .. }),
            Some(SectionCondition::Tangent { .. }),
            Some(SectionCondition::Curvature { .. }),
            None
        ]
    ));
    assert!(outer(&patch)
        .iter()
        .all(|edge| matches!(edge.curve.picks, Picks::Named(_))));
    assert_eq!(patch.passing, None);
}

/// A curve without a name leaves only its own segment unread.
#[test]
fn a_fill_surface_keeps_the_curves_beside_one_that_is_unread() {
    let patch = filled(&[(None, 0), (Some(edge()), 0x10)], Some(edge()));
    let [unread, named] = outer(&patch) else {
        panic!("two segments")
    };
    assert_eq!(unread.curve.picks, Picks::Unread);
    assert!(matches!(named.curve.picks, Picks::Named(_)));
    let passing = patch.passing.expect("the constraint curves");
    assert!(matches!(passing.picks, Picks::Named(_)));
}
