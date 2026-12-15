// SPDX-License-Identifier: Apache-2.0

use super::{add_surface_prototype_feature_dependencies, reconciled_dependencies};
use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Chamfer, Faces, Operand, Operation, Round, Thicken};
use crate::decode::source_carriers::SourceUnitCarriers;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::document::CadIr;
use std::collections::BTreeMap;

fn feature_id(id: &str) -> IrFeatureId {
    IrFeatureId::mint(id).expect("identity grammar")
}

fn merge(id: &str) -> FeatureRecord {
    FeatureRecord::new(
        feature_id(id),
        Operation::Merge {
            faces: Faces::Unread,
        },
    )
}

struct Reconciled {
    carriers: SourceUnitCarriers,
}

impl Reconciled {
    fn dependencies(&self, id: &str) -> &[IrFeatureId] {
        &self
            .carriers
            .features()
            .iter()
            .find(|feature| feature.id.as_str() == id)
            .expect("admitted feature")
            .dependencies
    }
}

fn reconciled(
    scan: &ContainerScan<'_>,
    features: impl IntoIterator<Item = FeatureRecord>,
    prototype_dependencies: &BTreeMap<u32, Vec<u32>>,
) -> Reconciled {
    let mut carriers = SourceUnitCarriers::default();
    for feature in features {
        carriers.admit_feature(feature).expect("feature admission");
    }
    crate::decode::with_service_context(|ctx| {
        super::reconcile_feature_links(
            ctx,
            scan,
            &CadIr::empty(),
            &mut carriers,
            prototype_dependencies,
        )
    })
    .expect("feature link reconciliation");
    Reconciled { carriers }
}

const CHILD: &str = "creo:model:feature#10";
const PARENT: &str = "creo:model:feature#3";

#[test]
fn conflicting_creation_recipe_keeps_independent_parent_evidence() {
    use crate::feature::operations::{
        DepdbPrefix, FeatureOperation, FeatureRecipe, OperationKind, OperationName,
        RecipeResolution,
    };
    use crate::feature::rows::{AffectedIdKind, FeatureAffectedIds, FeatureRow};
    use crate::feature::schema::SchemaClass;

    let mut scan = crate::test_support::empty_container_scan();
    let audit = FeatureOperation {
        feature_id: 10,
        kind: OperationKind::Extrude,
        name: OperationName::Derived,
        recipe: RecipeResolution::Resolved(FeatureRecipe::ProtrudeExtrude),
        display_state_conflict: false,
        depdb: Some(DepdbPrefix {
            schema: SchemaClass::Protrusion,
            parent: 3,
        }),
        offset: 0,
    };
    scan.features.operations.push(audit.clone());
    scan.features.rows.push(FeatureRow {
        feature_id: 10,
        root_schema_class: Some(SchemaClass::Cut),
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("row header"),
        body_offset: 0,
        offset: 0,
    });
    let dependencies = |scan: &ContainerScan<'_>, prototypes: &BTreeMap<u32, Vec<u32>>| {
        reconciled(scan, [merge(PARENT), merge(CHILD)], prototypes)
            .dependencies(CHILD)
            .to_vec()
    };
    assert!(dependencies(&scan, &BTreeMap::new()).is_empty());
    scan.features.affected_ids.push(FeatureAffectedIds {
        feature_id: 10,
        kind: AffectedIdKind::Parents,
        ids: vec![3],
        offset: 0,
    });
    let expected = vec![feature_id(PARENT)];
    assert_eq!(dependencies(&scan, &BTreeMap::new()), expected);
    scan.features.affected_ids.clear();
    assert_eq!(
        dependencies(&scan, &BTreeMap::from([(10, vec![3])])),
        expected
    );
    assert_eq!(scan.features.operations[0], audit);
}

#[test]
fn surface_prototype_dependencies_point_from_consumers_to_unique_producers() {
    let mut dependencies = BTreeMap::new();
    add_surface_prototype_feature_dependencies(&mut dependencies, 40, &[0, 40, 286, 286, 1111]);
    add_surface_prototype_feature_dependencies(&mut dependencies, 41, &[286]);

    assert_eq!(
        dependencies,
        BTreeMap::from([(286, vec![40, 41]), (1111, vec![40])])
    );
}

