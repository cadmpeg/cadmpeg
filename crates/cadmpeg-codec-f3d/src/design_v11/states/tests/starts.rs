// SPDX-License-Identifier: Apache-2.0
//! The state before the first item of a history that a stated state holds.

use super::*;

/// The model holds two bodies, and the state 2 of its history, before the one
/// item `x` that changes it, holds the first of them.
#[test]
fn a_walk_charges_the_body_before_the_first_item_as_inferred_in_place_of_unread() {
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 2,
        bodies: 2,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "two bodies");
    let geometry = decoded.ir().geometry.clone();
    let first = geometry.bodies[0].id.clone();
    let mut design = design(&["joint", "x"], "x", geometry.bodies.clone());
    design.ir.geometry = geometry;
    let tails = Tails::from([(
        (STREAM, 11),
        Tail {
            state: Some(3),
            previous: Some(2),
            flags: None,
            history: None,
            linked: &[],
        },
    )]);
    let losses = project_blob(&mut design, &tails, &smbh, &[2]);
    let [joint, x] = ["joint", "x"].map(feature_id);
    assert!(design
        .ir
        .design
        .evaluations
        .iter()
        .any(|evaluation| evaluation.of == after("joint")));
    let inferred = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateInferred.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        inferred,
        [format!(
            "scope test:design:definition#root: the states after features {joint} are inferred: they hold the bodies {first} of FusionAssetName[Active]/Breps.BlobParts/Body1.smbh after state 2, the state before feature {x}, and no timeline item is known to make them."
        )]
    );
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::HistoryStateUnread.kind()),
        "{losses:#?}"
    );
}

#[test]
fn a_body_before_the_first_item_of_a_history_is_charged() {
    let design = design(&["a", "b"], "b", vec![body("1", None)]);
    let stored = [Stored {
        name: "BREP.x.smbh",
        states: &[12, 13, 14],
    }];
    let (entries, _) = walk(
        &design,
        vec![bound(0, 13, Some(12)), bound(0, 14, Some(13))],
        &stored,
    );
    let losses = |held: &[i64]| {
        let held = held
            .iter()
            .map(|state| format!("f3d:asm:state#{state}"))
            .collect();
        let histories = histories(&stored);
        let starts = body_starts(&entries, &histories, &held);
        unstated_starts(&design.scope.definition, &entries, &histories, &starts)
    };
    assert!(losses(&[13, 14]).is_empty());
    let [loss] = losses(&[12, 13, 14]).try_into().expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
    for named in [
        design.scope.definition.as_str(),
        feature_id("a").as_str(),
        "state 12 of BREP.x.smbh",
    ] {
        assert!(loss.message.contains(named), "{}", loss.message);
    }
}
