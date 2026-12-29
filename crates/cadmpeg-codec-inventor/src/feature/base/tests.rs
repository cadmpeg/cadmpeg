// SPDX-License-Identifier: Apache-2.0
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_asm::kernel_header::RefWidth;
use std::collections::HashMap;
use std::rc::Rc;

use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::CompoundSnapshot;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossKind;

use crate::feature::base::{cached_carrier_entity, reference_counts, CarrierBodies, SourceBody};
use crate::feature::history_views::{ResultStates, StateLimit, StateModel};
use crate::kernel::{parse_carrier, ActiveCarrier};
use crate::layout::{meta_external_reference as external, meta_external_revision as revision};
use crate::loss::InventorLossCode;
use crate::records::{MetaSection, ReferenceTable};
use crate::rse::RseInventory;
use crate::test_support::base_envelope::{
    decode, derived_at_version, fixtures, state_model, SyntheticRecords, RESULT_KEY, SOURCE_INDEX,
};
use crate::test_support::history_carrier::{carrier_bytes, framed_carrier, CURRENT_BODY_KEY};
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream_with_body_key, base_envelope_fixture, BaseEnvelopeRecords,
};

#[test]
fn external_reference_counts_reject_dangling_revision_indices() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let mut revision_bytes = [0_u8; revision::LEN * 2];
    for (index, count) in [2_u16, 1].into_iter().enumerate() {
        let offset = index * revision::LEN + revision::REFERENCE_COUNT;
        revision_bytes[offset..offset + 2].copy_from_slice(&count.to_le_bytes());
    }
    let revisions = MetaSection {
        number: crate::records::MetaSectionNumber::Eight,
        discriminator: 2,
        payload: View::over_retained(&revision_bytes),
    };
    let mut reference_bytes = [0_u8; external::LEN * 3];
    reference_bytes[external::LEN..external::LEN + 4].copy_from_slice(&1_u32.to_le_bytes());
    let references = MetaSection {
        number: crate::records::MetaSectionNumber::Ten,
        discriminator: 3,
        payload: View::over_retained(&reference_bytes),
    };
    assert_eq!(
        reference_counts(
            &ctx,
            &ReferenceTable::read(None, &revisions, revision::LEN)
                .expect("locate the reference table"),
            &ReferenceTable::read(None, &references, external::LEN)
                .expect("locate the reference table")
        )
        .expect("reference counts"),
        Some(vec![2, 1])
    );
    let mut inconsistent_bytes = revision_bytes;
    inconsistent_bytes[revision::LEN + revision::REFERENCE_COUNT..][..2]
        .copy_from_slice(&2_u16.to_le_bytes());
    let inconsistent_revisions = MetaSection {
        payload: View::over_retained(&inconsistent_bytes),
        ..revisions
    };
    assert!(reference_counts(
        &ctx,
        &ReferenceTable::read(None, &inconsistent_revisions, revision::LEN)
            .expect("locate the reference table"),
        &ReferenceTable::read(None, &references, external::LEN)
            .expect("locate the reference table")
    )
    .expect("inconsistent reference count")
    .is_none());
    let mut invalid_bytes = reference_bytes;
    invalid_bytes[external::LEN..external::LEN + 4].copy_from_slice(&2_u32.to_le_bytes());
    let references = MetaSection {
        payload: View::over_retained(&invalid_bytes),
        ..references
    };
    assert!(reference_counts(
        &ctx,
        &ReferenceTable::read(None, &revisions, revision::LEN).expect("locate the reference table"),
        &ReferenceTable::read(None, &references, external::LEN)
            .expect("locate the reference table")
    )
    .expect("invalid references")
    .is_none());
}

