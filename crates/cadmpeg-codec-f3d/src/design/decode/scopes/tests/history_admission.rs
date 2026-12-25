// SPDX-License-Identifier: Apache-2.0

use super::super::parameter_scope::{admit_history_bound_scope_variants, SupersededScopeEnvelopes};
use crate::history_records::AsmHistory;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use crate::test_support::history::linked_state as history_state;
use crate::test_support::real;
fn with_test_ctx<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[0],
        &cadmpeg_core::decode::DecodePolicy::default(),
        run,
    )
}
fn history(states: Vec<crate::test_support::history::State>) -> AsmHistory {
    crate::test_support::history::history("history".into(), 0, None, false, states)
}
fn scope(
    record_index: u32,
    byte_offset: u64,
    state_id: i64,
    previous_state_id: i64,
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
        crate::records::feature::scope::DesignFeatureKind::Chamfer,
        record_index,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = byte_offset;
            draft.history_state_id = Some(state_id);
            draft.previous_history_state_id = Some(previous_state_id);
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}
#[test]
fn equivalent_scope_json_refuses_nested_depth_limit() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    let dimension = ResourceDimension::RecursionDepth;
    let operation = "f3d scope variant provenance depth";
    let arena = DecodeArena::new();
    let error = cadmpeg_test_support::refusal::resource_limit_at(dimension, operation, |cap| {
        let mut scopes = vec![scope(42, 100, 7, 6), scope(42, 200, 9, 8)];
        let mut policy = DecodePolicy::default();
        policy.limits.max_recursion_depth = cap;
        let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
        let result =
            admit_history_bound_scope_variants(&ctx, &mut scopes, &[], &Default::default());
        if result.is_err() {
            assert_eq!(scopes.len(), 2);
        }
        result
    });
    assert!(matches!(error, CodecError::ResourceLimit(failure)
        if failure.dimension == dimension && failure.operation == operation));
}
#[test]
fn retains_the_unique_history_bound_scope_envelope() {
    let mut scopes = vec![scope(42, 200, 9, 8), scope(42, 100, 7, 6)];
    let histories = [history(vec![
        history_state(7, Some(6)),
        history_state(6, None),
    ])];

    with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut scopes, &histories, &Default::default())
    })
    .expect("unique envelope");

    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].byte_offset(), 100);
}
#[test]
fn refuses_duplicate_scope_envelopes_without_one_history_binding() {
    let mut scopes = vec![scope(42, 100, 7, 6), scope(42, 200, 9, 8)];
    scopes[1].feature_ordinal = std::num::NonZeroU32::new(2).expect("nonzero ordinal");
    let histories = [history(vec![
        history_state(9, Some(8)),
        history_state(8, Some(7)),
        history_state(7, Some(6)),
        history_state(6, None),
    ])];

    assert!(with_test_ctx(|ctx| admit_history_bound_scope_variants(
        ctx,
        &mut scopes.clone(),
        &histories,
        &Default::default()
    ))
    .is_err());

    for byte_offset in [100, 200] {
        let primary = std::collections::HashSet::from([("f3d:stream".to_owned(), byte_offset)]);
        let mut selected = scopes.clone();
        let superseded = with_test_ctx(|ctx| {
            admit_history_bound_scope_variants(ctx, &mut selected, &histories, &primary)
        })
        .expect("primary envelope");
        assert_eq!(superseded.primary_indexed, 1);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].byte_offset(), byte_offset);
    }

    let primary = std::collections::HashSet::from([
        ("f3d:stream".to_owned(), 100),
        ("f3d:stream".to_owned(), 200),
    ]);
    assert!(with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut scopes, &histories, &primary)
    })
    .is_err());
}
/// Where several envelopes of a record are history-bound, the primary-indexed
/// envelope is kept and the loss counts the envelopes that differ from it in
/// payload or in their current or effective preceding history state.
#[test]
fn several_history_bound_envelopes_count_only_those_that_differ_from_the_primary() {
    let histories = [history(vec![
        history_state(9, Some(8)),
        history_state(8, Some(7)),
        history_state(7, Some(6)),
        history_state(6, None),
    ])];
    let mut renumbered = scope(43, 400, 7, 6);
    renumbered.feature_ordinal = std::num::NonZeroU32::new(2).expect("nonzero ordinal");
    let mut scopes = vec![
        scope(42, 100, 7, 6),
        scope(42, 200, 7, 6),
        scope(43, 300, 7, 6),
        renumbered,
        scope(43, 500, 7, 6),
        scope(44, 600, 9, 8),
        scope(44, 700, 7, 6),
    ];
    let primary = std::collections::HashSet::from(
        [100, 300, 600].map(|byte_offset| ("f3d:stream".to_owned(), byte_offset)),
    );

    let superseded = with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut scopes, &histories, &primary)
    })
    .expect("primary-indexed envelopes");

    assert_eq!(
        superseded,
        SupersededScopeEnvelopes {
            primary_indexed: 2,
            tail_flags: Vec::new(),
        }
    );
    assert_eq!(
        scopes
            .iter()
            .map(DesignParameterScope::byte_offset)
            .collect::<Vec<_>>(),
        [100, 300, 600]
    );
}
#[test]
fn retains_later_equivalent_scope_envelope_without_history_binding() {
    let mut older = scope(42, 100, 7, 6);
    older.class_tag =
        crate::records::references::DesignClassTag::try_from("392".to_owned()).unwrap();
    older
        .try_edit(|draft| {
            draft.frame_length = 260;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    older.feature_ordinal = std::num::NonZeroU32::new(1).expect("nonzero ordinal");
    older
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                vec![101, 102, 103],
                vec![110, 120, 130],
                "reference_members",
            )
            .unwrap();
            draft.reference_count_offset = *draft.reference_members.offsets().next().unwrap() - 5;
            draft.layout_fixture_frame();
        })
        .unwrap();
    older.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("262".to_owned()).unwrap();
    let mut newer = older.clone();
    newer.id = "f3d:stream:design-parameter-scope#200".into();
    newer
        .try_edit(|draft| {
            draft.byte_offset = 200;
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_frame();
        })
        .unwrap();
    newer.class_tag =
        crate::records::references::DesignClassTag::try_from("404".to_owned()).unwrap();
    newer
        .try_edit(|draft| {
            draft.frame_length = 340;
            draft.history_state_id = Some(9);
            draft.reference_members = crate::records::identity::ReferenceRun::from_columns(
                draft.reference_members.values().copied().collect(),
                vec![210, 220, 230],
                "reference_members",
            )
            .unwrap();
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.reference_count_offset = *draft.reference_members.offsets().next().unwrap() - 5;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    newer.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("258".to_owned()).unwrap();

    let mut scopes = vec![older, newer];
    with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut scopes, &[], &Default::default())
    })
    .expect("equivalent envelope");

    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].byte_offset(), 200);
}
/// `copies` same-index `kind` envelopes without a history binding, at byte
/// offsets 100, 200 and on. `fill` completes the envelope with its copy number.
fn relocated_variants(
    kind: &DesignFeatureKind,
    copies: usize,
    fill: impl Fn(&mut DesignParameterScope, usize),
) -> Vec<DesignParameterScope> {
    (100_u64..)
        .step_by(100)
        .take(copies)
        .enumerate()
        .map(|(copy, byte_offset)| {
            let mut scope = DesignParameterScope::empty(
                &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
                kind.clone(),
                42,
            );
            scope
                .try_edit(|draft| {
                    draft.byte_offset = byte_offset;
                    draft.reference_count_offset = draft.byte_offset + 9;
                    draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                    draft.layout_fixture_frame();
                })
                .unwrap();
            fill(&mut scope, copy);
            scope
        })
        .collect()
}
/// Same-index Thicken envelopes as `relocated_variants` places them, one per
/// signed thickness of `thicknesses`.
fn thicken_variants(thicknesses: &[f64]) -> Vec<DesignParameterScope> {
    relocated_variants(
        &DesignFeatureKind::Thicken,
        thicknesses.len(),
        |scope, copy| {
            let at = scope.byte_offset();
            let DesignScopePayloadMut::Thicken(slot) = scope.payload_mut() else {
                panic!("a Thicken scope holds a Thicken payload");
            };
            *slot = Some(
                crate::records::feature::direct_face::DesignThickenOperation {
                    signed_thickness: Some(real(thicknesses[copy])),
                    thickness_record_index: 74,
                    thickness_offset: Some(at + 40),
                    symmetric: false,
                    tangent_chain: true,
                    ..Default::default()
                },
            );
        },
    )
}
/// The payload comparison states every difference of a checked float: the
/// later of two envelopes equal but for provenance is retained, and two
/// envelopes whose thicknesses differ in the last place stay unresolved.
#[test]
fn scope_variants_that_differ_in_a_payload_float_are_not_equivalent() {
    let mut equivalent = thicken_variants(&[-1.0, -1.0]);
    with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut equivalent, &[], &Default::default())
    })
    .expect("equivalent envelopes");
    assert_eq!(equivalent.len(), 1);
    assert_eq!(equivalent[0].byte_offset(), 200);

    let mut different = thicken_variants(&[-1.0, -1.0 - f64::EPSILON]);
    assert!(with_test_ctx(|ctx| admit_history_bound_scope_variants(
        ctx,
        &mut different,
        &[],
        &Default::default()
    ))
    .is_err());
}
/// Envelopes that differ in suppression and in their payload stay unresolved
/// without a history binding or a primary-indexed envelope.
#[test]
fn scope_variants_that_differ_in_suppression_and_payload_are_unresolved() {
    let mut variants = thicken_variants(&[-1.0, -2.0]);
    for (scope, suppressed) in variants.iter_mut().zip([true, false]) {
        scope.tail_flags = Some(crate::records::feature::scope::DesignScopeTailFlags {
            suppression: [suppressed, false],
            unevaluated: false,
            wide_state: None,
            state_offset: scope.feature_ordinal_offset() + 1,
            no_result: true,
            rolled_back: true,
            no_result_offset: scope.feature_ordinal_offset() + 4,
            envelope_offset: None,
        });
    }
    assert!(with_test_ctx(|ctx| admit_history_bound_scope_variants(
        ctx,
        &mut variants,
        &[],
        &Default::default()
    ))
    .is_err());
}
/// Two Position envelopes without ordered references that differ and that
/// nothing selects are not decoded, and an envelope with references stays.
#[test]
fn unresolved_position_envelopes_without_references_do_not_end_the_decode() {
    let position = |byte_offset: u64, ordinal: u32, members: Vec<u32>| {
        let mut scope = DesignParameterScope::empty(
            &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
            DesignFeatureKind::native("Position"),
            42,
        );
        scope
            .try_edit(|draft| {
                draft.byte_offset = byte_offset;
                draft.feature_ordinal = std::num::NonZeroU32::new(ordinal).unwrap();
                draft.reference_count_offset = draft.byte_offset + 9;
                draft.reference_members =
                    crate::records::identity::ReferenceRun::unlocated(members);
                draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                draft.layout_fixture_frame();
            })
            .unwrap();
        scope
    };
    for (variants, kept, left_out) in [
        (
            vec![position(100, 1, Vec::new()), position(300, 2, Vec::new())],
            Vec::new(),
            "2 duplicate",
        ),
        (
            vec![position(100, 1, vec![7]), position(300, 2, Vec::new())],
            vec![100],
            "1 duplicate",
        ),
        (
            vec![
                position(100, 1, vec![7]),
                position(300, 2, Vec::new()),
                position(500, 1, vec![7]),
            ],
            vec![500],
            "1 duplicate",
        ),
    ] {
        let mut scopes = variants;
        let superseded = with_test_ctx(|ctx| {
            admit_history_bound_scope_variants(ctx, &mut scopes, &[], &Default::default())
        })
        .unwrap();
        assert_eq!(
            scopes
                .iter()
                .map(DesignParameterScope::byte_offset)
                .collect::<Vec<_>>(),
            kept
        );
        let losses = superseded.losses().collect::<Vec<_>>();
        assert!(
            matches!(losses.as_slice(), [loss] if loss.message.starts_with(left_out)),
            "{losses:?}"
        );
    }
    let mut with_references = vec![position(100, 1, vec![7]), position(300, 2, vec![7])];
    assert!(with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut with_references, &[], &Default::default())
    })
    .is_err());
}
