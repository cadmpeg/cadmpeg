// SPDX-License-Identifier: Apache-2.0

use crate::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, Product, ResourceLimits,
};

#[test]
fn a_task_and_a_scratch_session_keep_the_demand_of_their_parent() {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let demand = DecodeDemand::everything().without(Product::StoredStates);
    let ctx = DecodeContext::new(&arena, &policy, demand);
    let task_arena = DecodeArena::new();
    assert_eq!(ctx.checkpoint().resume(&task_arena).demand(), demand);
    let lent = ctx.with_arena(&task_arena, DecodeContext::demand);
    assert_eq!(lent, demand);
    let scratch = ctx
        .scratch(0, |scratch| Ok(scratch.demand()))
        .expect("the parent stands")
        .expect("no limit is met");
    assert_eq!(scratch, demand);
}

#[test]
fn decode_trace_replays_charges_in_order_without_partial_commit() {
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 13,
            ..ResourceLimits::default()
        },
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    task.charge_entities(5, "first").unwrap();
    task.charge_entities(7, "second").unwrap();
    let trace = task.take_trace();
    ctx.charge_entities(2, "prior work").unwrap();
    assert!(!ctx.accept_trace(&trace));
    assert!(ctx.resource_refusal().is_none());
    ctx.charge_entities(11, "unchanged remainder").unwrap();
}

#[test]
fn decode_trace_applies_nested_depth_relative_to_its_composition_site() {
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 2,
            ..ResourceLimits::default()
        },
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    {
        let _first = task.enter_nested("first").unwrap();
        let _second = task.enter_nested("second").unwrap();
    }
    let trace = task.take_trace();
    assert!(ctx.accept_trace(&trace));
    let _outer = ctx.enter_nested("outer").unwrap();
    assert!(!ctx.accept_trace(&trace));
    let _remaining = ctx.enter_nested("remaining").unwrap();
}

#[test]
fn decode_trace_accepts_changed_allowance_only_when_decisions_match() {
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_retained_bytes: 100,
            ..ResourceLimits::default()
        },
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    let available = task.retained_allowance();
    task.observe_retained_allowance(available, 40);
    task.observe_retained_allowance(available - 40, 30);
    let trace = task.take_trace();
    ctx.retain_bytes(20, "earlier output").unwrap();
    assert!(ctx.accept_trace(&trace));
    ctx.retain_bytes(20, "more output").unwrap();
    assert!(!ctx.accept_trace(&trace));
    assert_eq!(ctx.retained_bytes_available(), 60);
}

#[test]
fn decode_checkpoint_is_send_sync_and_tasks_use_independent_counters() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<super::DecodeCheckpoint>();
    assert_send_sync::<super::DecodeTrace>();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let checkpoint = ctx.checkpoint();
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let task_arena = DecodeArena::new();
                let task = checkpoint.resume(&task_arena);
                task.charge_entities(19, "parallel task").unwrap();
            })
            .join()
            .unwrap();
    });
    assert_eq!(ctx.checkpoint().state.entities, 0);
}

#[test]
fn decode_trace_compacts_charges_and_balanced_nesting_between_observations() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    for _ in 0..3 {
        let _depth = task.enter_nested("nested item").unwrap();
        task.charge_entities(1, "item").unwrap();
        task.retain_bytes(3, "item bytes").unwrap();
    }
    let trace = task.take_trace();
    assert_eq!(trace.events.len(), 1);
    assert!(ctx.accept_trace(&trace));
    assert_eq!(ctx.checkpoint().state.entities, 3);
    assert_eq!(ctx.checkpoint().state.retained, 9);
    assert_eq!(ctx.checkpoint().state.depth, 0);
}

#[test]
fn decode_trace_compaction_keeps_retained_observations_in_order() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    task.retain_bytes(13, "before observation").unwrap();
    assert_eq!(
        task.retained_bytes_available(),
        DecodePolicy::default()
            .limits
            .max_retained_bytes
            .min(crate::decode::policy::RETAINED_BASE)
            - 13
    );
    task.retain_bytes(17, "after observation").unwrap();
    let trace = task.take_trace();
    assert_eq!(trace.events.len(), 3);
    assert!(ctx.accept_trace(&trace));
    ctx.retain_bytes(1, "prior output").unwrap();
    assert!(!ctx.accept_trace(&trace));
}

