// SPDX-License-Identifier: Apache-2.0
//! The stored states of the documents of a `.f3z` archive.

use std::io::Cursor;

use cadmpeg_core::decode::test_support::charged_at;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product, ResourceDimension,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{Codec, DecodeFailure, DecodeOptions, DecodeResult};

use crate::loss::F3dLossCode;
use crate::test_support::archive_session::deflated_archive;
use crate::test_support::assembly_fixture::f3z_archive;
use crate::F3dCodec;

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the fixture")
}

/// The Combine assumption losses of `result`.
fn combine_assumptions(result: &DecodeResult) -> Vec<&LossNote> {
    let codes = [
        F3dLossCode::FeatureCombineKeptToolsJoinAssumed.kind(),
        F3dLossCode::FeatureCombineKeptToolsCutAssumed.kind(),
    ];
    result
        .report()
        .losses
        .iter()
        .filter(|loss| codes.contains(&loss.code))
        .collect()
}

#[test]
fn an_archive_root_states_the_evaluations_that_its_document_states_alone() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    let alone = decode(document);
    let archived = decode(&f3z_archive("root.f3d", &[("root.f3d", document)]));
    let evaluations = &alone.ir().design.evaluations;
    assert!(!evaluations.is_empty());
    assert_eq!(&archived.ir().design.evaluations, evaluations);
    assert_eq!(archived.ir().design.features, alone.ir().design.features);
    assert_eq!(combine_assumptions(&archived), combine_assumptions(&alone));
    let unread = archived
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "history.states-unread")
        .collect::<Vec<_>>();
    assert!(unread.is_empty(), "{unread:#?}");
}

#[test]
fn a_demand_without_stored_states_omits_them_and_keeps_the_rest() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    let archive = f3z_archive("root.f3d", &[("root.f3d", document)]);
    let options = DecodeOptions {
        demand: DecodeDemand::everything().without(Product::StoredStates),
        ..DecodeOptions::default()
    };
    for bytes in [document.as_slice(), archive.as_slice()] {
        let full = decode(bytes);
        let skipped = F3dCodec
            .decode(&mut Cursor::new(bytes), &options)
            .expect("decode the fixture without its stored states");
        assert!(!full.ir().design.evaluations.is_empty());
        assert!(full.ir().omitted().is_empty());
        assert!(skipped.ir().design.evaluations.is_empty());
        assert!(skipped.ir().omitted().contains(Product::StoredStates));
        assert_eq!(
            unbound(&skipped.ir().design.features),
            unbound(&full.ir().design.features)
        );
        assert_eq!(skipped.ir().design.scopes, full.ir().design.scopes);
        assert_eq!(skipped.ir().geometry, full.ir().geometry);
        assert_eq!(skipped.ir().model, full.ir().model);
    }
}

/// `features` with the entities each pick resolves to removed, since those
/// are entities of the stored states.
fn unbound(features: &[Feature]) -> serde_json::Value {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                if fields.contains_key("target") {
                    fields.remove("resolved");
                }
                fields.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value =
        cadmpeg_core::serde_erase::json::to_value(features).expect("serialize the features");
    strip(&mut value);
    value
}

/// Whether `bytes` decodes under `ceiling` decompressed bytes in total, with
/// `decode`.
fn decodes_within(
    bytes: &[u8],
    ceiling: u64,
    decode: fn(&mut Cursor<&[u8]>, &DecodeOptions) -> Result<DecodeResult, DecodeFailure>,
) -> bool {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_decompressed_bytes_total = ceiling;
    match decode(&mut Cursor::new(bytes), &options) {
        Ok(_) => true,
        Err(DecodeFailure::Codec(CodecError::ResourceLimit(limit))) => {
            assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
            false
        }
        Err(error) => panic!("{error}"),
    }
}

/// The least total of decompressed bytes under which `bytes` decodes. The
/// decode of the codec and of the archive session agree at that ceiling and
/// below it.
fn least_decompression(bytes: &[u8]) -> u64 {
    let codec =
        |reader: &mut Cursor<&[u8]>, options: &DecodeOptions| F3dCodec.decode(reader, options);
    let mut decoded = u64::try_from(bytes.len()).unwrap();
    while !decodes_within(bytes, decoded, codec) {
        decoded *= 2;
    }
    let mut refused = 0;
    while decoded - refused > 1 {
        let middle = refused + (decoded - refused) / 2;
        if decodes_within(bytes, middle, codec) {
            decoded = middle;
        } else {
            refused = middle;
        }
    }
    let session = |reader: &mut Cursor<&[u8]>, options: &DecodeOptions| {
        crate::test_support::archive_session::decode(reader, options)
    };
    assert!(decodes_within(bytes, decoded, session));
    assert!(!decodes_within(bytes, decoded - 1, session));
    decoded
}

/// The open of the archive expands and scans the root, and the composition
/// expands and scans it again for the walk of its states.
#[test]
fn an_archive_charges_the_walk_of_its_root_to_the_composition() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    let alone = least_decompression(document);
    let archived = least_decompression(&deflated_archive("root.f3d", &[("root.f3d", document)]));
    let scanned = {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(document, &arena, &policy).unwrap();
        charged_at(ResourceDimension::DecompressedBytes, "expand_write", || {
            crate::container::scan_member(&ctx, root, "root.f3d").map(|_| ())
        })
        .1
    };
    let expanded = u64::try_from(document.len()).unwrap();
    assert!(scanned > 0);
    assert!(
        archived >= alone + scanned + 2 * expanded,
        "{archived} < {alone} + {scanned} + 2 * {expanded}"
    );
}

