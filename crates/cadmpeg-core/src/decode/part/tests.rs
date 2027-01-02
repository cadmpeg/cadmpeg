// SPDX-License-Identifier: Apache-2.0
//! Part-scoped limits and fatal errors at the part boundary.

use std::io;

use crate::decode::{
    DecodeArena, DecodeContext, DecodePolicy, ExpandSpec, LimitScope, ResourceDimension,
};
use crate::CodecError;

#[test]
fn malformed_truncated_and_unsupported_content_stay_inside_the_part() {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(b"x", &arena, &DecodePolicy::default()).expect("root");
    let errors = [
        CodecError::malformed("damaged"),
        CodecError::truncated(root.location_at(1), "part scalar"),
        CodecError::NotImplemented("unknown type".into()),
        CodecError::WrongFormat("nested content".into()),
    ];
    for error in errors {
        let expected = error.to_string();
        let part = ctx
            .run_part(|| Err::<(), _>(error))
            .expect("the failure belongs to the part");
        assert_eq!(part.expect_err("given up").to_string(), expected);
    }
    ctx.finish_session()
        .expect("failed parts still permit a result");
}

#[test]
fn a_per_expansion_refusal_gives_up_the_part_without_refunding_the_session() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_per_expand = 4;
    policy.limits.max_decompressed_bytes_total = 4;
    let (ctx, _) =
        DecodeContext::from_root_bytes(b"compressed source", &arena, &policy).expect("root");
    let first = ctx
        .run_part(|| {
            let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
            writer.write(b"abc")?;
            writer.write(b"de")
        })
        .expect("a part limit is recoverable");
    assert!(
        matches!(first, Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Part && limit.dimension == ResourceDimension::DecompressedBytes && limit.limit == 4)
    );
    assert_eq!(ctx.resource_refusal(), None);
    let second = ctx
        .run_part(|| {
            let mut writer = ctx.begin_expand(ExpandSpec::Exact(1))?;
            writer.write(b"x")?;
            Ok(writer.finalize()?.window().to_vec())
        })
        .expect("one byte of the session allowance remains");
    assert_eq!(second.expect("decoded"), b"x");
    let error = ctx
        .run_part(|| ctx.begin_expand(ExpandSpec::Exact(1)).map(drop))
        .expect_err("the session allowance is spent");
    assert!(
        matches!(error, CodecError::ResourceLimit(limit) if limit.scope == LimitScope::Session && limit.dimension == ResourceDimension::DecompressedBytes && limit.used == 4)
    );
    assert!(
        matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session)
    );
}