#[test]
fn decode_context_temporary_arena_commits_charges_and_refusal() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 7,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let temporary = DecodeArena::new();
    let error = ctx
        .with_arena(&temporary, |local| {
            local.charge_entities(5, "scratch entities")?;
            local.charge_entities(3, "scratch refusal")
        })
        .unwrap_err();
    let crate::CodecError::ResourceLimit(limit) = error else {
        panic!("must refuse");
    };
    assert_eq!(ctx.checkpoint().state.entities, 5);
    assert_eq!(ctx.resource_refusal(), Some(limit));
    assert_eq!(limit.operation, "scratch refusal");
}

#[test]
fn decode_context_temporary_arena_commits_trace_and_space_ids() {
    use crate::decode::{ByteRange, View};
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    let temporary = DecodeArena::new();
    let space = task.with_arena(&temporary, |local| {
        local.charge_entities(11, "temporary entities").unwrap();
        local
            .register_slice(View::over_retained(b"abc"), ByteRange { start: 0, end: 2 })
            .unwrap()
            .space()
    });
    assert_eq!(space.index(), 1);
    let trace = task.take_trace();
    assert!(ctx.accept_trace(&trace));
    assert_eq!(ctx.checkpoint().state.entities, 11);
    assert_eq!(ctx.checkpoint().spaces, 1);
}

#[test]
fn decode_trace_refused_task_releases_its_recording() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 13,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    task.charge_entities(11, "before refusal").unwrap();
    assert!(task.charge_entities(3, "refused charge").is_err());
    let trace = task.take_trace();
    assert_eq!(trace.retained_bytes_estimate(), 0);
    assert!(!ctx.accept_trace(&trace));
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn decode_trace_rebinds_member_spaces_after_prior_expansion() {
    use crate::decode::{ExpandSpec, View};
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    let expand = |ctx: &DecodeContext<'_>| {
        let mut stream = ctx.begin_expand(ExpandSpec::Exact(3)).unwrap();
        stream.write(b"abc").unwrap();
        stream.finalize().unwrap().space()
    };
    let mut first = expand(&task);
    let mut second = expand(&task);
    let mut inherited = View::over_retained(b"abc").space();
    let trace = task.take_trace();
    expand(&ctx);
    assert!(!ctx.accept_trace(&trace));
    assert!(ctx.accept_trace_rebinding(&trace, |spaces| {
        assert!(!spaces.is_identity());
        spaces.rebind(&mut first);
        spaces.rebind(&mut second);
        spaces.rebind(&mut inherited);
        true
    }));
    assert_eq!(first.index(), 2);
    assert_eq!(second.index(), 3);
    assert_eq!(inherited.index(), 0);
    assert_eq!(ctx.checkpoint().spaces, 3);
    assert_eq!(ctx.checkpoint().state.decompressed, 9);
}

#[test]
fn a_detached_trace_charges_every_fork_and_numbers_no_space() {
    use crate::decode::ExpandSpec;
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let origin = ctx.checkpoint();
    let forks = ctx.fork_each(2, &[0_u8, 1], |ctx, _| {
        let task_arena = DecodeArena::new();
        let task = origin.resume(&task_arena);
        let mut stream = task.begin_expand(ExpandSpec::Exact(3)).ok()?;
        stream.write(b"abc").ok()?;
        stream.finalize().ok()?;
        ctx.accept_trace_detached(&task.take_trace()).then_some(())
    });
    assert_eq!(forks.len(), 2);
    assert!(forks.iter().all(|fork| ctx.commit_fork(fork)));
    assert_eq!(ctx.checkpoint().spaces, 0);
    assert_eq!(ctx.checkpoint().state.decompressed, 6);
}

