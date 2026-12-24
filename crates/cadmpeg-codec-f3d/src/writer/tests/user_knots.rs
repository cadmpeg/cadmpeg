// SPDX-License-Identifier: Apache-2.0
use crate::F3dCodec;
use cadmpeg_ir::{
    codec::{Codec, DecodeOptions},
    scalar::NonNegativeReal,
    subd::SubdUserKnot,
};
use std::io::Cursor;

#[test]
fn retained_f3d_round_trips_user_knot_edits_and_extension_removal() {
    let source = crate::test_support::zip_fixture::f3d_with_smbh_and_protein_with_generated_form(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    let decoded = F3dCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .expect("source decode");
    let (mut edited, _, fidelity) = decoded.into_parts();
    let mut unsupported = edited.clone();
    unsupported.geometry.subds[0]
        .cage
        .edit_vertices(|vertices| {
            vertices[0].set_point(
                cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(17.0, 0.0, 0.0))
                    .expect("finite control point"),
            );
            Ok(())
        })
        .expect("admitted cage vertex edit");
    crate::test_support::assert_patch_declined(
        &unsupported,
        Some(&fidelity),
        "unchanged cage geometry and topology",
    );

    edited.geometry.subds[0]
        .cage
        .edit_edges(|edges| {
            edges[0].user_knot = Some(SubdUserKnot::Override(
                NonNegativeReal::new(0.0).expect("zero"),
            ));
            Ok(())
        })
        .expect("user-knot edit");
    let mut encoded = Vec::new();
    crate::test_support::plan_inherited_write(&edited, &fidelity, &mut encoded)
        .expect("write user knots");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(&encoded), &DecodeOptions::default())
        .expect("read user knots");
    assert_eq!(round_trip.ir().geometry.subds, edited.geometry.subds);
    let (mut removed, _, fidelity) = round_trip.into_parts();
    removed.geometry.subds[0]
        .cage
        .edit_edges(|edges| {
            for edge in edges {
                edge.user_knot = None;
            }
            Ok(())
        })
        .expect("remove extension");
    let mut encoded = Vec::new();
    crate::test_support::plan_inherited_write(&removed, &fidelity, &mut encoded)
        .expect("write extension removal");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("read extension removal");
    assert_eq!(round_trip.ir().geometry.subds, removed.geometry.subds);
}

/// The patch reads the retained archive in the write's one session, so the
/// caller's input ceiling counts it with what the session read before: a
/// session that has read one archive length under a ceiling of one archive
/// length refuses the patch, and a session with room for it writes.
#[test]
fn the_patch_reads_the_archive_in_the_write_session() {
    use cadmpeg_core::decode::{
        u64_from_index, DecodeArena, DecodeContext, DecodePolicy, LimitScope, ResourceDimension,
    };
    use cadmpeg_core::CodecError;

    let source = crate::test_support::zip_fixture::f3d_with_smbh_and_protein_with_generated_form(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    let (mut edited, _, _) = F3dCodec
        .decode(&mut Cursor::new(&source), &DecodeOptions::default())
        .expect("source decode")
        .into_parts();
    edited.geometry.subds[0]
        .cage
        .edit_edges(|edges| {
            edges[0].user_knot = Some(SubdUserKnot::Override(
                NonNegativeReal::new(0.0).expect("zero"),
            ));
            Ok(())
        })
        .expect("user-knot edit");
    let length = u64_from_index(source.len());
    let patch = |ceiling: u64| {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::default();
        policy.limits.max_input_bytes = ceiling;
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, length).expect("admitted");
        crate::writer::patch::write_semantic(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &edited,
            &crate::writer::KeptArchive::new(&source, &arena),
            &mut Vec::new(),
            &mut Vec::new(),
            &mut Vec::new(),
        )
    };
    let Err(CodecError::ResourceLimit(limit)) = patch(length) else {
        panic!("the session's input ceiling refuses the archive");
    };
    assert_eq!(limit.scope, LimitScope::Session);
    assert_eq!(limit.dimension, ResourceDimension::InputBytes);
    assert_eq!(
        (limit.limit, limit.used, limit.additional),
        (length, length, length)
    );
    patch(2 * length).expect("a session with room for the archive patches it");
}
