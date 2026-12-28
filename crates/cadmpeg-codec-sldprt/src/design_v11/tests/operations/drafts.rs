// SPDX-License-Identifier: Apache-2.0
//! The operands of drafts that the archive walk reads.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::dressup::Draft;
use cadmpeg_ir::design::selection::Picks;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::reader::{WalkedDraft, WalkedEntity};
use crate::loss::SldprtLossCode;
use crate::resolved_features::drafts::DraftOperands;
use crate::resolved_features::profiles::ExactProfiles;

/// The draft whose object names the plane and `members`, and whether the sense of its pull is
/// noted as assumed.
fn drafted(members: Vec<Option<WalkedEntity>>) -> (Draft, bool) {
    let (draft, codes) = drafted_with(members, None);
    let assumed = SldprtLossCode::DesignDraftPullSenseAssumed.kind();
    (draft, codes.contains(&assumed))
}

/// [`drafted`] where the scan of the lane reads `stored`, with the codes of its notes.
fn drafted_with(
    members: Vec<Option<WalkedEntity>>,
    stored: Option<DraftOperands>,
) -> (Draft, Vec<cadmpeg_ir::report::loss::LossKind>) {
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
        sides: vec![1],
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).drafts = vec![draft];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    if let Some(stored) = stored {
        let mut records = native.feature_histories[0].features.iter();
        let record = records.find(|record| record.name == "Draft1");
        objects.drafts.insert(record.unwrap().id.clone(), stored);
    }
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Draft1");
    let Operation::Draft(draft) = &feature.definition.operation else {
        panic!("expected a draft")
    };
    let codes = typed.operations.iter().map(|note| note.code.clone());
    ((**draft).clone(), codes.collect())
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
    let (draft, codes) = drafted_with(vec![edge], None);
    let parting = draft.parting.as_ref().expect("edges");
    assert!(matches!(parting.picks, Picks::Named(_)));
    assert!(draft.neutral.is_none() && draft.pull.is_some());
    // The object states no faces. The draft takes those beside its edges.
    assert_eq!(draft.sets[0].faces, None);
    assert_eq!(draft.sets[0].fixed.as_ref(), Some(parting));
    let names = draft.native_options.keys().map(ToString::to_string);
    assert_eq!(names.collect::<Vec<_>>(), ["sldprt:edge_sides"]);
    let code = SldprtLossCode::DesignDraftSideNative.kind();
    assert!(codes.contains(&code));
}

#[test]
fn a_draft_with_an_unread_member_states_none() {
    let face = Some(WalkedEntity::Face(side(1)));
    let (draft, assumed) = drafted(vec![face, None]);
    assert!(draft.neutral.is_none());
    assert!(!assumed);
}

/// A draft can take its pull and its faces from the scan of the lane, whose
/// roles can be assumed.
#[test]
fn a_draft_with_scanned_operands_keeps_the_assumption_of_their_roles() {
    for roles_assumed in [false, true] {
        let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
        let stored = DraftOperands {
            anchor: None,
            faces: Vec::new(),
            pull_direction: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
            roles_assumed,
        };
        let (draft, codes) = drafted_with(vec![edge], Some(stored));
        let pull = draft.pull.expect("a pull");
        assert!(pull.resolved.is_some());
        let assumed = SldprtLossCode::FeatureDraftAddressedRolesAssumed.kind();
        assert_eq!(codes.contains(&assumed), roles_assumed);
        let sense = SldprtLossCode::DesignDraftPullSenseAssumed.kind();
        assert!(!codes.contains(&sense));
    }
}
