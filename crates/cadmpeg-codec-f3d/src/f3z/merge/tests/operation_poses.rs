// SPDX-License-Identifier: Apache-2.0
//! Operation-table poses projected around the boundary and contained passes.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_test_support::assembly::translation;

use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::xref::operation_pose::OperationPose;

const CARRIER: &str = "f3d:Design1/BulkStream.dat:design-component-occurrence#10";

fn x_of(transform: Option<Transform>) -> f64 {
    transform.unwrap().rows()[0][3]
}

#[test]
fn a_second_projection_places_an_operation_pose_under_its_moved_parent() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let holder = OccurrenceId::mint("f3d:model:occurrence#holder").unwrap();
    let child = OccurrenceId::mint("f3d:model:occurrence#child").unwrap();
    let mut root = ProductDefinition::new(
        ProductDefinitionId::mint("f3d:model:product-definition#root").unwrap(),
        Storage::Embedded,
    );
    root.occurrences = vec![holder.clone()];
    let holder_definition =
        ProductDefinitionId::mint("f3d:model:product-definition#holder").unwrap();
    let mut holder_document = ProductDefinition::new(holder_definition.clone(), Storage::Embedded);
    holder_document.occurrences = vec![child.clone()];
    let part = ProductDefinitionId::mint("f3d:model:product-definition#part").unwrap();
    ir.model.product_definitions = vec![
        root,
        holder_document,
        ProductDefinition::new(part.clone(), Storage::Embedded),
    ];
    let mut child_occurrence = Occurrence::new(child.clone(), part, Some(Transform::identity()));
    child_occurrence.native_ref = cadmpeg_ir::native::native_record_id(CARRIER);
    ir.model.occurrences = vec![
        Occurrence::new(
            holder.clone(),
            holder_definition,
            Some(translation(5.0, 0.0, 0.0)),
        ),
        child_occurrence,
    ];
    let carrier = DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: CARRIER.to_owned(),
        class_tag: "318".to_owned().try_into().unwrap(),
        record_index: 10,
        byte_offset: 0,
        component_record_index: 3,
        component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: "22222222-2222-4222-8222-000000000010"
            .to_owned()
            .try_into()
            .unwrap(),
        placement: DesignComponentOccurrencePlacement::Base,
        owner_entity: 4,
    })
    .unwrap();
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &[carrier])
        .unwrap();
    let poses = BTreeMap::from([(
        CARRIER.to_owned(),
        OperationPose {
            matrix: Transform::affine([
                [1.0, 0.0, 0.0, 5.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .unwrap()
            .rows(),
            frame: Vec::new(),
            carrier: 20,
            source_root_record_index: 3,
            outer_record_index: None,
            path_record_indices: vec![10],
            path_ordinal: None,
            table_version: Some(1),
            record: None,
            overruled: false,
            container_unconfirmed: false,
        },
    )]);
    let mut protected = BTreeSet::new();
    let mut losses = Vec::new();
    super::super::project_operation_poses_around(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut ir,
        (&poses, &BTreeMap::new()),
        &mut protected,
        &mut losses,
        |ir, _, _| {
            ir.model.occurrences[0].transform = Some(translation(20.0, 0.0, 0.0));
            Ok(0)
        },
    )
    .unwrap();
    assert!((x_of(ir.model.occurrences[1].transform) - 30.0).abs() < 1e-9);
    assert!(protected.contains(&child));
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::OperationPoseDisagrees.kind()));
}

fn local_carrier(record_index: u64) -> String {
    format!("f3d:Design1/BulkStream.dat:design-component-occurrence#{record_index}")
}

