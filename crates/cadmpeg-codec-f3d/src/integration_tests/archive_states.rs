// SPDX-License-Identifier: Apache-2.0
//! The stored states of the documents of a `.f3z` archive.

use std::io::{Cursor, Read};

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

fn design_losses(result: &DecodeResult) -> Vec<(&str, &str)> {
    let families = [
        "configuration.",
        "design.",
        "feature.",
        "history.",
        "parameter.",
        "sketch.",
    ];
    let mut losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| (loss.code.local_code(), loss.message.as_str()))
        .filter(|(code, _)| families.iter().any(|family| code.starts_with(family)))
        .collect();
    losses.sort_unstable();
    losses
}

#[test]
fn an_archive_states_the_design_that_its_root_document_states_alone() {
    for (name, document) in [
        (
            "1WireRGBWController",
            &include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d")[..],
        ),
        (
            "chamfer_mixed_sets",
            &include_bytes!("../../../../corpus/f3d/chamfer_mixed_sets.f3d")[..],
        ),
        (
            "combine_keep_tools",
            &include_bytes!("../../../../corpus/f3d/combine_keep_tools.f3d")[..],
        ),
        (
            "edge_flange_two_mitered",
            &include_bytes!("../../../../corpus/f3d/edge_flange_two_mitered.f3d")[..],
        ),
        (
            "fillet_three_edges_at_corner",
            &include_bytes!("../../../../corpus/f3d/fillet_three_edges_at_corner.f3d")[..],
        ),
        (
            "mirror_body_combine",
            &include_bytes!("../../../../corpus/f3d/mirror_body_combine.f3d")[..],
        ),
        (
            "thin_extrude_two_sided",
            &include_bytes!("../../../../corpus/f3d/thin_extrude_two_sided.f3d")[..],
        ),
    ] {
        let alone = decode(document);
        let archived = decode(&f3z_archive("root.f3d", &[("root.f3d", document)]));
        assert!(
            archived.ir().design == alone.ir().design,
            "{name}: the design differs"
        );
        assert_eq!(design_losses(&archived), design_losses(&alone), "{name}");
        let archived = archived.source_fidelity().annotations.exactness();
        for feature in &alone.ir().design.features {
            let id = feature.id.as_str();
            let stated = alone.source_fidelity().annotations.exactness().get(id);
            assert_eq!(archived.get(id), stated, "{name}: {id}");
        }
    }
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

#[test]
fn an_archive_charges_the_walk_of_its_root_to_the_composition() {
    let document = include_bytes!("../../../../corpus/f3d/combine_join_control.f3d");
    let alone = least_decompression(document);
    let archived = least_decompression(&deflated_archive("root.f3d", &[("root.f3d", document)]));
    let scan_cost =
        |scan: &dyn Fn(&DecodeContext<'_>, &DecodeArena, cadmpeg_core::decode::View<'_>)| {
            let arena = DecodeArena::new();
            let expand_arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(document, &arena, &policy).unwrap();
            charged_at(ResourceDimension::DecompressedBytes, "expand_write", || {
                scan(&ctx, &expand_arena, root);
            })
            .1
        };
    let full_scanned = scan_cost(&|ctx, _, root| {
        crate::container::scan_member(ctx, root, "root.f3d").unwrap();
    });
    let metadata_scanned = scan_cost(&|ctx, _, root| {
        crate::container::scan_member_metadata(ctx, root, "root.f3d").unwrap();
    });
    let history_scanned = scan_cost(&|ctx, expand_arena, root| {
        crate::container::scan_member_history_breps(ctx, expand_arena, root, "root.f3d", 1)
            .unwrap();
    });
    let expanded = u64::try_from(document.len()).unwrap();
    assert!(full_scanned > 0);
    assert!(metadata_scanned > 0);
    assert!(history_scanned > 0);
    let expected = alone - full_scanned + metadata_scanned + history_scanned + 2 * expanded;
    assert!(
        archived >= expected,
        "{archived} < {alone} - {full_scanned} + {metadata_scanned} + {history_scanned} + 2 * {expanded}"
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

#[test]
fn an_archive_member_keeps_the_consumed_bodies_of_its_root_component() {
    const MEMBER: &str = "ac2fc58b-0603-450c-92c1-0229de7d6590.f3d";
    const CONSUMED_BLOB: &str = "500dbf5c-41ed-4b37-a0b6-03f2f01d278f";

    let archive = include_bytes!("../../../../corpus/f3d/hidden_part_in_linked_design.f3z");
    let mut document = Vec::new();
    zip::ZipArchive::new(Cursor::new(&archive[..]))
        .unwrap()
        .by_name(MEMBER)
        .unwrap()
        .read_to_end(&mut document)
        .unwrap();
    let alone = decode(&document);
    let archived = decode(archive);
    let chain = &alone.ir().design.evaluations;
    let consumed = chain
        .iter()
        .filter_map(|evaluation| evaluation.content.as_ref())
        .flat_map(|content| &content.delta.records.bodies)
        .filter(|body| body.id.as_str().contains(CONSUMED_BLOB))
        .map(|body| &body.id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(consumed.len(), 3);
    let prefix = format!("f3d:{MEMBER}@");
    let member = archived
        .ir()
        .design
        .evaluations
        .iter()
        .filter(|evaluation| evaluation.id.as_str().starts_with(&prefix))
        .collect::<Vec<_>>();
    assert_eq!(member.len(), chain.len());
    for (member, alone) in member.iter().zip(chain) {
        assert_eq!(
            evaluation_value(member, &member.scope),
            in_member(
                &evaluation_value(alone, &member.scope),
                MEMBER,
                &[(alone.scope.as_str(), member.scope.as_str())]
            )
        );
    }
    assert!(!archived
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::HistoryStateBodyOmitted.kind()));
}

fn evaluation_value(
    evaluation: &cadmpeg_ir::design::evaluation::Evaluation,
    definition: &cadmpeg_ir::ids::ProductDefinitionId,
) -> serde_json::Value {
    let mut evaluation = evaluation.clone();
    evaluation.scope = definition.clone();
    cadmpeg_core::serde_erase::json::to_value(&evaluation).expect("serialize the evaluation")
}

fn prefixed(value: &serde_json::Value) -> serde_json::Value {
    in_member(value, "part.f3d", &[])
}

fn in_member(
    value: &serde_json::Value,
    member: &str,
    stated: &[(&str, &str)],
) -> serde_json::Value {
    let renamed = |id: &str| {
        if let Some((_, kept)) = stated.iter().find(|(alone, _)| *alone == id) {
            return (*kept).to_owned();
        }
        match id.strip_prefix("f3d:") {
            Some(local) if !local.starts_with("xref:") => format!("f3d:{member}@{local}"),
            _ => id.to_owned(),
        }
    };
    match value {
        serde_json::Value::String(id) => serde_json::Value::String(renamed(id)),
        serde_json::Value::Array(items) => items
            .iter()
            .map(|item| in_member(item, member, stated))
            .collect(),
        serde_json::Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| (renamed(key), in_member(value, member, stated)))
            .collect(),
        other => other.clone(),
    }
}
