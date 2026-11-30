// SPDX-License-Identifier: Apache-2.0

use crate::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits};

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