fn after_a_first_inspection(
    checks: impl FnOnce(
        &DecodeContext<'_>,
        &ActiveCarrier<'_>,
        u32,
        &mut HashMap<(&'static str, u32), CarrierBodies>,
    ),
) {
    let bytes = framed_carrier(&carrier_bytes(RefWidth::Eight, false));
    let entity = u32::try_from(CURRENT_BODY_KEY).expect("fixture body key");
    let arena = DecodeArena::new();
    let (ordinary, view) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("input");
    let carrier =
        parse_carrier(view, &cadmpeg_ir::identity_key!("seg"), 0, 0, 18).expect("carrier");
    let mut carriers = HashMap::new();
    assert!(matches!(
        cached_carrier_entity(&ordinary, &carrier, "seg", 0, entity, &mut carriers)
            .expect("source check"),
        SourceBody::Present
    ));
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (bounded, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("input");
    checks(&bounded, &carrier, entity, &mut carriers);
}

#[test]
fn a_base_source_inspection_contains_its_entity_limit() {
    after_a_first_inspection(|bounded, carrier, entity, _| {
        let mut carriers = HashMap::new();
        let checked = cached_carrier_entity(bounded, carrier, "seg", 0, entity, &mut carriers)
            .expect("source check");
        let SourceBody::Bounded(limit) = checked else {
            panic!("source entity cap");
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::Entities
        );
        assert!(bounded.resource_refusal().is_none());
    });
}

#[test]
fn a_second_source_entity_reuses_the_carrier_inspection() {
    after_a_first_inspection(|bounded, carrier, entity, carriers| {
        assert!(matches!(
            cached_carrier_entity(bounded, carrier, "seg", 0, entity, carriers)
                .expect("reused source check"),
            SourceBody::Present
        ));
        assert!(matches!(
            cached_carrier_entity(
                bounded,
                carrier,
                "seg",
                0,
                entity.saturating_add(1),
                carriers
            )
            .expect("reused missing entity"),
            SourceBody::Absent
        ));
        assert!(matches!(
            cached_carrier_entity(bounded, carrier, "seg", 1, entity, carriers)
                .expect("other record"),
            SourceBody::Bounded(_)
        ));
        assert_eq!(carriers.len(), 2);
    });
}

struct Fixed {
    introduces: bool,
    outcome: fn(&CadIr) -> StateModel,
    model: CadIr,
}

impl ResultStates for Fixed {
    fn after(
        &self,
        _: &DecodeContext<'_>,
        source_index: u32,
    ) -> Result<Rc<StateModel>, CodecError> {
        assert_eq!(source_index, SOURCE_INDEX);
        Ok(Rc::new((self.outcome)(&self.model)))
    }

    fn introduces(&self, source_index: u32, key: i64) -> bool {
        self.introduces && source_index == SOURCE_INDEX && key == RESULT_KEY
    }
}

fn holding(model: &CadIr) -> StateModel {
    StateModel::Model(crate::test_support::history_carrier::state_evidence(model))
}

fn project_without_final_body(states: &Fixed) -> (usize, Vec<LossKind>) {
    project_records_without_final_body(fixtures(), states)
}

fn project_records_without_final_body(
    (design_recs, base_recs): (SyntheticRecords, BaseEnvelopeRecords),
    states: &Fixed,
) -> (usize, Vec<LossKind>) {
    let bytes = base_envelope_fixture(
        &acis_sphere_kernel_stream_with_body_key(21_800, 7),
        &design_recs,
        &base_recs,
    );
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let snapshot = CompoundSnapshot::new(&ctx, root).expect("compound");
    let document =
        RseInventory::build(&ctx, &snapshot, &mut StreamLedger::default()).expect("RSe inventory");
    let features = crate::test_support::features(&ctx, &document).expect("feature inventory");
    let (design, _) =
        crate::decode::design_records::inventory(&ctx, &document).expect("design inventory");
    let sketches = crate::sketch::inventory(&ctx, &document).expect("sketch inventory");
    let ir = decode(&design_recs, &base_recs);
    let nodes = features
        .features
        .iter()
        .map(|source| {
            let label = features.labels.iter().find(|label| {
                label.identity.segment_token == source.identity.segment_token
                    && label.header.owner.record_ordinal() == Some(source.identity.record_ordinal)
            });
            crate::feature::node::Node::feature(&source.identity, source.id(), 0, label)
                .expect("node")
        })
        .collect::<Vec<_>>();
    let keys: Vec<BodyNativeKey> = Vec::new();
    let mut operations = crate::feature::operation::Operations::new();
    let projection = crate::feature::base::project(
        &ctx,
        &crate::feature::base::Inputs {
            document: &document,
            inventory: &features,
            design: &design,
            transforms: &sketches.transforms,
            keys: &keys,
            bodies: &ir.geometry.bodies,
            nodes: &nodes,
            states: Some(states),
            external_references: &[],
        },
        &mut operations,
    )
    .expect("Base projection");
    let codes = projection
        .losses
        .iter()
        .map(|note| note.code.clone())
        .collect();
    if projection.results.len() == 2 {
        for result in &projection.results {
            assert_eq!(result.bodies.len(), 1);
            let options = &projection.options[&result.output_of];
            assert!(
                options.contains_key(&cadmpeg_ir::codec_name!("inventor:base_result_body_link"))
            );
            assert!(result.bodies[0].as_str().ends_with("-3"));
            let node = nodes
                .iter()
                .find(|node| node.id == result.output_of)
                .expect("result node");
            assert!(matches!(
                operations.get(&node.record),
                Some(crate::feature::operation::Operation::Stored { .. })
            ));
        }
    }
    (projection.results.len(), codes)
}

#[test]
fn a_result_body_that_its_state_introduces_types_the_base() {
    let states = Fixed {
        introduces: true,
        outcome: holding,
        model: state_model(),
    };
    assert_eq!(project_without_final_body(&states), (2, Vec::new()));
}

#[test]
fn a_state_that_does_not_decode_or_passed_its_cap_stays_native_with_its_loss() {
    for outcome in [
        |_: &CadIr| StateModel::Failed,
        |_: &CadIr| StateModel::Bounded(StateLimit::Work),
    ] {
        let states = Fixed {
            introduces: true,
            outcome,
            model: CadIr::empty(),
        };
        let (transferred, codes) = project_without_final_body(&states);
        assert_eq!(transferred, 0);
        assert_eq!(codes, vec![state_loss(); 2]);
    }
    let states = Fixed {
        introduces: true,
        outcome: |_| StateModel::Unavailable,
        model: CadIr::empty(),
    };
    let (transferred, codes) = project_without_final_body(&states);
    assert_eq!(transferred, 0);
    assert_eq!(codes, vec![state_loss(); 2]);
}

fn state_loss() -> LossKind {
    InventorLossCode::FeatureBaseResultStateNative
        .note("state")
        .code
}

#[test]
fn a_derived_result_whose_state_does_not_decode_or_passed_its_cap_stays_native_with_its_loss() {
    let loss = InventorLossCode::FeatureDerivedResultNative
        .note("state")
        .code;
    for outcome in [
        |_: &CadIr| StateModel::Failed,
        |_: &CadIr| StateModel::Bounded(StateLimit::Work),
        |_: &CadIr| StateModel::Unavailable,
    ] {
        let states = Fixed {
            introduces: true,
            outcome,
            model: CadIr::empty(),
        };
        let (transferred, codes) =
            project_records_without_final_body(derived_at_version(false, 19), &states);
        assert_eq!(transferred, 0);
        assert_eq!(codes, vec![loss.clone()]);
    }
}

#[test]
fn plain_base_without_final_body_emits_loss_when_not_introduced() {
    let states = Fixed {
        introduces: false,
        outcome: |_| StateModel::Unavailable,
        model: CadIr::empty(),
    };
    let (transferred, codes) = project_without_final_body(&states);
    assert_eq!(transferred, 0);
    assert_eq!(codes, vec![state_loss(); 2]);
}

#[test]
fn plain_base_with_absent_source_body_emits_loss() {
    let (mut design, base) = fixtures();
    // Point slot-0 source wrapper to a non-existent qualified record so SourceBody::Absent fires.
    design[2].1
        [crate::layout::pm_dc_content_header::LEN..crate::layout::pm_dc_content_header::LEN + 4]
        .copy_from_slice(&0x8000_00ff_u32.to_le_bytes());
    let states = Fixed {
        introduces: false,
        outcome: |_| StateModel::Unavailable,
        model: CadIr::empty(),
    };
    let (transferred, codes) = project_records_without_final_body((design, base), &states);
    assert_eq!(transferred, 0);
    assert_eq!(codes, vec![state_loss(); 2]);
}
