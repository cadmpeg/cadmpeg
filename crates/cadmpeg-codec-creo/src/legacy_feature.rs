// SPDX-License-Identifier: Apache-2.0
//! Feature-owned joins from the legacy ASCII persistence graph.

use crate::legacy::value_index;
use cadmpeg_core::decode::unique_btree_index;
use std::collections::BTreeSet;

use crate::curve::CurveTopologyRow;
use crate::feature::dimensions::{round_radius, ModelDimension, RoundDimensionRadius};
use crate::legacy::{self, ObjectTree, Persistence};

const ROUND_SCHEMA_CLASS: i32 = 913;
const DIMENSION_TYPE: i32 = 8;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LegacyRoundFeature {
    pub(crate) feature_id: u32,
    pub(crate) radius: RoundDimensionRadius,
    pub(crate) edge_ids: Option<Vec<u32>>,
    pub(crate) offset: usize,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct LegacyFeatureScan {
    pub(crate) rounds: Vec<LegacyRoundFeature>,
    /// Feature identities that more than one round states.
    pub(crate) repeated_ids: Vec<u32>,
    /// Object offsets that more than one legacy record shares.
    pub(crate) shared_offsets: Vec<usize>,
}

type IntegerIndex<'a> = legacy::ValueIndex<'a, legacy::IntegerCode>;
type RealIndex<'a> = legacy::ValueIndex<'a, legacy::RealCode>;

struct Index<'a> {
    objects: ObjectTree<'a>,
    integers: IntegerIndex<'a>,
    reals: RealIndex<'a>,
}

impl<'a> Index<'a> {
    fn build(persistence: &'a Persistence) -> Self {
        let objects = ObjectTree::new(persistence.objects.iter().filter(|object| {
            matches!(
                object.name.as_str(),
                "Sld_Features"
                    | "Sld_FullData"
                    | "dim_array"
                    | "first_feat_ptr"
                    | "next_feat_ptr"
                    | "feat_type_ptr"
                    | "dim_dat_ptr"
            )
        }));
        let integers = value_index(persistence.integer_values.rows.iter().filter(|record| {
            matches!(record.name.as_str(), "id" | "type" | "dim_type" | "feat_id")
        }));
        let reals = value_index(
            persistence
                .real_values
                .rows
                .iter()
                .filter(|record| record.name == "value"),
        );
        Self {
            objects,
            integers,
            reals,
        }
    }

    fn unique_integer_scalar(&self, parent: usize, name: &str) -> Option<i32> {
        let record = self.integers.get(&(parent, name)).copied().flatten()?;
        record.payload.scalar().copied()
    }

    fn unique_real_scalar(&self, parent: usize, name: &str) -> Option<f64> {
        let record = self.reals.get(&(parent, name)).copied().flatten()?;
        record.payload.scalar().map(|value| value.value())
    }
}

pub(crate) fn scan(
    persistence: &Persistence,
    topology_rows: &[CurveTopologyRow],
) -> LegacyFeatureScan {
    if !persistence
        .objects
        .iter()
        .any(|object| object.name == "Sld_Features" && object.parent.is_none())
    {
        return LegacyFeatureScan::default();
    }
    let index = Index::build(persistence);
    let mut shared_offsets: Vec<usize> = index.objects.shared_offsets().collect();
    shared_offsets.sort_unstable();
    let Some(features_root) = index.objects.child(None, "Sld_Features") else {
        return LegacyFeatureScan {
            shared_offsets,
            ..LegacyFeatureScan::default()
        };
    };
    let dimensions = full_data_dimensions(&index);
    let feature_nodes = index
        .objects
        .children(Some(features_root.offset), "first_feat_ptr")
        .iter()
        .chain(
            index
                .objects
                .children(Some(features_root.offset), "next_feat_ptr"),
        );
    let rounds = feature_nodes.filter_map(|feature| {
        let feature_id = index
            .unique_integer_scalar(feature.offset, "id")
            .and_then(|value| u32::try_from(value).ok())?;
        let feature_type_object = index.objects.child(Some(feature.offset), "feat_type_ptr")?;
        let schema_class = index.unique_integer_scalar(feature_type_object.offset, "type")?;
        if schema_class != ROUND_SCHEMA_CLASS {
            return None;
        }
        let round = LegacyRoundFeature {
            feature_id,
            radius: round_radius(&dimensions, feature_id),
            edge_ids: unique_feature_edge_ids(topology_rows, feature_id),
            offset: feature.offset,
        };
        Some((feature_id, round))
    });
    let mut scan = LegacyFeatureScan {
        shared_offsets,
        ..LegacyFeatureScan::default()
    };
    for (feature_id, round) in unique_btree_index(rounds) {
        match round {
            Some(round) => scan.rounds.push(round),
            None => scan.repeated_ids.push(feature_id),
        }
    }
    scan
}

