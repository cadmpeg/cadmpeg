//! The operands of drafts that the archive walk reads.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::dressup::Draft;
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedDraft, WalkedEntity};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;

/// The draft whose object names the plane and `members`, and whether the sense of its pull is
/// noted as assumed.
fn drafted(members: Vec<Option<WalkedEntity>>) -> (Draft, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Boss1" id="7"/><Feature Name="Draft1" id="9"><Dimension Name="D1">3deg</Dimension></Feature></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 5),
            ("moExtrusion_c", "Boss1", 7),
            ("moDraft_c", "Draft1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let draft = WalkedDraft {
        feature: 9,
        direction: Some(WalkedEntity::Datum(5)),
        members,
    };
    let mut exact = ExactProfiles::default();
    exact.insert_drafts(&lane.id, vec![draft]);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Draft1");
    let Operation::Draft(draft) = &feature.definition.operation else {
        panic!("expected a draft")
    };
    let code = SldprtLossCode::DesignDraftPullSenseAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == code);
    ((**draft).clone(), assumed)
}

fn side(local: u32) -> Vec<u32> {
    vec![74, 7, 1, 0, local]
}

#[test]
fn a_draft_of_faces_has_its_direction_as_the_neutral_plane() {
    let faces = [1, 2].map(|local| Some(WalkedEntity::Face(side(local))));
    let (draft, assumed) = drafted(faces.to_vec());
    let faces = draft.sets[0].faces.as_ref().expect("faces");
    assert!(matches!(&faces.picks, Picks::Named(picks) if picks.as_slice().len() == 2));
    assert!(draft.neutral.is_some() && draft.pull.is_some());
    assert_eq!(draft.parting, None);
    assert!(assumed);
}

#[test]
fn a_draft_of_edges_has_them_as_its_parting_line() {
    let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
    let (draft, _) = drafted(vec![edge]);
    let parting = draft.parting.as_ref().expect("edges");
    assert!(matches!(parting.picks, Picks::Named(_)));
    assert!(draft.neutral.is_none() && draft.pull.is_some());
    let faces = draft.sets[0].faces.as_ref().expect("unread faces");
    assert_eq!(faces.picks, Picks::Unread);
}

#[test]
fn a_draft_with_an_unread_member_states_none() {
    let face = Some(WalkedEntity::Face(side(1)));
    let (draft, assumed) = drafted(vec![face, None]);
    assert!(draft.neutral.is_none());
    assert!(!assumed);
}
