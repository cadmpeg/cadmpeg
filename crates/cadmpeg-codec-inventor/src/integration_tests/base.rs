// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::report::Severity;

use crate::layout::{
    kernel_entity_link as link_layout, meta_external_reference as external,
    meta_external_revision as revision, meta_segment_pair as pair, pm_dc_content_header as header,
};
use crate::test_support::base_envelope::{decode, fixtures};
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream_with_body_key, base_envelope_fixture, push_u16, push_u32,
};
use crate::InventorCodec;

mod derived;
mod history;

fn base_inputs<'a>(
    document: &'a crate::rse::RseInventory<'a>,
    features: &'a crate::feature::FeatureInventory,
    design: &'a crate::design::DesignInventory,
    keys: &'a [cadmpeg_asm::brep::records::BodyNativeKey],
) -> crate::feature::base::Inputs<'a> {
    crate::feature::base::Inputs {
        document,
        inventory: features,
        design,
        transforms: &[],
        bodies: &[],
        nodes: &[],
        keys,
        states: None,
        external_references: &[],
    }
}

fn project_base(
    ctx: &DecodeContext<'_>,
    inputs: &crate::feature::base::Inputs<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Result<crate::feature::base::Projection, cadmpeg_core::CodecError> {
    let nodes = ir
        .design
        .features
        .iter()
        .map(|feature| crate::feature::node::Node {
            id: feature.id.clone(),
            record: feature
                .native_ref
                .as_ref()
                .expect("source record")
                .as_str()
                .to_owned(),
            ordinal: 0,
            name: None,
            suppressed: None,
            placed: true,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: crate::feature::node::NodeKind::Feature("Base".into()),
        })
        .collect::<Vec<_>>();
    let inputs = crate::feature::base::Inputs {
        bodies: &ir.geometry.bodies,
        nodes: &nodes,
        ..*inputs
    };
    crate::feature::base::project(
        ctx,
        &inputs,
        &mut crate::feature::operation::Operations::new(),
    )
}

#[test]
fn stored_base_keeps_history_order_suppression_and_native_result_identity() {
    let (design, base) = fixtures();
    let bytes = base_envelope_fixture(
        &acis_sphere_kernel_stream_with_body_key(21_800, 7),
        &design,
        &base,
    );
    let (ir, _report, fidelity) = InventorCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("synthetic Base decode")
        .into_parts();
    let neutral = cadmpeg_ir::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("neutral validation");
    assert!(
        !neutral
            .findings
            .iter()
            .any(|finding| finding.severity >= Severity::Error),
        "{:?}",
        neutral.findings
    );
    assert_eq!(ir.design.features.len(), 2);
    for feature in &ir.design.features {
        assert!(matches!(
            feature.definition.operation,
            FeatureOperation::Stored { .. }
        ));
        assert!(feature.native_ref.is_some());
    }
    let members = ir
        .design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .expect("history");
    let history = members
        .iter()
        .map(|member| {
            let Member::Feature(id) = member else {
                panic!("feature member")
            };
            ir.design
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .expect("history feature")
        })
        .collect::<Vec<_>>();
    assert!(history[0]
        .native_ref
        .as_ref()
        .expect("source")
        .as_str()
        .ends_with("-6"));
    assert_eq!(history[0].suppressed, Some(Dimension::Literal(true)));
    assert!(history[1]
        .native_ref
        .as_ref()
        .expect("source")
        .as_str()
        .ends_with("-1"));
    assert_eq!(history[1].suppressed, Some(Dimension::Literal(false)));
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let findings = InventorCodec
        .validate_native(&ctx, &ir, None)
        .expect("native validation");
    assert!(
        !findings
            .iter()
            .any(|finding| finding.severity >= Severity::Error),
        "{findings:?}"
    );
    let round_trip: cadmpeg_ir::CadIr =
        json::from_slice(&json::to_vec(&ir).expect("serialize")).expect("deserialize");
    let findings = InventorCodec
        .validate_native(&ctx, &round_trip, None)
        .expect("round-trip native validation");
    assert!(
        !findings
            .iter()
            .any(|finding| finding.severity >= Severity::Error),
        "{findings:?}"
    );
}

#[test]
fn base_keeps_native_operation_when_result_join_does_not_close() {
    for change in 0..10 {
        let (mut design, mut base) = fixtures();
        match change {
            0 => base.references[external::REVISION_INDEX..external::REVISION_INDEX + 4]
                .copy_from_slice(&1_u32.to_le_bytes()),
            1 => base.references[external::KEY_EXTENSION..external::KEY_EXTENSION + 2]
                .copy_from_slice(&1_u16.to_le_bytes()),
            2 => base.revisions[revision::REFERENCE_COUNT..revision::REFERENCE_COUNT + 2]
                .copy_from_slice(&2_u16.to_le_bytes()),
            3 => base.pairs[pair::SEGMENT_ID] ^= 1,
            4 => base.brep[0].1[link_layout::ENTITY_ID..link_layout::ENTITY_ID + 4]
                .copy_from_slice(&8_u32.to_le_bytes()),
            5 => {
                let duplicate = base.brep[0].clone();
                base.brep.push(duplicate);
            }
            6 => design[2].1[header::LEN..header::LEN + 4]
                .copy_from_slice(&0x8000_0004_u32.to_le_bytes()),
            7 => design[3].1[header::LEN..header::LEN + 4]
                .copy_from_slice(&0x8000_0001_u32.to_le_bytes()),
            8 => design[2].1[header::LEN..header::LEN + 4]
                .copy_from_slice(&0x8000_0000_u32.to_le_bytes()),
            _ => {
                let mut unused_revision = vec![0x43; 16];
                push_u16(&mut unused_revision, 0);
                push_u16(&mut unused_revision, 1);
                base.revisions.extend(unused_revision);
            }
        }
        let ir = decode(&design, &base);
        assert_eq!(ir.design.features.len(), 2);
        assert!(ir.design.features.iter().all(|feature| matches!(
            feature.definition.operation,
            FeatureOperation::Native { .. }
        )));
    }
}

#[test]
fn base_source_body_uses_its_local_carrier_and_independent_key() {
    let (mut design, base) = fixtures();
    design[2].1[header::LEN..header::LEN + 4].copy_from_slice(&0x8000_0009_u32.to_le_bytes());
    let mut link = base.brep[0].1.clone();
    link[link_layout::HEADER_ID..link_layout::HEADER_ID + 2].copy_from_slice(&88_u16.to_le_bytes());
    link[link_layout::SELECTION_SOURCE..link_layout::SELECTION_SOURCE + 4]
        .copy_from_slice(&101_u32.to_le_bytes());
    link[link_layout::BODY_REFERENCE..link_layout::BODY_REFERENCE + 4]
        .copy_from_slice(&0x8000_000a_u32.to_le_bytes());
    link[link_layout::ENTITY_ID..link_layout::ENTITY_ID + 4].copy_from_slice(&9_u32.to_le_bytes());
    design.push((base.brep[0].0, link));
    design.push((
        crate::kernel::KERNEL_RECORD_TYPE_ID,
        crate::test_support::test_fixtures::stored_kernel_body_fixture(
            &acis_sphere_kernel_stream_with_body_key(21_800, 9),
            0x8000_000a,
        ),
    ));
    let ir = decode(&design, &base);
    assert!(ir.design.features.iter().all(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::Stored { .. }
    )));
    let bytes = base_envelope_fixture(
        &acis_sphere_kernel_stream_with_body_key(21_800, 7),
        &design,
        &base,
    );
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic Base source envelope");
    let snapshot =
        cadmpeg_container::compound::CompoundSnapshot::new(&ctx, root).expect("compound");
    let document = crate::rse::RseInventory::build(
        &ctx,
        &snapshot,
        &mut crate::container::streams::Streams::default(),
    )
    .expect("RSe inventory");
    let inventory = crate::test_support::features(&ctx, &document).expect("feature inventory");
    let design_inventory = crate::design::inventory(&ctx, &document).expect("design inventory");
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (bounded, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("context");
    let projection = project_base(
        &bounded,
        &base_inputs(&document, &inventory, &design_inventory, &[]),
        &ir,
    )
    .expect("Base sources can be bounded independently");
    assert_eq!(projection.results.len(), 0);
    assert_eq!(projection.losses.len(), ir.design.features.len());
    for feature in &ir.design.features {
        assert!(
            projection.losses.iter().any(|note| {
                note.code == crate::loss::InventorLossCode::FeatureBaseSourceBounded.kind()
                    && note.message.contains(feature.id.as_str())
                    && note.message.contains("Entities")
            }),
            "{:?}",
            projection.losses
        );
    }
    assert!(bounded.resource_refusal().is_none());

    design[8].1[link_layout::ENTITY_ID..link_layout::ENTITY_ID + 4]
        .copy_from_slice(&10_u32.to_le_bytes());
    let ir = decode(&design, &base);
    assert!(ir.design.features.iter().all(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::Native { .. }
    )));
}

