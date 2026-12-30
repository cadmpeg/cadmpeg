// SPDX-License-Identifier: Apache-2.0

use super::super::parameter_scope::{
    admit_history_bound_scope_variants, AssumedScopeEnvelope, SupersededScopeEnvelopes,
};
use crate::test_support::history::linked_state as history_state;
use crate::test_support::real;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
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
    let mut scope = DesignParameterScope::try_empty(
        &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Chamfer,
        record_index,
    )
    .unwrap();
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
/// Admits `scopes` and asserts that the last of its envelopes stays, with one
/// loss that names the others.
#[track_caller]
fn assert_the_later_is_assumed(
    scopes: &mut Vec<DesignParameterScope>,
    histories: &[AsmHistory],
    primary: &std::collections::HashSet<(String, u64)>,
) -> AssumedScopeEnvelope {
    let offsets = scopes.iter().map(DesignParameterScope::byte_offset);
    assert_assumed(offsets.max().unwrap(), scopes, histories, primary)
}
#[track_caller]
fn assert_assumed(
    kept_at: u64,
    scopes: &mut Vec<DesignParameterScope>,
    histories: &[AsmHistory],
    primary: &std::collections::HashSet<(String, u64)>,
) -> AssumedScopeEnvelope {
    let kept = scopes.iter().find(|scope| scope.byte_offset() == kept_at);
    let kept = kept.unwrap().clone();
    let offsets = scopes.iter().map(DesignParameterScope::byte_offset);
    let others = offsets.filter(|offset| *offset != kept_at);
    let others = others.collect::<Vec<_>>();
    let superseded =
        with_test_ctx(|ctx| admit_history_bound_scope_variants(ctx, scopes, histories, primary))
            .expect("an assumed envelope");
    assert_eq!(*scopes, [kept]);
    let codes = superseded.losses().map(|loss| loss.code);
    let code = crate::loss::F3dLossCode::FeatureScopeEnvelopeSuperseded;
    assert_eq!(codes.collect::<Vec<_>>(), [code.kind()]);
    let [assumed] = superseded.assumed.as_slice() else {
        panic!("one assumed envelope: {superseded:?}");
    };
    assert_eq!((&assumed.scope, assumed.record_index), (&scopes[0].id, 42));
    assert_eq!(assumed.kept.byte_offset, kept_at);
    let named = assumed.others.iter().map(|other| other.byte_offset);
    assert_eq!(named.collect::<Vec<_>>(), others);
    assumed.clone()
}
#[test]
fn duplicate_scope_envelopes_with_several_transitions_keep_the_primary_or_the_later() {
    let mut scopes = vec![scope(42, 100, 7, 6), scope(42, 200, 9, 8)];
    scopes[1].feature_ordinal = std::num::NonZeroU32::new(2).expect("nonzero ordinal");
    let histories = [history(vec![
        history_state(9, Some(8)),
        history_state(8, Some(7)),
        history_state(7, Some(6)),
        history_state(6, None),
    ])];

    assert_the_later_is_assumed(&mut scopes.clone(), &histories, &Default::default());
    scopes.reverse();
    assert_the_later_is_assumed(&mut scopes.clone(), &histories, &Default::default());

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
    assert_the_later_is_assumed(&mut scopes.clone(), &histories, &primary);

    let mut unbound = scope(42, 300, 20, 19);
    unbound.feature_ordinal = std::num::NonZeroU32::new(3).expect("nonzero ordinal");
    scopes.push(unbound.clone());
    let assumed = assert_assumed(200, &mut scopes, &histories, &Default::default());
    assert!(assumed.kept.resolves);
    let others = assumed.others.iter();
    let others = others.map(|other| (other.byte_offset, other.resolves));
    assert_eq!(others.collect::<Vec<_>>(), [(100, true), (300, false)]);

    let mut one_transition = vec![unbound, scope(42, 200, 7, 6), scope(42, 100, 7, 6)];
    one_transition[1].feature_ordinal = std::num::NonZeroU32::new(2).expect("nonzero ordinal");
    assert_assumed(200, &mut one_transition, &histories, &Default::default());
}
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
            ..Default::default()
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
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("392".to_owned())
            .unwrap();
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
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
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
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("262".to_owned())
            .unwrap();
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
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("404".to_owned())
            .unwrap();
    newer
        .try_edit(|draft| {
            draft.frame_length = 340;
            draft.history_state_id = Some(9);
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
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
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("258".to_owned())
            .unwrap();

    let mut scopes = vec![older, newer];
    with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut scopes, &[], &Default::default())
    })
    .expect("equivalent envelope");

    assert_eq!(scopes.len(), 1);
    assert_eq!(scopes[0].byte_offset(), 200);
}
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
            let mut scope = DesignParameterScope::try_empty(
                &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
                kind.clone(),
                42,
            )
            .unwrap();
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
                cadmpeg_f3d_native::records::feature::direct_face::DesignThickenOperation {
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
    assert_the_later_is_assumed(&mut different, &[], &Default::default());
}
#[test]
fn scope_variants_that_differ_in_suppression_and_payload_keep_the_later() {
    let mut variants = thicken_variants(&[-1.0, -2.0]);
    for (scope, suppressed) in variants.iter_mut().zip([true, false]) {
        scope.tail_flags = Some(
            cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags {
                suppression: [suppressed, false],
                unevaluated: false,
                wide_state: None,
                state_offset: scope.feature_ordinal_offset() + 1,
                no_result: true,
                rolled_back: true,
                no_result_offset: scope.feature_ordinal_offset() + 4,
                envelope_offset: None,
            },
        );
    }
    let mut later_without_flags = variants.clone();
    later_without_flags[1].tail_flags = None;

    let assumed = assert_the_later_is_assumed(&mut variants, &[], &Default::default());
    let [other] = assumed.others.as_slice() else {
        panic!("one other envelope: {assumed:?}");
    };
    assert!(!assumed.kept.tail.is_empty() && !other.tail.is_empty());
    assert_ne!(assumed.kept.tail, other.tail);

    let without_flags =
        assert_the_later_is_assumed(&mut later_without_flags, &[], &Default::default());
    assert_eq!(later_without_flags[0].tail_flags, None);
    assert_eq!(without_flags.others[0].tail, other.tail);
    assert_ne!(without_flags.kept.tail, assumed.kept.tail);
}
#[test]
fn unresolved_position_envelopes_without_references_do_not_end_the_decode() {
    let position = |byte_offset: u64, ordinal: u32, members: Vec<u32>| {
        let mut scope = DesignParameterScope::try_empty(
            &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
            DesignFeatureKind::native("Position"),
            42,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.byte_offset = byte_offset;
                draft.feature_ordinal = std::num::NonZeroU32::new(ordinal).unwrap();
                draft.reference_count_offset = draft.byte_offset + 9;
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(members);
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
    let with_references = vec![position(100, 1, vec![7]), position(300, 2, vec![7])];
    assert_the_later_is_assumed(&mut with_references.clone(), &[], &Default::default());

    let mut scopes = with_references;
    scopes.push(position(500, 3, Vec::new()));
    let superseded = with_test_ctx(|ctx| {
        admit_history_bound_scope_variants(ctx, &mut scopes, &[], &Default::default())
    })
    .unwrap();
    let kept = scopes.iter().map(DesignParameterScope::byte_offset);
    assert_eq!(kept.collect::<Vec<_>>(), [300]);
    assert_eq!(superseded.tail_flags.len(), 1);
    let [assumed] = superseded.assumed.as_slice() else {
        panic!("one assumed envelope: {superseded:?}");
    };
    let others = assumed.others.iter().map(|other| other.byte_offset);
    assert_eq!(others.collect::<Vec<_>>(), [100]);
}