/// A holder at 5 mm with `children` instances of one occurrence record, whose stored
/// placement is the identity.
fn holder_with(children: usize) -> cadmpeg_ir::CadIr {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let definition = |name: &str| {
        ProductDefinitionId::mint(format!("f3d:model:product-definition#{name}")).unwrap()
    };
    let holder = OccurrenceId::mint("f3d:model:occurrence#holder").unwrap();
    let mut root = ProductDefinition::new(definition("root"), Storage::Embedded);
    root.occurrences = vec![holder.clone()];
    let mut holder_occurrence = Occurrence::new(
        holder,
        definition("holder"),
        Some(translation(5.0, 0.0, 0.0)),
    );
    holder_occurrence.native_ref = cadmpeg_ir::native::native_record_id(local_carrier(12));
    ir.model.occurrences = vec![holder_occurrence];
    let mut holder_document = ProductDefinition::new(definition("holder"), Storage::Embedded);
    for at in 0..children {
        let child = OccurrenceId::mint(format!("f3d:model:occurrence#child-{at}")).unwrap();
        holder_document.occurrences.push(child.clone());
        let mut occurrence =
            Occurrence::new(child, definition("part"), Some(Transform::identity()));
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(local_carrier(10));
        ir.model.occurrences.push(occurrence);
    }
    ir.model.product_definitions = vec![
        root,
        holder_document,
        ProductDefinition::new(definition("part"), Storage::Embedded),
    ];
    let records = [10_u32, 12].map(|record_index| {
        DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: local_carrier(u64::from(record_index)),
            class_tag: "318".to_owned().try_into().unwrap(),
            record_index,
            byte_offset: 0,
            component_record_index: 3,
            component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
                .to_owned()
                .try_into()
                .unwrap(),
            occurrence_guid: format!("22222222-2222-4222-8222-0000000000{record_index}")
                .try_into()
                .unwrap(),
            placement: DesignComponentOccurrencePlacement::Base,
            owner_entity: 4,
        })
        .unwrap()
    });
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"))
        .set_arena(&ctx, "design_component_occurrences", &records)
        .unwrap();
    ir
}

/// A version-three table for record 10 inside record 12.
fn nested_pose(world_cm: f64) -> BTreeMap<String, OperationPose> {
    BTreeMap::from([(
        local_carrier(10),
        OperationPose {
            matrix: translation(world_cm, 0.0, 0.0).rows(),
            frame: Vec::new(),
            carrier: 20,
            source_root_record_index: 3,
            outer_record_index: Some(12),
            path_record_indices: vec![12, 10],
            path_ordinal: None,
            table_version: Some(3),
            record: None,
            overruled: false,
            container_unconfirmed: false,
        },
    )])
}

fn count(losses: &[cadmpeg_ir::report::loss::LossNote], code: F3dLossCode) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

#[test]
fn the_frame_loss_follows_the_parents_final_pose() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    // The second projection puts the child at its stored placement (identity) below the
    // holder at 20 mm, or 30 mm away from it.
    for (world_cm, charged) in [(2.0, 0), (5.0, 1)] {
        let mut ir = holder_with(1);
        let mut losses = Vec::new();
        super::super::project_operation_poses_around(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            (&nested_pose(world_cm), &BTreeMap::new()),
            &mut BTreeSet::new(),
            &mut losses,
            |ir, _, _| {
                ir.model.occurrences[0].transform = Some(translation(20.0, 0.0, 0.0));
                Ok(0)
            },
        )
        .unwrap();
        let local = x_of(ir.model.occurrences[1].transform);
        assert!((local - (world_cm * 10.0 - 20.0)).abs() < 1e-9, "{local}");
        assert_eq!(
            count(&losses, F3dLossCode::OperationPoseFrameAssumed),
            charged,
            "{world_cm}"
        );
    }
}

#[test]
fn a_pose_that_the_second_projection_refuses_keeps_its_frame_loss() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    // The first projection puts both instances 15 mm from the holder (world 20 mm). Then
    // component paths place `replaced` of them at 50 mm.
    for (replaced, charged) in [(1, 1), (2, 0)] {
        let mut ir = holder_with(2);
        let mut losses = Vec::new();
        super::super::project_operation_poses_around(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &mut ir,
            (&nested_pose(2.0), &BTreeMap::new()),
            &mut BTreeSet::new(),
            &mut losses,
            |ir, protected, _| {
                for occurrence in &mut ir.model.occurrences[1..=replaced] {
                    occurrence.transform = Some(translation(50.0, 0.0, 0.0));
                    protected.insert(occurrence.id.clone());
                }
                Ok(0)
            },
        )
        .unwrap();
        assert!((x_of(ir.model.occurrences[1].transform) - 50.0).abs() < 1e-9);
        let second = if replaced == 1 { 15.0 } else { 50.0 };
        assert!((x_of(ir.model.occurrences[2].transform) - second).abs() < 1e-9);
        assert_eq!(
            count(&losses, F3dLossCode::OperationPoseFrameAssumed),
            charged
        );
        assert_eq!(count(&losses, F3dLossCode::OperationPoseDisagrees), 1);
        assert!(losses
            .iter()
            .all(|loss| !loss.message.contains("keeps its stored pose")));
    }
}
