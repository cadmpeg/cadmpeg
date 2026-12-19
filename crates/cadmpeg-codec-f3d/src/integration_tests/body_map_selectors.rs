// SPDX-License-Identifier: Apache-2.0
//! A Design body map whose selectors name one body twice when read as ASM body
//! keys reads them as body ordinals when they are exactly the blob's ordinals.

use super::EditableDecodeResult;
use crate::loss::F3dLossCode;
use crate::test_support::body_map_fixture::f3d_with_breps_and_design;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::sketch_region_fixture::{
    snapshot_map_design, triangle_bodies_smbh, TriangleBody, MODEL_BODY,
};
use cadmpeg_ir::codec::DecodeOptions;
use std::io::Cursor;

const BLOB: &str = "BREP.snapshot.smb";

fn archive(keys: &[i64], pairs: &[(u64, u64)]) -> Vec<u8> {
    let bodies = keys
        .iter()
        .map(|key| TriangleBody {
            key: *key,
            ..MODEL_BODY
        })
        .collect::<Vec<_>>();
    let (bulk, meta) = snapshot_map_design(BLOB, pairs);
    let smbh = triangle_bodies_smbh(&bodies);
    f3d_with_breps_and_design(&[(BLOB, &smbh)], &bulk, &meta)
}

fn ordinal_losses(result: &EditableDecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::BodyMapSelectorsOrdinalAssumed.kind())
        .count()
}

/// The source body ordinal that each Design body binding resolves to, by
/// entity suffix.
fn bound_ordinals(result: &EditableDecodeResult) -> Vec<(u64, Option<u32>)> {
    let native = f3d_native(result.ir());
    let mut bound = native
        .design_body_bindings
        .iter()
        .map(|binding| {
            let ordinal = binding.body.as_ref().and_then(|body| {
                native
                    .body_native_keys
                    .iter()
                    .find(|key| key.body == *body)
                    .map(|key| key.body_ordinal)
            });
            (binding.entity_suffix, ordinal)
        })
        .collect::<Vec<_>>();
    bound.sort_unstable();
    bound
}

fn native_findings(result: &EditableDecodeResult) -> Vec<String> {
    crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    })
    .into_iter()
    .map(|finding| finding.message)
    .collect()
}

#[test]
fn selectors_that_name_a_keyed_body_twice_read_as_the_blob_ordinals() {
    let result = super::decode(archive(&[1, 5, 9], &[(0, 350), (1, 351), (2, 352)]));
    assert_eq!(result.ir().geometry.bodies.len(), 3);
    assert_eq!(
        bound_ordinals(&result),
        [(350, Some(0)), (351, Some(1)), (352, Some(2))]
    );
    assert_eq!(ordinal_losses(&result), 1);
    assert!(
        !native_findings(&result)
            .iter()
            .any(|message| message.contains("body binding")),
        "{:?}",
        native_findings(&result)
    );
}

#[test]
fn selectors_that_neither_reading_maps_one_to_one_stay_refused() {
    let Err(refused) = crate::test_support::archive_session::decode(
        &mut Cursor::new(archive(&[1, 5, 9], &[(0, 350), (1, 351), (7, 352)])),
        &DecodeOptions::default(),
    ) else {
        panic!("a body selected twice under both readings is refused");
    };
    assert!(
        refused.to_string().contains("is selected by both"),
        "{refused}"
    );
}

#[test]
fn selectors_that_the_key_reading_maps_one_to_one_keep_that_reading() {
    let result = super::decode(archive(&[1, 0, 2], &[(0, 350), (1, 351), (2, 352)]));
    assert_eq!(
        bound_ordinals(&result),
        [(350, Some(1)), (351, Some(0)), (352, Some(2))]
    );
    assert_eq!(ordinal_losses(&result), 0);
}

#[test]
fn a_history_only_pair_keeps_the_ordinal_reading_of_the_bodies_that_remain() {
    use crate::test_support::component_body_fixture::{
        history_only_pairs_design, HistoryOnlyContainer as Container,
    };
    const HISTORY_BLOB: &str = "BREP.history.smbh";
    let bodies = [9, 2, 7]
        .map(|key| TriangleBody { key, ..MODEL_BODY })
        .to_vec();
    let (bulk, meta) = history_only_pairs_design(
        HISTORY_BLOB,
        &[
            (0, 350, Some(true)),
            (1, 351, Some(false)),
            (2, 352, Some(false)),
        ],
        Container::Lists(&[351, 352]),
    );
    let smbh = triangle_bodies_smbh(&bodies);
    let result = super::decode(f3d_with_breps_and_design(
        &[(HISTORY_BLOB, &smbh)],
        &bulk,
        &meta,
    ));
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(
        bound_ordinals(&result),
        [(350, None), (351, Some(1)), (352, Some(2))]
    );
    assert_eq!(ordinal_losses(&result), 1);
    assert!(
        !native_findings(&result)
            .iter()
            .any(|message| message.contains("body binding")),
        "{:?}",
        native_findings(&result)
    );
}

#[test]
fn the_validator_resolves_each_binding_under_its_recorded_reading() {
    for flipped in [&[0][..], &[0, 1, 2][..]] {
        let mut result = super::decode(archive(&[1, 5, 9], &[(0, 350), (1, 351), (2, 352)]));
        crate::test_support::native_fixture::update_f3d_native(&mut result.ir_mut(), |native| {
            for index in flipped {
                native.design_body_bindings[*index].selector_ordinal = false;
            }
        });
        assert!(
            native_findings(&result)
                .iter()
                .any(|message| message.contains("body binding")),
            "{flipped:?}"
        );
    }
}

#[test]
fn the_validator_flags_every_binding_of_a_blob_read_two_ways() {
    for flipped in [0, 2] {
        let mut result = super::decode(archive(&[1, 5, 9], &[(0, 350), (1, 351), (2, 352)]));
        crate::test_support::native_fixture::update_f3d_native(&mut result.ir_mut(), |native| {
            native.design_body_bindings[flipped].selector_ordinal = false;
        });
        let flagged = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, result.ir())
                .expect("validate the native namespace")
        })
        .into_iter()
        .filter(|finding| finding.message.contains("body binding"))
        .filter_map(|finding| finding.entity)
        .collect::<std::collections::BTreeSet<_>>();
        let bindings = f3d_native(result.ir())
            .design_body_bindings
            .iter()
            .map(|binding| binding.id().to_owned())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(flagged, bindings, "{flipped}");
    }
}
