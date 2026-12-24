// SPDX-License-Identifier: Apache-2.0
//! Feature edge selection and generated result-edge identity.

use super::axes::model_feature_ids;
use super::dependencies::{
    agreed_feature_replay_edge_ids, agreed_feature_replay_geometry_ids, has_feature_affected_ids,
};
use super::outputs::CommaList;
use crate::container::ContainerScan;
use crate::decode::operation::Edges;
use crate::feature::rows::agreed_feature_affected_ids;
use cadmpeg_core::decode::unique_index;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::EdgeId;
use std::collections::{BTreeMap, BTreeSet};

fn edge_selection_native(namespace: &'static str, feature_id: u32, ids: &[u32]) -> String {
    format!("{namespace}#{feature_id}:{}", CommaList(ids))
}

pub(in super::super) fn feature_edge_selection(
    scan: &ContainerScan,
    ir: &CadIr,
    feature_id: u32,
) -> Result<Option<Edges>, CodecError> {
    let (ids, native) = if let Some(ids) = agreed_feature_affected_ids(
        &scan.features.affected_ids,
        feature_id,
        crate::feature::rows::AffectedIdKind::Edges,
    ) {
        if ids.is_empty() {
            let native = edge_selection_native("creo:allfeatur:edgs_affected", feature_id, ids);
            return Ok(Some(Edges::Current {
                entities: Vec::new(),
                native,
            }));
        }
        let native = edge_selection_native("creo:allfeatur:edgs_affected", feature_id, ids);
        (ids, native)
    } else {
        if has_feature_affected_ids(
            &scan.features.affected_ids,
            feature_id,
            crate::feature::rows::AffectedIdKind::Edges,
        ) {
            return Ok(None);
        }
        if let Some(ids) =
            agreed_feature_replay_edge_ids(&scan.features.replay_affected_ids, feature_id)
        {
            if ids.is_empty() {
                let native =
                    edge_selection_native("creo:allfeatur:replay_edgs_affected", feature_id, ids);
                return Ok(Some(Edges::Current {
                    entities: Vec::new(),
                    native,
                }));
            }
            let native =
                edge_selection_native("creo:allfeatur:replay_edgs_affected", feature_id, ids);
            (ids, native)
        } else {
            let Some(round) = scan
                .features
                .legacy_rounds
                .iter()
                .find(|round| round.feature_id == feature_id)
            else {
                return Ok(None);
            };
            let Some(ids) = round.edge_ids.as_deref() else {
                return Ok(None);
            };
            let native = edge_selection_native("creo:legacy_ascii:feature_edges", feature_id, ids);
            (ids, native)
        }
    };
    let mut edges = Vec::new();
    let mut seen = BTreeSet::new();
    let mut unique = true;
    for id in ids {
        let text = format!("creo:visibgeom:edge#{id}");
        let edge = EdgeId::mint(text)
            .map_err(|_| CodecError::Malformed("constructed Creo edge ID is invalid".into()))?;
        edges.push(edge);
        if seen.contains(id) {
            unique = false;
        } else {
            seen.insert(*id);
        }
    }
    let present = edges
        .iter()
        .filter(|edge| {
            ir.geometry
                .edges
                .iter()
                .any(|candidate| candidate.id == **edge)
        })
        .count();
    if unique && present == edges.len() {
        return Ok(Some(Edges::Current {
            entities: edges,
            native,
        }));
    }
    // A roster that mixes edges of the transferred body with edges absent
    // from it, or that has no edge in it, names each member by the unique
    // curve row that generates it, whether the edge survives or not.
    Ok(Some(
        match generated_entity_refs(
            ids,
            &scan.curves.topology_rows,
            &model_feature_ids(scan)?,
            &feature_result_edge_ids_by_feature(&scan.curves.topology_rows),
        )? {
            Some(edges) => Edges::generated(edges, native),
            None if unique && present > 0 => match NonBlankString::new(native.clone()) {
                Some(native) => Edges::Partial {
                    ids: ids.to_vec(),
                    native,
                },
                None => Edges::Native(native),
            },
            None => Edges::Native(native),
        },
    ))
}

