// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn an_admitted_suppressed_group_scope_keeps_the_preceding_evaluation() {
    let mut design = design(&["a", "group"], "group", Vec::new());
    design.ir.design.features[1].suppressed =
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(true));
    let stored = [Stored {
        name: "BREP.x",
        states: &[1],
    }];
    let histories = histories(&stored);
    let mut tails = stateless_tails(&[11]);
    tails.get_mut(&(STREAM, 11)).unwrap().flags = Some(DesignScopeTailFlags {
        suppression: [true, false],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: true,
        rolled_back: false,
        no_result_offset: 0,
        envelope_offset: None,
    });
    tails.insert(
        (STREAM, 10),
        Tail {
            state: Some(1),
            previous: None,
            flags: None,
            history: None,
            linked: &[],
        },
    );
    let fidelity = no_fidelity();
    crate::test_support::with_decode_context(|ctx| {
        let pairs = std::collections::HashMap::new();
        let mut losses = Vec::new();
        let mut head_consumed = std::collections::BTreeMap::new();
        let shared_ids = crate::design_v11::states::SharedDocumentIds::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        );
        let reader = Reader {
            pose_gap: &mut None,
            workers: 1,
            projected_ends: 0,
            ctx,
            ir: &design.ir,
            fidelity: &fidelity,
            scope: &design.scope,
            tails: &tails,
            owned: &crate::design_v11::states::owned::Items::default(),
            unread: &mut std::collections::BTreeMap::new(),
            pairs: &pairs,
            bindings: &[],
            body_states: &BTreeSet::new(),
            evidence: crate::design_v11::states::unchanged::Evidence::default(),
            shared_ids: &shared_ids,
            digests: crate::design_v11::states::DigestCache::default(),
            losses: &mut losses,
            head_consumed: &mut head_consumed,
            head_working: &mut BTreeSet::new(),
            inferred: &mut BTreeSet::new(),
        };
        let entries = design
            .scope
            .members
            .iter()
            .enumerate()
            .map(|(position, member)| {
                reader
                    .entry(member, position, &histories, None)
                    .unwrap()
                    .unwrap()
            })
            .collect::<Vec<_>>();
        assert!(entries[1].stateless);
        assert_eq!(entries[1].kind, Kind::NoState);
        assert!(tails.contains_key(&(STREAM, 11)));
        let outcome = run(
            &design,
            entries.into_iter().map(|entry| entry.kind).collect(),
            &stored,
            &[Ok(read(1, Topology::default(), Vec::new()))],
            &[Consumed::default()],
            &fidelity,
        );
        assert!(outcome.losses.is_empty(), "{:#?}", outcome.losses);
        let [evaluation] = outcome.evaluations.as_slice() else {
            panic!("one stored evaluation: {:#?}", outcome.evaluations);
        };
        assert_eq!(evaluation.of, after("a"));
        assert_eq!(
            content(evaluation).0,
            &StateBase::Current(design.scope.at.clone())
        );
    });
}