fn full_data_dimensions(index: &Index<'_>) -> Vec<ModelDimension> {
    let Some(rows) = (|| {
        let root = index.objects.child(None, "Sld_FullData")?;
        let array = index
            .objects
            .sole_complete_child(Some(root.offset), "dim_array")?;
        index.objects.elements(array)
    })() else {
        return Vec::new();
    };
    rows.iter()
        .filter(|row| index.unique_integer_scalar(row.offset, "type") == Some(DIMENSION_TYPE))
        .filter_map(|row| {
            let dim_type = index
                .unique_integer_scalar(row.offset, "dim_type")
                .and_then(|value| u32::try_from(value).ok())?;
            let feature_id = index
                .unique_integer_scalar(row.offset, "feat_id")
                .and_then(|value| u32::try_from(value).ok());
            let value = index
                .objects
                .child(Some(row.offset), "dim_dat_ptr")
                .and_then(|data| index.unique_real_scalar(data.offset, "value"));
            Some(ModelDimension {
                offset: row.offset,
                dim_type,
                feature_id,
                value,
            })
        })
        .collect()
}

fn unique_feature_edge_ids(rows: &[CurveTopologyRow], feature_id: u32) -> Option<Vec<u32>> {
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows.iter().filter(|row| row.feature_id == feature_id) {
        if seen.contains(&row.id) {
            return None;
        }
        seen.insert(row.id);
        ids.push(row.id);
    }
    (!ids.is_empty()).then_some(ids)
}

#[cfg(test)]
mod tests {
    use super::{scan, RoundDimensionRadius};
    use crate::curve::CurveTopologyRow;
    use crate::legacy::{ObjectPayload, Persistence};
    use crate::test_support::{integer_record, object, real_record};

    fn persistence(radii: &[f64]) -> Persistence {
        let mut objects = vec![
            object("features", "Sld_Features", None, ObjectPayload::Arrow),
            object(
                "feature",
                "first_feat_ptr",
                Some("features"),
                ObjectPayload::Arrow,
            ),
            object(
                "feature_type",
                "feat_type_ptr",
                Some("feature"),
                ObjectPayload::Arrow,
            ),
            object("full_data", "Sld_FullData", None, ObjectPayload::Arrow),
        ];
        let mut integer_values = vec![
            integer_record("feature", "id", 139, 1),
            integer_record("feature_type", "type", 913, 2),
        ];
        let mut real_values = Vec::new();
        let elements = radii
            .iter()
            .enumerate()
            .map(|(index, radius)| {
                let element = format!("dimension_{index}");
                let data = format!("dimension_data_{index}");
                objects.extend([
                    object(
                        &element,
                        "dim_array",
                        Some("dimension_array"),
                        ObjectPayload::Arrow,
                    ),
                    object(&data, "dim_dat_ptr", Some(&element), ObjectPayload::Arrow),
                ]);
                integer_values.extend([
                    integer_record(&element, "type", 8, 10 + index),
                    integer_record(&element, "dim_type", 3, 20 + index),
                    integer_record(&element, "feat_id", 139, 30 + index),
                ]);
                real_values.push(real_record(&data, "value", *radius, 40 + index));
                element
            })
            .collect::<Vec<_>>();
        objects.push(object(
            "dimension_array",
            "dim_array",
            Some("full_data"),
            ObjectPayload::Array {
                dimensions: vec![u32::try_from(elements.len()).expect("test extent")],
                elements,
            },
        ));
        Persistence {
            real_values: crate::legacy::TypedValues {
                rows: real_values,
                unresolved: Vec::new(),
            },
            integer_values: crate::legacy::TypedValues {
                rows: integer_values,
                unresolved: Vec::new(),
            },
            objects,
            ..Persistence::default()
        }
    }

