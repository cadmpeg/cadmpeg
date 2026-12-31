// SPDX-License-Identifier: Apache-2.0

use crate::container::ContainerScan;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Faces, Operation};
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
        carriers.admit_feature(feature);
    }
    super::reconcile_feature_links(scan, &CadIr::empty(), &mut carriers, prototype_dependencies)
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
fn recipe_parent_naming_its_own_feature_is_no_dependency() {
    let mut scan = regeneration_scan();
    if let Some(depdb) = scan.features.operations[0].depdb.as_mut() {
        depdb.parent = 10;
    }
    let reconciled = reconciled(&scan, [merge(PARENT), merge(CHILD)], &BTreeMap::new());
    assert_eq!(reconciled.dependencies(CHILD), []);
}

#[test]
fn merge_resolves_single_external_producer_with_repeated_rows_or_self_row() {
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};
    use crate::feature::rows::{AffectedIdKind, FeatureAffectedIds};

    let entry = |entity_id, class_id, offset| FeatureEntityTableEntry {
        entity_id,
        payload: entry_payload(class_id, None, None, None),
        prefixed: false,
        offset,
        end_offset: offset + 1,
    };
    let affected = vec![FeatureAffectedIds {
        feature_id: 2,
        kind: AffectedIdKind::Quilts,
        ids: vec![50],
        offset: 100,
    }];
    let duplicate_upstream = vec![
        FeatureEntityTable::new(
            1,
            29,
            vec![entry(50, 200, 10), entry(50, 200, 20)],
            &std::collections::BTreeSet::new(),
            5,
        ),
        FeatureEntityTable::new(
            2,
            100,
            vec![entry(50, 200, 110)],
            &std::collections::BTreeSet::new(),
            105,
        ),
    ];
    assert_eq!(
        super::surface_merge_entity_dependencies(&affected, &[], &duplicate_upstream, 2),
        vec![1]
    );
    let self_and_upstream = vec![
        FeatureEntityTable::new(
            1,
            29,
            vec![entry(50, 200, 10)],
            &std::collections::BTreeSet::new(),
            5,
        ),
        FeatureEntityTable::new(
            2,
            29,
            vec![entry(50, 200, 20)],
            &std::collections::BTreeSet::new(),
            15,
        ),
        FeatureEntityTable::new(
            2,
            100,
            vec![entry(50, 200, 110)],
            &std::collections::BTreeSet::new(),
            105,
        ),
    ];
    assert_eq!(
        super::surface_merge_entity_dependencies(&affected, &[], &self_and_upstream, 2),
        vec![1]
    );
    assert_eq!(
        super::super::knit::knit_class_100_operand_entity_ids(2, &duplicate_upstream),
        Some(vec![50])
    );
}

#[test]
fn a_later_row_for_the_same_entity_is_no_second_producer() {
    use crate::feature::entity::{entry_payload, FeatureEntityTable, FeatureEntityTableEntry};

    let table = |feature_id, table_class_id, offset| {
        FeatureEntityTable::new(
            feature_id,
            table_class_id,
            vec![FeatureEntityTableEntry {
                entity_id: 50,
                payload: entry_payload(200, None, None, None),
                prefixed: false,
                offset,
                end_offset: offset + 1,
            }],
            &std::collections::BTreeSet::new(),
            offset,
        )
    };
    let tables = [table(1, 29, 10), table(2, 100, 20), table(3, 29, 30)];
    assert_eq!(super::feature_entity_dependencies(&tables, 2), [1]);
    let ambiguous = [table(1, 29, 10), table(3, 29, 15), table(2, 100, 20)];
    assert!(super::feature_entity_dependencies(&ambiguous, 2).is_empty());
}