#[test]
fn base_result_follows_nonzero_external_revision_and_segment_indices() {
    let (mut design, mut base) = fixtures();
    base.pairs.splice(0..0, [0x19; 32]);
    base.revisions[revision::SEGMENT_PAIR_INDEX..revision::SEGMENT_PAIR_INDEX + 2]
        .copy_from_slice(&1_u16.to_le_bytes());
    let mut other_revision = vec![0x18; 16];
    push_u16(&mut other_revision, 0);
    push_u16(&mut other_revision, 1);
    base.revisions.splice(0..0, other_revision);
    base.references[external::REVISION_INDEX..external::REVISION_INDEX + 4]
        .copy_from_slice(&1_u32.to_le_bytes());
    let mut other_reference = Vec::new();
    push_u32(&mut other_reference, 0);
    push_u16(&mut other_reference, 0);
    push_u16(&mut other_reference, 66);
    base.references.splice(0..0, other_reference);
    design[3].1[header::LEN..header::LEN + 4].copy_from_slice(&2_u32.to_le_bytes());
    let ir = decode(&design, &base);
    assert!(ir.design.features.iter().all(|feature| matches!(
        feature.definition.operation,
        FeatureOperation::Stored { .. }
    )));
}

#[test]
fn base_projection_rejects_duplicate_segment_identifiers() {
    use cadmpeg_container::compound::CompoundSnapshot;

    use crate::rse::{RseInventory, SegmentKind, SegmentMetaState};

    let (design, base) = fixtures();
    let bytes = base_envelope_fixture(
        &acis_sphere_kernel_stream_with_body_key(21_800, 7),
        &design,
        &base,
    );
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound");
    let mut document = RseInventory::build(
        &ctx,
        &snapshot,
        &mut crate::container::streams::Streams::default(),
    )
    .expect("RSe inventory");
    let features = crate::test_support::features(&ctx, &document).expect("feature inventory");
    let ir = decode(&design, &base);
    let design = crate::design::inventory(&ctx, &document).expect("design inventory");
    let keys = ir
        .native
        .namespace_any("inventor")
        .expect("native namespace")
        .arena_as("body_native_keys")
        .expect("body keys");
    assert_eq!(
        project_base(
            &ctx,
            &base_inputs(&document, &features, &design, &keys),
            &ir
        )
        .expect("valid Base projection")
        .results
        .len(),
        2
    );
    let target_id = document
        .segments
        .iter()
        .find_map(|segment| match &segment.meta {
            SegmentMetaState::Parsed(meta) if segment.kind == SegmentKind::PmBRep => {
                Some(meta.segment_id)
            }
            _ => None,
        })
        .expect("current carrier metadata");
    for segment in &mut document.segments {
        if let SegmentMetaState::Parsed(meta) = &mut segment.meta {
            meta.segment_id = target_id;
        }
    }
    assert_eq!(
        project_base(
            &ctx,
            &base_inputs(&document, &features, &design, &keys),
            &ir
        )
        .expect("ambiguous Base projection")
        .results
        .len(),
        0
    );
}