    fn topology(id: u32) -> CurveTopologyRow {
        CurveTopologyRow {
            next_edges: [0, 0],
            offset: usize::try_from(id).expect("fixture index fits usize"),
            ..crate::test_support::curve_topology_row(id, 139, [0, 0])
        }
    }

    #[test]
    fn joins_constant_round_radius_and_owned_edges() {
        let result = scan(&persistence(&[2.0, 2.0]), &[topology(7), topology(8)]);
        assert_eq!(result.rounds.len(), 1);
        assert_eq!(result.rounds[0].feature_id, 139);
        assert_eq!(
            result.rounds[0].radius,
            RoundDimensionRadius::Constant(
                cadmpeg_ir::scalar::PositiveReal::new(2.0).expect("positive radius")
            )
        );
        assert_eq!(result.rounds[0].edge_ids, Some(vec![7, 8]));
    }

    #[test]
    fn two_rounds_with_one_identity_are_named() {
        let mut persistence = persistence(&[2.0]);
        persistence.objects.extend([
            object(
                "second",
                "next_feat_ptr",
                Some("features"),
                ObjectPayload::Arrow,
            ),
            object(
                "second_type",
                "feat_type_ptr",
                Some("second"),
                ObjectPayload::Arrow,
            ),
        ]);
        persistence.integer_values.rows.extend([
            integer_record("second", "id", 139, 50),
            integer_record("second_type", "type", 913, 51),
        ]);
        let result = scan(&persistence, &[]);
        assert!(result.rounds.is_empty());
        assert_eq!(result.repeated_ids, [139]);
    }

    #[test]
    fn withholds_duplicate_owned_edge_identity() {
        let result = scan(&persistence(&[2.0]), &[topology(7), topology(7)]);
        assert_eq!(result.rounds[0].edge_ids, None);
    }

    #[test]
    fn reads_round_outside_shared_object_offset() {
        let mut persistence = persistence(&[2.0]);
        let mut first = object("overlap_a", "other_a", None, ObjectPayload::Arrow);
        first.offset = 9_999;
        let mut second = object("overlap_b", "other_b", None, ObjectPayload::Arrow);
        second.offset = 9_999;
        persistence.objects.extend([first, second]);
        let result = scan(&persistence, &[topology(7)]);
        assert_eq!(result.rounds.len(), 1);
        assert_eq!(result.rounds[0].feature_id, 139);
    }

    #[test]
    fn ignores_incomplete_second_dim_array() {
        let mut persistence = persistence(&[2.0]);
        let mut incomplete = object(
            "dim_array_bad",
            "dim_array",
            Some("full_data"),
            ObjectPayload::Array {
                dimensions: vec![2],
                elements: Vec::new(),
            },
        );
        incomplete.offset = 8_888;
        persistence.objects.push(incomplete);
        let result = scan(&persistence, &[]);
        assert_eq!(result.rounds.len(), 1);
        assert_eq!(
            result.rounds[0].radius,
            RoundDimensionRadius::Constant(
                cadmpeg_ir::scalar::PositiveReal::new(2.0).expect("positive radius")
            )
        );
    }
}