#[test]
fn dependency_reconciliation_preserves_typed_history_edges() {
    let owner = IrFeatureId::mint("creo:model:feature#40".to_string()).expect("identity grammar");
    let sketch =
        IrFeatureId::mint("creo:model:sketch_feature#917".to_string()).expect("identity grammar");
    let parent = IrFeatureId::mint("creo:model:feature#3".to_string()).expect("identity grammar");
    let missing =
        IrFeatureId::mint("creo:model:feature#999".to_string()).expect("identity grammar");
    let emitted = [owner.clone(), sketch.clone(), parent.clone()]
        .into_iter()
        .collect();

    assert_eq!(
        reconciled_dependencies(
            &owner,
            &[sketch.clone(), missing],
            [parent.clone(), sketch.clone(), owner.clone()],
            &emitted
        )
        .expect("reconciled dependencies"),
        vec![sketch, parent]
    );
}

#[test]
fn generated_face_dependencies_follow_the_producer_feature() {
    let producer = feature_id("creo:model:feature#97");
    let thicken = Operation::Thicken(Thicken {
        faces: Operand::generated(
            vec![(producer.clone(), 98)],
            "creo:allfeatur:thicken#9".to_string(),
        ),
        offset: None,
    });
    assert_eq!(thicken.producers(), vec![&producer]);
}

fn regeneration_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .operations
        .push(crate::feature::operations::FeatureOperation {
            feature_id: 10,
            kind: crate::feature::operations::OperationKind::Stored("Sweep".to_string()),
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::Resolved(
                crate::feature::operations::FeatureRecipe::ProtrudeExtrude,
            ),
            display_state_conflict: false,
            depdb: Some(crate::feature::operations::DepdbPrefix {
                schema: crate::feature::schema::SchemaClass::Protrusion,
                parent: 3,
            }),
            offset: 100,
        });
    scan
}

#[test]
fn regeneration_fixture_preserves_parent_relation() {
    let reconciled = reconciled(
        &regeneration_scan(),
        [merge(PARENT), merge(CHILD)],
        &BTreeMap::new(),
    );
    assert_eq!(reconciled.dependencies(CHILD), [feature_id(PARENT)]);
    let child = reconciled
        .carriers
        .features()
        .iter()
        .find(|feature| feature.id.as_str() == CHILD)
        .unwrap();
    assert_eq!(child.recipe_parent.as_ref(), Some(&feature_id(PARENT)));
}

#[test]
fn recipe_parent_stored_after_its_child_is_a_dependency() {
    let reconciled = reconciled(
        &regeneration_scan(),
        [merge(CHILD), merge(PARENT)],
        &BTreeMap::new(),
    );
    assert_eq!(reconciled.dependencies(CHILD), [feature_id(PARENT)]);
    let child = reconciled
        .carriers
        .features()
        .iter()
        .find(|feature| feature.id.as_str() == CHILD)
        .unwrap();
    assert_eq!(child.recipe_parent.as_ref(), Some(&feature_id(PARENT)));
}

#[test]
fn reconciled_native_dependency_preserves_emitted_parent() {
    let scan = crate::test_support::empty_container_scan();
    let reconciled = reconciled(
        &scan,
        [merge(PARENT), merge(CHILD)],
        &BTreeMap::from([(10, vec![3])]),
    );
    assert_eq!(reconciled.dependencies(CHILD), [feature_id(PARENT)]);
}

#[test]
fn duplicate_generated_edges_keep_one_dependency() {
    let producer = feature_id("creo:model:feature#97");
    let round = Operation::Round(Round {
        edges: Operand::generated(
            vec![(producer.clone(), 77), (producer.clone(), 78)],
            "creo:allfeatur:fillet#9".to_string(),
        ),
        radius: None,
    });
    assert_eq!(round.producers(), vec![&producer]);
}

#[test]
fn generated_edge_dependencies_follow_the_producer_feature() {
    let producer = feature_id("creo:model:feature#97");
    let edges = Operand::generated(
        vec![(producer.clone(), 77)],
        "creo:allfeatur:fillet#9".to_string(),
    );
    let round = Operation::Round(Round {
        edges: edges.clone(),
        radius: None,
    });
    assert_eq!(round.producers(), vec![&producer]);
    let chamfer = Operation::Chamfer(Chamfer {
        edges,
        distance: None,
        distance_from_dimension: false,
    });
    assert_eq!(chamfer.producers(), vec![&producer]);
}

#[test]
fn recipe_parent_naming_its_own_feature_is_no_dependency() {
    let mut scan = regeneration_scan();
    if let Some(depdb) = scan.features.operations[0].depdb.as_mut() {
        depdb.parent = 10;
    }
    let reconciled = reconciled(&scan, [merge(PARENT), merge(CHILD)], &BTreeMap::new());
    assert_eq!(reconciled.dependencies(CHILD), []);
}
