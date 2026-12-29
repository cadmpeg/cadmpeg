// SPDX-License-Identifier: Apache-2.0

use super::{emit_model_features, listings, Listing};

fn row(feature_id: u32) -> crate::feature::rows::FeatureRow {
    crate::feature::rows::FeatureRow {
        feature_id,
        body_offset: 30,
        offset: 20,
        ..crate::test_support::feature_row(40, None)
    }
}

fn operation(feature_id: u32) -> crate::feature::operations::FeatureOperation {
    crate::feature::operations::FeatureOperation {
        feature_id,
        kind: crate::feature::operations::OperationKind::Native,
        name: crate::feature::operations::OperationName::Derived,
        recipe: crate::feature::operations::RecipeResolution::None,
        display_state_conflict: false,
        depdb: None,
        offset: 0,
    }
}

#[test]
fn a_feature_with_rows_alone_follows_the_operations_whose_rows_precede_it() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.operations = [40, 12, 30].map(operation).to_vec();
    scan.features.rows = [7, 12, 8, 40, 8, 9].map(row).to_vec();
    let order = listings(&scan.features)
        .into_iter()
        .map(|listing| match listing {
            Listing::Operation(operation) => operation.feature_id,
            Listing::Row(row) => row.feature_id,
        })
        .collect::<Vec<_>>();
    assert_eq!(order, [7, 40, 12, 8, 9, 30]);
}

#[test]
fn datum_and_pre_loop_features_keep_outputs_when_a_later_feature_refreshes() {
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::topology::{Body, BodyKind};
    use cadmpeg_ir::AnnotationBuilder;
    use cadmpeg_test_support::ids::mint;

    use crate::datum::{DatumPlane, DatumPlaneRecord};
    use crate::decode::feature_record::FeatureRecord;
    use crate::decode::operation::{Edges, Operation, Round};
    use crate::decode::source_carriers::SourceUnitCarriers;

    let mut scan = crate::test_support::empty_container_scan();
    scan.planes.datums.push(
        DatumPlaneRecord::new(
            1,
            5,
            DatumPlane::new(crate::axis::Axis::Z, 0.0).expect("datum plane"),
            0.0,
            [[None; 2]; 2],
            0,
        )
        .expect("datum record"),
    );
    scan.features.operations.push(operation(20));

    let body_id = mint::<cadmpeg_ir::ids::BodyId>("creo:feature:extrusion#1:body");
    let mut ir = CadIr::empty();
    ir.geometry
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Solid));

    let mut carriers = SourceUnitCarriers::default();
    carriers.admit_feature(FeatureRecord::new(
        mint("creo:model:feature#1"),
        Operation::StoredGeometry,
    ));
    let consumer_id = mint::<cadmpeg_ir::design::ids::FeatureId>("creo:model:feature#10");
    carriers.admit_feature(FeatureRecord::new(
        consumer_id.clone(),
        Operation::Round(Round {
            edges: Edges::Generated {
                entities: vec![(mint("creo:model:feature#1"), 1)],
                native: NonBlankString::new("creo:allfeatur:edgs_affected#10:1".to_owned())
                    .expect("native"),
            },
            radius: None,
        }),
    ));

    let mut annotations = AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        emit_model_features(ctx, &scan, &ir, &mut annotations, &mut carriers)
    })
    .expect("emit features");

    let consumer = carriers
        .features()
        .iter()
        .find(|feature| feature.id == consumer_id)
        .expect("consumer feature retained");
    assert_eq!(
        consumer.outputs,
        vec![body_id],
        "pre-loop features must not be double-indexed as duplicates during refresh"
    );
}