#[test]
fn session_decompression_ceiling_takes_precedence_over_per_expand() {
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_total = 0;
    policy.limits.max_decompressed_bytes_per_expand = 0;

    let exact_arena = DecodeArena::new();
    let (exact_ctx, _) = DecodeContext::from_root_bytes(b"x", &exact_arena, &policy).expect("root");
    let exact_err = exact_ctx
        .run_part(|| exact_ctx.begin_expand(ExpandSpec::Exact(1)).map(drop))
        .expect_err("total ceiling must escape run_part even when per-expand is also zero");
    assert!(matches!(
        exact_err,
        CodecError::ResourceLimit(limit)
            if limit.scope == LimitScope::Session
                && limit.dimension == ResourceDimension::DecompressedBytes
                && limit.limit == 0
                && limit.used == 0
                && limit.additional == 1
    ));
    assert!(matches!(
        exact_ctx.finish_session(),
        Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));

    let stream_arena = DecodeArena::new();
    let (stream_ctx, _) =
        DecodeContext::from_root_bytes(b"x", &stream_arena, &policy).expect("root");
    let stream_err = stream_ctx
        .run_part(|| {
            let mut writer = stream_ctx.begin_expand(ExpandSpec::Unknown)?;
            writer.write(b"x")
        })
        .expect_err("total ceiling must escape run_part on incremental write too");
    assert!(matches!(
        stream_err,
        CodecError::ResourceLimit(limit)
            if limit.scope == LimitScope::Session
                && limit.dimension == ResourceDimension::DecompressedBytes
                && limit.limit == 0
                && limit.used == 0
                && limit.additional == 1
    ));
    assert!(matches!(
        stream_ctx.finish_session(),
        Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}

#[test]
fn oversized_single_expand_stays_part_scoped_while_session_has_room() {
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_total = 10;
    policy.limits.max_decompressed_bytes_per_expand = 4;

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(b"x", &arena, &policy).expect("root");
    let exact = ctx
        .run_part(|| ctx.begin_expand(ExpandSpec::Exact(u64::MAX)).map(drop))
        .expect("remaining session allowance keeps an oversized declaration part-scoped");
    assert!(matches!(
        exact,
        Err(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Part
                && limit.dimension == ResourceDimension::DecompressedBytes
                && limit.additional == u64::MAX
    ));
    let stream = ctx
        .run_part(|| {
            let mut writer = ctx.begin_expand(ExpandSpec::Unknown)?;
            writer.write(&[0; 11])
        })
        .expect("remaining session allowance keeps an oversized write part-scoped");
    assert!(matches!(
        stream,
        Err(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Part
                && limit.dimension == ResourceDimension::DecompressedBytes
                && limit.additional == 11
    ));
    ctx.finish_session()
        .expect("part-scoped refusals must leave the session open");
}

#[test]
fn a_swallowed_part_refusal_still_gives_up_the_part() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_per_expand = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(b"ABC", &arena, &policy).expect("root");
    let part = ctx
        .run_part(|| {
            assert!(ctx.begin_expand(ExpandSpec::Exact(2)).is_err());
            Ok(99)
        })
        .expect("part recovery");
    assert!(
        matches!(part, Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Part)
    );
    assert_eq!(ctx.resource_refusal(), None);
}

#[test]
fn a_nesting_refusal_gives_up_its_part_and_the_next_part_runs() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_recursion_depth = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(b"x", &arena, &policy).expect("root");
    let first = ctx
        .run_part(|| {
            let _part = ctx.enter_nested("part parser")?;
            ctx.enter_nested("nested part parser").map(drop)
        })
        .expect("part recovery");
    assert!(
        matches!(first, Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Part && limit.dimension == ResourceDimension::RecursionDepth)
    );
    assert_eq!(ctx.resource_refusal(), None);
    assert_eq!(
        ctx.run_part(|| Ok(7)).expect("sibling").expect("decoded"),
        7
    );
    ctx.finish_session().expect("session");
}

#[test]
fn a_part_refusal_outside_any_part_refuses_the_session() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_decompressed_bytes_per_expand = 1;
    let (ctx, _) = DecodeContext::from_root_bytes(b"x", &arena, &policy).expect("root");
    assert!(ctx.begin_expand(ExpandSpec::Exact(2)).is_err());
    let before = ctx.resource_refusal().expect("refusal in force");
    let error = ctx
        .run_part(|| -> Result<(), CodecError> { panic!("a refusal in force prevents entry") })
        .expect_err("the refusal belongs to no part");
    assert!(
        matches!(error, CodecError::ResourceLimit(limit) if limit == before && limit.scope == LimitScope::Part)
    );
    assert!(
        matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(limit)) if limit == before)
    );
}

#[test]
fn a_session_refusal_escapes_even_when_the_part_swallows_it() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(b"x", &arena, &policy).expect("root");
    let error = ctx
        .run_part(|| {
            assert!(ctx.charge_entities(1, "entity admission").is_err());
            Ok(())
        })
        .expect_err("a session refusal must escape");
    let CodecError::ResourceLimit(expected) = error else {
        panic!("resource refusal")
    };
    assert_eq!(expected.scope, LimitScope::Session);
    assert!(
        matches!(ctx.run_part(|| Ok(())), Err(CodecError::ResourceLimit(limit)) if limit == expected)
    );
    assert!(
        matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(limit)) if limit == expected)
    );
}

#[test]
fn an_io_error_escapes_the_part() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(b"ABC", &arena, &DecodePolicy::default()).expect("root");
    let error = ctx
        .run_part(|| Err::<(), _>(CodecError::Io(io::Error::other("source unavailable"))))
        .expect_err("I/O must escape");
    assert!(matches!(error, CodecError::Io(error) if error.to_string() == "source unavailable"));
}
