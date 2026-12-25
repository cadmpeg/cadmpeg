// SPDX-License-Identifier: Apache-2.0
//! The bodies that only the partition of a configuration that is not active
//! holds: an evaluation states them, or they leave the geometry with a loss.

use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Cursor;

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;
use crate::test_support::container::{sldprt_with_body, sldprt_with_colliding_sites};
use crate::SldprtCodec;

fn decoded(source: Vec<u8>) -> CadIr {
    let (ir, _, _) = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap()
        .into_parts();
    ir
}

/// The geometry of two partitions, `Config-0` and `Config-1`, one body each,
/// with a root definition that lists the first body, the active one.
fn two_partitions() -> (CadIr, BodyId, BodyId) {
    let mut ir = decoded(sldprt_with_colliding_sites());
    let [active, stored] = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>()
        .try_into()
        .expect("one body per partition");
    ir.model.product_definitions.clear();
    let mut root = ProductDefinition::root(
        mint::<ProductDefinitionId>("sldprt:model:product-definition#root"),
        ExternalDocument::default(),
    );
    root.bodies = vec![active.clone()];
    ir.model.product_definitions.push(root);
    (ir, active, stored)
}

fn drop_unstated(ir: &mut CadIr, stored: &HashMap<BodyId, usize>) -> Vec<LossNote> {
    let mut losses = Vec::new();
    super::super::retired_states::drop_unstated(
        &service_decode_context(),
        ir,
        &mut [],
        &mut Annotations::default(),
        &mut [],
        stored,
        &mut losses,
    )
    .unwrap();
    losses
}

fn body_ids(ir: &CadIr) -> Vec<&BodyId> {
    ir.geometry.bodies.iter().map(|body| &body.id).collect()
}

fn unlisted_findings(ir: &CadIr) -> usize {
    cadmpeg_ir::validate::validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .filter(|finding| format!("{finding:?}").contains("products.body-listed-no-definition"))
        .count()
}

#[test]
fn a_stored_body_that_no_evaluation_states_leaves_the_geometry_with_a_loss() {
    let (mut ir, active, stored) = two_partitions();
    assert_eq!(unlisted_findings(&ir), 1);
    let faces = ir.geometry.faces.len();

    let losses = drop_unstated(&mut ir, &HashMap::from([(stored.clone(), 1)]));

    assert_eq!(body_ids(&ir), [&active]);
    assert_eq!(ir.geometry.faces.len(), faces / 2);
    assert_eq!(unlisted_findings(&ir), 0);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, SldprtLossCode::ConfigStateUnstated.kind());
    assert!(loss
        .message
        .contains(&format!("{} (Config-1-Partition)", stored.as_str())));
}

#[test]
fn a_stored_body_that_an_evaluation_states_is_retired_without_a_second_loss() {
    let (mut ir, active, stored) = two_partitions();
    let ctx = service_decode_context();
    let configuration = mint::<ConfigurationId>("sldprt:model:configuration#7:1");
    let retired = crate::design_v11::states::unstated_records(
        &ctx,
        &ir.geometry,
        std::slice::from_ref(&stored),
        std::slice::from_ref(&active),
    )
    .unwrap()
    .into_keys()
    .map(|id| (id, configuration.clone()))
    .collect::<BTreeMap<_, _>>();
    let mut losses = Vec::new();
    super::super::retired_states::retire(
        &mut ir,
        &mut [],
        &mut Annotations::default(),
        &mut [],
        &retired,
        &mut losses,
    )
    .unwrap();

    losses.extend(drop_unstated(
        &mut ir,
        &HashMap::from([(stored.clone(), 1)]),
    ));

    assert_eq!(body_ids(&ir), [&active]);
    assert_eq!(unlisted_findings(&ir), 0);
    assert!(losses.is_empty(), "no loss for a stated state: {losses:#?}");
}

#[test]
fn a_stored_body_that_a_definition_lists_stays() {
    let (mut ir, active, stored) = two_partitions();
    ir.model.product_definitions[0].bodies.push(stored.clone());

    let losses = drop_unstated(&mut ir, &HashMap::from([(stored.clone(), 1)]));

    assert_eq!(body_ids(&ir), [&active, &stored]);
    assert!(losses.is_empty());
}

#[test]
fn a_single_partition_states_no_stored_body() {
    let mut ir = decoded(sldprt_with_body(
        &crate::test_support::parasolid::triangle_body(),
    ));
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    let partitions = [(0, bodies.clone())];

    let (current, stored) = super::super::configuration_body_roles(&ir, &partitions, false);
    let stored = super::super::stored_body_partitions(&partitions, &stored);
    let losses = drop_unstated(&mut ir, &stored);

    assert_eq!(current, bodies);
    assert!(stored.is_empty());
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>(),
        bodies
    );
    assert!(losses.is_empty());
}

#[test]
fn the_active_partition_parts_current_from_stored_bodies() {
    let (mut ir, active, stored) = two_partitions();
    let source = ir.source.as_mut().expect("a decoded source");
    source.attributes.insert(
        cadmpeg_core::nonblank_literal!("active_parasolid_block"),
        "Contents/Config-0-Partition".into(),
    );
    let partitions = [(0, vec![active.clone()]), (1, vec![stored.clone()])];

    let (current, others) = super::super::configuration_body_roles(&ir, &partitions, false);

    assert_eq!(current, [active]);
    assert_eq!(others, HashSet::from([stored.clone()]));
    assert_eq!(
        super::super::stored_body_partitions(&partitions, &others),
        HashMap::from([(stored, 1)])
    );
}

#[test]
fn a_stored_body_that_an_evaluation_holds_leaves_without_an_unstated_loss() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::ids::{ContainerId, EvaluationId};
    use cadmpeg_ir::design::refs::{Evaluated, Position};

    let (mut ir, active, stored) = two_partitions();
    let configuration = mint::<ConfigurationId>("sldprt:model:configuration#7:1");
    let records = cadmpeg_ir::document::Topology {
        bodies: ir
            .geometry
            .bodies
            .iter()
            .filter(|body| body.id == stored)
            .cloned()
            .collect(),
        ..Default::default()
    };
    ir.design.evaluations.push(Evaluation {
        id: mint::<EvaluationId>("sldprt:model:evaluation#7:1"),
        scope: ir.model.product_definitions[0].id.clone(),
        configuration: Some(configuration.clone()),
        of: Evaluated::State(Position::Start(mint::<ContainerId>(
            "sldprt:model:container#timeline",
        ))),
        status: EvaluationStatus::Current,
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records,
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    });

    let losses = drop_unstated(&mut ir, &HashMap::from([(stored.clone(), 1)]));

    assert_eq!(body_ids(&ir), [&active]);
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != SldprtLossCode::ConfigStateUnstated.kind()),
        "{losses:#?}"
    );
}