/// Resolve a feature's affected surfaces as faces in their producers' results.
pub(in super::super) fn feature_face_selection(
    scan: &ContainerScan,
    feature_id: u32,
) -> Result<crate::decode::operation::Faces, CodecError> {
    use super::knit::feature_result_surface_ids_by_feature;
    use crate::decode::operation::Faces;
    let Some(ids) = agreed_feature_geometry_ids(
        &scan.features.affected_ids,
        &scan.features.replay_affected_ids,
        feature_id,
    ) else {
        return Ok(Faces::Unread);
    };
    let native = edge_selection_native("creo:allfeatur:geoms_affected", feature_id, ids);
    if !ids.is_empty() && ids.iter().all(|id| is_input_surface(scan, feature_id, *id)) {
        if let Some(faces) = generated_entity_refs(
            ids,
            &scan.surfaces.rows,
            &model_feature_ids(scan)?,
            &feature_result_surface_ids_by_feature(
                &scan.features.entity_tables,
                &scan.surfaces.rows,
            ),
        )? {
            return Ok(Faces::generated(faces, native));
        }
    }
    Ok(faces_by_id(scan, feature_id, ids, native))
}

/// Whether a feature other than `feature_id` generates the one surface `id`.
fn is_input_surface(scan: &ContainerScan, feature_id: u32, id: u32) -> bool {
    crate::surface::unique_surface_row(&scan.surfaces.rows, id)
        .is_some_and(|row| row.feature_id != feature_id)
}

/// The faces `ids` that feature `feature_id` takes, by geometry id where the
/// file holds one of their surfaces, and otherwise the record alone.
pub(super) fn faces_by_id(
    scan: &ContainerScan,
    feature_id: u32,
    ids: &[u32],
    native: String,
) -> crate::decode::operation::Faces {
    use crate::decode::operation::Faces;
    let distinct = ids.iter().collect::<BTreeSet<_>>().len() == ids.len();
    if distinct && ids.iter().any(|id| is_input_surface(scan, feature_id, *id)) {
        if let Some(native) = NonBlankString::new(native.clone()) {
            return Faces::Partial {
                ids: ids.to_vec(),
                native,
            };
        }
    }
    Faces::Native(native)
}

/// A topology row that names one generated entity and its producing feature.
pub(in super::super) trait GeneratedRow {
    fn entity_and_feature(&self) -> (u32, u32);
}

impl GeneratedRow for crate::surface::SurfaceRow {
    fn entity_and_feature(&self) -> (u32, u32) {
        (self.id, self.feature_id)
    }
}

impl GeneratedRow for crate::curve::CurveTopologyRow {
    fn entity_and_feature(&self) -> (u32, u32) {
        (self.id, self.feature_id)
    }
}

/// Names each id by the one row that states it and the feature whose result
/// shows it. `None` where an id repeats or one of them has no such name.
pub(in super::super) fn generated_entity_refs<R: GeneratedRow>(
    ids: &[u32],
    rows: &[R],
    available_features: &BTreeSet<IrFeatureId>,
    result_ids: &BTreeMap<u32, Vec<u32>>,
) -> Result<Option<Vec<(IrFeatureId, u32)>>, CodecError> {
    let mut wanted = BTreeSet::new();
    for &id in ids {
        if !wanted.insert(id) {
            return Ok(None);
        }
    }
    let producers = unique_index(
        rows.iter()
            .map(GeneratedRow::entity_and_feature)
            .filter(|(id, _)| wanted.contains(id)),
    );
    let mut generated = Vec::new();
    for &id in ids {
        let Some(&Some(feature_id)) = producers.get(&id) else {
            return Ok(None);
        };
        let feature = IrFeatureId::mint(format!("creo:model:feature#{feature_id}"))
            .map_err(|_| CodecError::Malformed("constructed Creo feature ID is invalid".into()))?;
        if !available_features.contains(&feature)
            || !result_ids
                .get(&feature_id)
                .is_some_and(|ids| ids.contains(&id))
        {
            return Ok(None);
        }
        generated.push((feature, id));
    }
    Ok(Some(generated))
}

