// SPDX-License-Identifier: Apache-2.0
//! F3Z merge and archive tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

mod archive;
mod component_insert;
mod fidelity;
mod layers;
mod recovery;
mod replaced_definitions;
mod sketches;

mod work_axes;

#[test]
fn bounded_member_history_window_matches_serial_order_and_refusals() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let bytes = include_bytes!("../../../../../corpus/f3d/component_insert_moved_by_joint.f3z");
    let run = |workers: usize, max_retained_bytes: u64| {
        let mut policy = DecodePolicy::default();
        policy.limits.max_retained_bytes = max_retained_bytes;
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("root bytes");
        let scan = crate::container::scan(&ctx, root).expect("scan f3z");
        let session = super::F3zSession::open_scanned(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            scan.fork(),
        )
        .expect("open session");
        let mut members = session.decode_reachable_members();
        match super::compose_with_workers(&ctx, &session, &mut members, workers) {
            Ok(decoded) => Ok((
                decoded.ir.design.evaluations.len(),
                decoded.ir.design.evaluations.clone(),
                decoded.body.losses.clone(),
            )),
            Err(error) => Err(error.to_string()),
        }
    };

    let default_limit = DecodePolicy::default().limits.max_retained_bytes;
    let serial = run(1, default_limit).expect("serial decode");
    assert!(serial.0 >= 9);
    for workers in [2, 4] {
        assert_eq!(
            run(workers, default_limit).expect("parallel decode"),
            serial
        );
    }

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("root bytes");
    let scan = crate::container::scan(&ctx, root).expect("scan f3z");
    let before = ctx.retained_bytes_available();
    drop(super::decode(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &scan,
    ));
    let spent = before - ctx.retained_bytes_available();
    let tight = spent / 2;
    assert_eq!(run(4, tight), run(1, tight));
}
