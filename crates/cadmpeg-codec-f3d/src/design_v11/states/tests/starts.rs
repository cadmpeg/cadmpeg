// SPDX-License-Identifier: Apache-2.0
//! The state before the first item of a history that a stated state holds.

use super::*;
use crate::test_support::zip_fixture::manifest_archive;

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

/// [`project_blob`] of a document with the parameter scopes `scopes`, with the
/// features whose bodies its states give.
pub(super) fn project_scopes(
    design: &mut Design,
    tails: &Tails<'_>,
    smbh: &[u8],
    body_states: &[i64],
    scopes: Vec<cadmpeg_f3d_native::records::feature::scope::DesignParameterScope>,
) -> (Vec<LossNote>, crate::design_v11::StatedOutputs) {
    let records = crate::design_v11::records::Records {
        design_parameter_scopes: scopes,
        ..Default::default()
    };
    project_records(design, tails, smbh, body_states, (records, "Body1.smbh"))
}

/// [`project_blob`] of a document with the records `records`, with the features
/// whose bodies its states give. The file `blob` stores the
/// history, and each scope binds it where the name has the form of a BREP blob.
pub(super) fn project_records(
    design: &mut Design,
    tails: &Tails<'_>,
    smbh: &[u8],
    body_states: &[i64],
    (records, blob): (crate::design_v11::records::Records, &str),
) -> (Vec<LossNote>, crate::design_v11::StatedOutputs) {
    let path = format!("FusionAssetName[Active]/Breps.BlobParts/{blob}");
    let bytes = manifest_archive(&[(path.as_str(), smbh)]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("the archive opens");
    let scan = crate::container::scan(&ctx, root).expect("the archive scans");
    let fidelity = SourceFidelity::new(Sha256Digest::digest(b""));
    let source = crate::design_v11::states::HistorySource::Member(&scan);
    let stored = crate::design_v11::states::histories(source)
        .expect("the archive reads")
        .unwrap_or_default();
    let scope_histories = records
        .design_parameter_scopes
        .iter()
        .map(|scope| (scope.id.clone(), format!("f3d:Breps/{blob}:asm-history")))
        .collect();
    let history_owners = std::collections::HashMap::new();
    let walk = crate::design_v11::Walk {
        histories: source,
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let body_states = stored
        .iter()
        .flat_map(|history| {
            body_states
                .iter()
                .filter_map(move |state| history.states.get(state).cloned())
        })
        .collect();
    let records = crate::design_v11::records::Records {
        body_states,
        ..records
    };
    let mut losses = Vec::new();
    let projection = project(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut design.ir,
        (&records, &walk),
        &design.scope,
        tails,
        &mut losses,
    )
    .expect("the states project");
    assert!(projection.carried.is_empty());
    (losses, projection.stated_outputs)
}

/// The names of the items of a timeline of `items` that still report one
/// unbound output once the states are stated. Each item changed the first of
/// three bodies, of which state `n` holds the first `n - 1`.
fn reported(items: &[(&'static str, Option<i64>)]) -> Vec<&'static str> {
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 3,
        bodies: 3,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "three bodies");
    let geometry = decoded.ir().geometry.clone();
    let first = geometry.bodies[0].id.clone();
    let names = items.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let mut design = design(&names, names[names.len() - 1], geometry.bodies.clone());
    design.ir.geometry = geometry;
    let mut tails = Tails::new();
    let mut scopes = Vec::new();
    let mut losses = Vec::new();
    for (record, (name, state)) in (10_u32..).zip(items) {
        if let Some(state) = *state {
            let tail = Tail {
                state: Some(state),
                previous: Some(state - 1),
                flags: None,
                history: None,
                linked: &[],
            };
            tails.insert((STREAM, u64::from(record)), tail);
        }
        let id = format!("{STREAM}:design-parameter-scope#{record}");
        let mut scope =
            DesignParameterScope::try_empty(&id, DesignFeatureKind::Extrude, record).unwrap();
        scope.unbound_outputs = vec![first.clone()];
        scopes.push(scope);
        losses.push(F3dLossCode::FeatureOutputBodyUnbound.note(format!(
            "{} has 1 affected body slot(s) without a unique active body in its BREP namespace.",
            feature_id(name)
        )));
    }
    let reports = losses.clone();
    let (_, outputs) = project_scopes(&mut design, &tails, &smbh, &[2], scopes);
    outputs.note(&mut losses);
    names
        .into_iter()
        .zip(reports)
        .filter(|(_, report)| losses.contains(report))
        .map(|(name, _)| name)
        .collect()
}

/// No state follows the current item `y`. The state after `x` is a stored
/// state, and the walk infers the one before it.
#[test]
fn an_unbound_output_stays_reported_where_the_walk_infers_the_state() {
    assert_eq!(
        reported(&[("x", Some(2)), ("y", Some(3))]),
        ["y"],
        "each state is stored"
    );
    assert_eq!(
        reported(&[("joint", None), ("x", Some(3)), ("y", Some(4))]),
        ["joint", "y"],
        "a body that no item makes"
    );
    assert_eq!(
        reported(&[("x", Some(2)), ("joint", None), ("y", Some(4))]),
        ["joint", "y"],
        "a gap"
    );
    assert_eq!(
        reported(&[("x", Some(2)), ("a", None), ("y", Some(4))]),
        ["a", "y"],
        "an item that takes a gap"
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