/// Group source-ordered feature rosters after one global uniqueness count.
/// A duplicate curve identifier invalidates every roster that contains it.
pub(super) fn feature_result_edge_ids_by_feature(
    rows: &[crate::curve::CurveTopologyRow],
) -> BTreeMap<u32, Vec<u32>> {
    let mut feature_ids = BTreeSet::new();
    let mut counts = BTreeMap::<u32, usize>::new();
    for row in rows {
        feature_ids.insert(row.feature_id);
        *counts.entry(row.id).or_default() += 1;
    }
    // A duplicate in the global namespace invalidates its owner's whole roster.
    for row in rows {
        if counts.get(&row.id) != Some(&1) {
            feature_ids.remove(&row.feature_id);
        }
    }
    let mut by_feature = BTreeMap::<u32, Vec<u32>>::new();
    for row in rows
        .iter()
        .filter(|row| feature_ids.contains(&row.feature_id))
    {
        let edge_ids = by_feature.entry(row.feature_id).or_default();
        edge_ids.push(row.id);
    }
    by_feature
}

pub(in super::super) fn agreed_feature_geometry_ids<'a>(
    affected_ids: &'a [crate::feature::rows::FeatureAffectedIds],
    replay_affected_ids: &'a [crate::feature::rows::FeatureReplayAffectedIds],
    feature_id: u32,
) -> Option<&'a [u32]> {
    let named = agreed_feature_affected_ids(
        affected_ids,
        feature_id,
        crate::feature::rows::AffectedIdKind::Geometry,
    );
    if named.is_some() {
        return named;
    }
    if has_feature_affected_ids(
        affected_ids,
        feature_id,
        crate::feature::rows::AffectedIdKind::Geometry,
    ) {
        return None;
    }
    agreed_feature_replay_geometry_ids(replay_affected_ids, feature_id)
}

#[cfg(test)]
mod tests {
    use super::feature_result_edge_ids_by_feature;
    use std::collections::BTreeMap;

    fn one_edge() -> Vec<crate::curve::CurveTopologyRow> {
        vec![crate::curve::CurveTopologyRow {
            id: 77,
            type_byte: 8,
            feature_id: 97,
            directions: [1, 0xf6],
            faces: [
                std::num::NonZeroU32::new(98),
                std::num::NonZeroU32::new(145),
            ],
            next_edges: [77, 77],
            offset: 0,
        }]
    }

    #[test]
    fn feature_result_edge_roster_keeps_order() {
        let rows = one_edge();
        assert_eq!(
            feature_result_edge_ids_by_feature(&rows).remove(&97),
            Some(vec![77])
        );
        assert_eq!(
            feature_result_edge_ids_by_feature(&rows).get(&97),
            Some(&vec![77])
        );
    }
    #[test]
    fn result_edge_rosters_count_global_identifiers_once() {
        let row = one_edge().remove(0);
        let rows = (0..100)
            .map(|id| crate::curve::CurveTopologyRow {
                id,
                feature_id: id,
                ..row.clone()
            })
            .collect::<Vec<_>>();
        let rosters = feature_result_edge_ids_by_feature(&rows);
        assert_eq!(rosters.len(), 100);
        for id in 0..100 {
            assert_eq!(rosters.get(&id), Some(&vec![id]));
        }
    }

    #[test]
    fn duplicate_global_curve_ids_invalidate_whole_owner_rosters() {
        let row = one_edge().remove(0);
        let rows =
            [(4, 17), (3, 17), (5, 18), (4, 19), (8, 20), (7, 20)].map(|(id, feature_id)| {
                crate::curve::CurveTopologyRow {
                    id,
                    feature_id,
                    ..row.clone()
                }
            });
        let rosters = feature_result_edge_ids_by_feature(&rows);
        assert_eq!(rosters, BTreeMap::from([(18, vec![5]), (20, vec![8, 7])]));
    }
}