#[test]
fn a_detached_trace_that_does_not_fit_changes_nothing() {
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_entities: 5,
            ..ResourceLimits::default()
        },
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    task.charge_entities(4, "member entities").unwrap();
    let trace = task.take_trace();
    ctx.charge_entities(2, "session entities").unwrap();
    assert!(!ctx.accept_trace_detached(&trace));
    assert_eq!(ctx.checkpoint().state.entities, 2);
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn decode_trace_rebinding_refusal_preserves_counters_and_space_ids() {
    use crate::decode::{ByteRange, View};
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    task.charge_entities(5, "member entities").unwrap();
    task.register_slice(View::over_retained(b"x"), ByteRange { start: 0, end: 1 })
        .unwrap();
    let trace = task.take_trace();
    assert!(!ctx.accept_trace_rebinding(&trace, |_| false));
    assert_eq!(ctx.checkpoint().spaces, 0);
    assert_eq!(ctx.checkpoint().state.entities, 0);
}

#[test]
fn decode_trace_rebinding_records_composed_space_ids_for_outer_transactions() {
    use crate::decode::{ByteRange, View};
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let outer_arena = DecodeArena::new();
    let outer = ctx.checkpoint().resume(&outer_arena);
    let member_arena = DecodeArena::new();
    let member = outer.checkpoint().resume(&member_arena);
    let root = View::over_retained(b"x");
    let range = ByteRange { start: 0, end: 1 };
    member.register_slice(root, range).unwrap();
    let trace = member.take_trace();
    outer.register_slice(root, range).unwrap();
    assert!(outer.accept_trace_rebinding(&trace, |_| true));
    assert!(ctx.accept_trace(&outer.take_trace()));
    assert_eq!(ctx.checkpoint().spaces, 2);
}

#[test]
fn decode_trace_available_observations_accept_equal_threshold_decisions() {
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_retained_bytes: 100,
            ..ResourceLimits::default()
        },
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    let available = task.retained_bytes_available();
    task.observe_retained_allowance(available, 40);
    task.observe_retained_allowance(available - 40, 30);
    let trace = task.take_trace();
    ctx.retain_bytes(20, "earlier output").unwrap();
    assert!(ctx.accept_trace(&trace));
    ctx.retain_bytes(20, "more output").unwrap();
    assert!(!ctx.accept_trace(&trace));
    assert_eq!(ctx.retained_bytes_available(), 60);
}

#[test]
fn decode_trace_rejects_a_refused_optional_decision_that_would_now_fit() {
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_retained_bytes: 100,
            ..ResourceLimits::default()
        },
    };
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    task.retain_bytes(80, "task prefix").unwrap();
    let checkpoint = task.checkpoint();
    let member_arena = DecodeArena::new();
    let member = checkpoint.resume(&member_arena);
    let available = member.retained_allowance();
    member.observe_retained_allowance(available, 30);
    assert!(!ctx.accept_trace(&member.take_trace()));
    assert_eq!(ctx.retained_bytes_available(), 100);
}

#[test]
fn captured_operations_charge_the_original_context_and_its_enclosing_trace() {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let outer_arena = DecodeArena::new();
    let outer = ctx.checkpoint().resume(&outer_arena);
    outer.charge_entities(2, "before capture").unwrap();
    let (value, capture) = outer.record_trace(|| {
        outer.charge_entities(3, "inside capture").unwrap();
        19
    });
    assert_eq!(value, 19);
    assert_eq!(outer.budget.state().entities, 5);
    outer.charge_entities(4, "after capture").unwrap();
    assert!(ctx.accept_trace(&outer.take_trace()));
    assert_eq!(ctx.budget.state().entities, 9);
    assert!(ctx.accept_trace(&capture));
    assert_eq!(ctx.budget.state().entities, 12);
}

#[test]
fn an_unwound_capture_leaves_completed_operations_in_its_enclosing_trace() {
    let policy = DecodePolicy::default();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let outer_arena = DecodeArena::new();
    let outer = ctx.checkpoint().resume(&outer_arena);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        outer.record_trace(|| {
            outer.charge_entities(3, "inside capture").unwrap();
            panic!("interrupt trace capture");
        });
    }));
    assert!(panicked.is_err());
    outer.charge_entities(4, "after capture").unwrap();
    assert!(ctx.accept_trace(&outer.take_trace()));
    assert_eq!(ctx.budget.state().entities, 7);
}

