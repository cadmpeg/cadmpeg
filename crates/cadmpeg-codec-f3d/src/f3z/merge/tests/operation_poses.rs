// SPDX-License-Identifier: Apache-2.0
//! Operation-table poses projected around the boundary and contained passes.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use crate::loss::F3dLossCode;
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::xref::operation_pose::OperationPose;

const CARRIER: &str = "f3d:Design1/BulkStream.dat:design-component-occurrence#10";

fn translate_x(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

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
        Occurrence::new(holder.clone(), holder_definition, Some(translate_x(5.0))),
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
        .namespace_mut(cadmpeg_ir::codec_id!("f3d"))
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
        },
    )]);
    let mut protected = BTreeSet::new();
    let mut losses = Vec::new();
    super::super::project_operation_poses_around(
        &ctx,
        &mut ir,
        &poses,
        &mut protected,
        &mut losses,
        &BTreeMap::new(),
        |ir, _, _| {
            ir.model.occurrences[0].transform = Some(translate_x(20.0));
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

#[test]
fn the_frame_loss_follows_the_parents_final_pose() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let carrier = |record_index: u64| {
        format!("f3d:Design1/BulkStream.dat:design-component-occurrence#{record_index}")
    };
    // The second projection puts the child at its stored placement (identity) below the
    // holder at 20 mm, or 30 mm away from it.
    for (world_cm, charged) in [(2.0, 0), (5.0, 1)] {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let definition = |name: &str| {
            ProductDefinitionId::mint(format!("f3d:model:product-definition#{name}")).unwrap()
        };
        let holder = OccurrenceId::mint("f3d:model:occurrence#holder").unwrap();
        let child = OccurrenceId::mint("f3d:model:occurrence#child").unwrap();
        let mut root = ProductDefinition::new(definition("root"), Storage::Embedded);
        root.occurrences = vec![holder.clone()];
        let mut holder_document = ProductDefinition::new(definition("holder"), Storage::Embedded);
        holder_document.occurrences = vec![child.clone()];
        ir.model.product_definitions = vec![
            root,
            holder_document,
            ProductDefinition::new(definition("part"), Storage::Embedded),
        ];
        let mut holder_occurrence =
            Occurrence::new(holder, definition("holder"), Some(translate_x(5.0)));
        holder_occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier(12));
        let mut child_occurrence =
            Occurrence::new(child, definition("part"), Some(Transform::identity()));
        child_occurrence.native_ref = cadmpeg_ir::native::native_record_id(carrier(10));
        ir.model.occurrences = vec![holder_occurrence, child_occurrence];
        let records = [10_u32, 12].map(|record_index| {
            DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
                id: carrier(u64::from(record_index)),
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
            .namespace_mut(cadmpeg_ir::codec_id!("f3d"))
            .set_arena(&ctx, "design_component_occurrences", &records)
            .unwrap();
        let poses = BTreeMap::from([(
            carrier(10),
            OperationPose {
                matrix: translate_x(world_cm).rows(),
                frame: Vec::new(),
                carrier: 20,
                source_root_record_index: 3,
                outer_record_index: Some(12),
                path_record_indices: vec![12, 10],
                path_ordinal: None,
                table_version: Some(3),
            },
        )]);
        let mut losses = Vec::new();
        super::super::project_operation_poses_around(
            &ctx,
            &mut ir,
            &poses,
            &mut BTreeSet::new(),
            &mut losses,
            &BTreeMap::new(),
            |ir, _, _| {
                ir.model.occurrences[0].transform = Some(translate_x(20.0));
                Ok(0)
            },
        )
        .unwrap();
        let local = x_of(ir.model.occurrences[1].transform);
        assert!((local - (world_cm * 10.0 - 20.0)).abs() < 1e-9, "{local}");
        assert_eq!(
            losses
                .iter()
                .filter(|loss| loss.code == F3dLossCode::OperationPoseFrameAssumed.kind())
                .count(),
            charged,
            "{world_cm}"
        );
    }
}