/// `bytes` decoded by the codec under `ceiling` decompressed bytes in total.
fn decode_within(bytes: &[u8], ceiling: u64) -> Result<DecodeResult, DecodeFailure> {
    let mut options = DecodeOptions::default();
    options.policy.limits.max_decompressed_bytes_total = ceiling;
    F3dCodec.decode(&mut Cursor::new(bytes), &options)
}

/// The least total of decompressed bytes under which `accepts` accepts the
/// decode of `bytes`.
fn least_ceiling(
    bytes: &[u8],
    accepts: impl Fn(Result<DecodeResult, DecodeFailure>) -> bool,
) -> u64 {
    let mut accepted = u64::try_from(bytes.len()).unwrap();
    while !accepts(decode_within(bytes, accepted)) {
        accepted *= 2;
    }
    let mut refused = 0;
    while accepted - refused > 1 {
        let middle = refused + (accepted - refused) / 2;
        if accepts(decode_within(bytes, middle)) {
            accepted = middle;
        } else {
            refused = middle;
        }
    }
    accepted
}

/// The composition expands and scans a member again for the walk of its
/// states. Where that does not fit the limits left, the decode states no
/// evaluation of the member and charges its scope.
#[test]
fn an_archive_charges_the_walk_of_a_member_to_the_composition() {
    use crate::test_support::assembly_fixture::{f3d_without_brep, XREF_ROLE};

    let document = include_bytes!("../../../../corpus/f3d/combine_tools_n3.f3d");
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    let archive = deflated_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", document)]);
    let stating = least_ceiling(&archive, |decoded| {
        decoded.is_ok_and(|result| !result.ir().design.evaluations.is_empty())
    });
    let decoding = least_ceiling(&archive, |decoded| decoded.is_ok());
    let expanded = u64::try_from(document.len()).unwrap();
    assert!(
        stating >= decoding + expanded,
        "{stating} < {decoding} + {expanded}"
    );
    let refused = decode_within(&archive, stating - 1).expect("decode without the member walk");
    assert!(refused.ir().design.evaluations.is_empty());
    let unread = refused
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == F3dLossCode::HistoryStatesUnread.kind()
                && loss.message.contains("part.f3d")
        })
        .collect::<Vec<_>>();
    assert_eq!(unread.len(), 1, "{unread:#?}");
    assert!(
        unread[0].message.contains("does not fit"),
        "{}",
        unread[0].message
    );
}

#[test]
fn an_archive_member_states_the_evaluation_chain_that_its_document_states_alone() {
    use crate::test_support::assembly_fixture::{f3d_without_brep, XREF_ROLE};

    let document = include_bytes!("../../../../corpus/f3d/combine_tools_n3.f3d");
    let alone = decode(document);
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    let archived = decode(&f3z_archive(
        "root.f3d",
        &[("root.f3d", &root), ("part.f3d", document)],
    ));
    let chain = &alone.ir().design.evaluations;
    assert!(chain.len() > 2);
    let chained = chain
        .iter()
        .filter(|evaluation| {
            matches!(
                evaluation.content.as_ref().map(|content| &content.base),
                Some(cadmpeg_ir::design::evaluation::StateBase::Evaluation(_))
            )
        })
        .count();
    assert_eq!(chained, chain.len() - 1);
    let member = archived
        .ir()
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.id.as_str().starts_with("f3d:part.f3d@"))
        .collect::<Vec<_>>();
    let definition = &member.first().expect("member evaluations").scope;
    assert_eq!(
        member
            .iter()
            .map(|evaluation| evaluation_value(evaluation, definition))
            .collect::<Vec<_>>(),
        chain
            .iter()
            .map(|evaluation| prefixed(&evaluation_value(evaluation, definition)))
            .collect::<Vec<_>>()
    );
    let unread = archived
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == F3dLossCode::HistoryStatesUnread.kind()
                && loss.message.contains(definition.as_str())
        })
        .collect::<Vec<_>>();
    assert!(unread.is_empty(), "{unread:#?}");
}

/// `evaluation` as a JSON value, with its scope set to `definition`.
fn evaluation_value(
    evaluation: &cadmpeg_ir::design::evaluation::Evaluation,
    definition: &cadmpeg_ir::ids::ProductDefinitionId,
) -> serde_json::Value {
    let mut evaluation = evaluation.clone();
    evaluation.scope = definition.clone();
    cadmpeg_core::serde_erase::json::to_value(&evaluation).expect("serialize the evaluation")
}

/// `value` with each F3D identity of the root document given the identity
/// prefix of the archive member `part.f3d`.
fn prefixed(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(id) => serde_json::Value::String(match id.strip_prefix("f3d:") {
            Some(local) if !local.starts_with("xref:") => format!("f3d:part.f3d@{local}"),
            _ => id.clone(),
        }),
        serde_json::Value::Array(items) => items.iter().map(prefixed).collect(),
        serde_json::Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| (key.clone(), prefixed(value)))
            .collect(),
        other => other.clone(),
    }
}