#[test]
fn opened_inputs_share_the_session_input_ceiling() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_input_bytes: 5,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let first = ctx.open_input(b"abc", "first input").unwrap();
    assert_eq!(first.window(), b"abc");
    let temporary = DecodeArena::new();
    let error = ctx
        .with_arena(&temporary, |local| local.open_input(b"def", "second input"))
        .unwrap_err();
    let crate::CodecError::ResourceLimit(limit) = error else {
        panic!("must refuse");
    };
    assert_eq!(limit.scope, crate::decode::LimitScope::Session);
    assert_eq!(
        limit.dimension,
        crate::decode::ResourceDimension::InputBytes
    );
    assert_eq!(ctx.resource_refusal(), Some(limit));
}

#[test]
fn a_lent_arena_admits_the_nesting_it_is_given_and_keeps_the_callers() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 1,
            ..ResourceLimits::default()
        },
    };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let temporary = DecodeArena::new();
    ctx.with_arena_nesting(&temporary, 2, |local| {
        let _outer = local.enter_nested("outer").unwrap();
        let _inner = local.enter_nested("inner").unwrap();
    });
    assert_eq!(ctx.policy().limits.max_recursion_depth, 1);
    let _outer = ctx.enter_nested("outer").unwrap();
    assert!(ctx.enter_nested("past the caller's nesting").is_err());
}

/// Deterministic source of generated trace-merging cases (splitmix64).
struct Cases(u64);

impl Cases {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % bound
    }

    /// One charge group recorded from up to six charges and leaves.
    fn group(&mut self) -> super::Charges {
        use crate::decode::ResourceDimension::{
            DecompressedBytes, Entities, RecursionDepth, RetainedBytes,
        };
        let mut events = Vec::new();
        for _ in 0..self.below(7) {
            let amount = self.below(4);
            let event = match self.below(5) {
                0 => super::Event::Charge(RecursionDepth, 1 + amount % 2, "enter"),
                1 => super::Event::Leave,
                2 => super::Event::Charge(Entities, amount, "entities"),
                3 => super::Event::Charge(RetainedBytes, amount, "retained"),
                _ => super::Event::Charge(DecompressedBytes, amount, "decompressed"),
            };
            super::record(&mut events, event);
        }
        match events.as_slice() {
            [] => super::Charges::default(),
            [super::Event::Batch(group)] => *group,
            other => panic!("charges and leaves recorded as {other:?}"),
        }
    }
}

#[test]
fn a_merged_trace_accepts_and_refuses_exactly_where_its_groups_do() {
    let mut cases = Cases(0x7472_6163_655f_6d72);
    let (mut accepted, mut refused, mut refused_partway) = (0, 0, 0);
    for _ in 0..50_000 {
        let groups: Vec<_> = (0..2 + cases.below(3)).map(|_| cases.group()).collect();
        let split = super::DecodeTrace::new(
            groups
                .iter()
                .map(|&group| super::Event::Batch(group))
                .collect(),
            false,
        );
        let mut merged = Vec::new();
        for &group in &groups {
            super::record(&mut merged, super::Event::Batch(group));
        }
        assert_eq!(merged.len(), 1, "{groups:?} did not merge");
        let merged = super::DecodeTrace::new(merged, false);

        let policy = DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: cases.below(6),
                max_entities: cases.below(16),
                max_retained_bytes: cases.below(16),
                max_decompressed_bytes_total: cases.below(16),
                ..ResourceLimits::default()
            },
        };
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let mut start = ctx.budget.state();
        start.depth = cases.below(policy.limits.max_recursion_depth + 1);
        start.entities = cases.below(policy.limits.max_entities + 1);
        start.retained = cases.below(policy.limits.max_retained_bytes + 1);
        start.decompressed = cases.below(policy.limits.max_decompressed_bytes_total + 1);
        let at_start = || {
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            ctx.budget.restore(&start);
            ctx
        };

        let (split_ctx, merged_ctx) = (at_start(), at_start());
        let outcome = split_ctx.accept_trace(&split);
        assert_eq!(
            outcome,
            merged_ctx.accept_trace(&merged),
            "{groups:?} from {start:?} under {:?}",
            policy.limits
        );
        assert_eq!(split_ctx.budget.state(), merged_ctx.budget.state());
        if outcome {
            accepted += 1;
        } else {
            refused += 1;
            let first = super::DecodeTrace::new(vec![super::Event::Batch(groups[0])], false);
            if at_start().accept_trace(&first) {
                refused_partway += 1;
            }
        }
    }
    assert!(accepted > 5_000 && refused > 5_000 && refused_partway > 2_000);
}

#[test]
fn a_group_whose_merge_would_overflow_stays_separate() {
    let full = super::Charges {
        amounts: [u64::MAX, 0, 0],
        ..super::Charges::default()
    };
    let one = super::Charges {
        amounts: [1, 0, 0],
        ..super::Charges::default()
    };
    let mut events = vec![super::Event::Batch(full)];
    super::record(&mut events, super::Event::Batch(one));
    assert_eq!(events.len(), 2);
}

#[test]
fn captured_and_accepted_traces_join_the_enclosing_charge_group() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let member_arena = DecodeArena::new();
    let member = ctx.checkpoint().resume(&member_arena);
    {
        let _depth = member.enter_nested("member").unwrap();
        member.charge_entities(2, "member").unwrap();
    }
    let member = member.take_trace();
    let task_arena = DecodeArena::new();
    let task = ctx.checkpoint().resume(&task_arena);
    for _ in 0..4 {
        let ((), capture) = task.record_trace(|| {
            let _depth = task.enter_nested("captured").unwrap();
            task.charge_entities(1, "captured").unwrap();
        });
        assert_eq!(capture.events.len(), 1);
        assert!(task.accept_trace(&member));
    }
    let trace = task.take_trace();
    assert_eq!(trace.events.len(), 1);
    assert!(ctx.accept_trace(&trace));
    assert_eq!(ctx.budget.state().entities, 12);
    assert_eq!(ctx.budget.state().depth, 0);
}

#[test]
fn a_recording_holds_the_events_that_record_builds_from_the_same_operations() {
    use crate::decode::ResourceDimension::{
        DecompressedBytes, Entities, InputBytes, RecursionDepth, RetainedBytes,
    };
    let mut cases = Cases(0x6f70_656e_5f67_7270);
    for _ in 0..20_000 {
        let trace = super::Trace::default();
        trace.replace(Some(Vec::new()));
        let mut expected = Vec::new();
        for _ in 0..cases.below(24) {
            let amount = match cases.below(6) {
                0 => u64::MAX,
                1 => u64::MAX - 1,
                _ => cases.below(4),
            };
            let event = match cases.below(11) {
                0 => super::Event::Charge(RecursionDepth, amount, "enter"),
                1 | 2 => super::Event::Leave,
                3 => super::Event::Charge(Entities, amount, "entities"),
                4 => super::Event::Charge(RetainedBytes, amount, "retained"),
                5 => super::Event::Charge(DecompressedBytes, amount, "decompressed"),
                6 => super::Event::Charge(InputBytes, amount, "input"),
                7 => super::Event::Available(amount),
                8 => super::Event::Batch(cases.group()),
                9 => super::Event::Batch(super::Charges {
                    amounts: [amount, 0, amount],
                    ..super::Charges::default()
                }),
                _ => {
                    let held = trace.take().unwrap_or_default();
                    assert_eq!(format!("{held:?}"), format!("{expected:?}"));
                    trace.record(super::Event::Leave);
                    trace.replace(Some(held));
                    continue;
                }
            };
            trace.record(event);
            super::record(&mut expected, event);
        }
        assert_eq!(
            format!("{:?}", trace.take().unwrap_or_default()),
            format!("{expected:?}")
        );
        trace.record(super::Event::Leave);
        assert!(trace.take().is_none());
    }
}
