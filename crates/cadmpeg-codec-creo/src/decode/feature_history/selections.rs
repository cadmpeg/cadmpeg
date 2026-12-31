// SPDX-License-Identifier: Apache-2.0
//! Feature edge selection and generated result-edge identity.

use super::super::producer_index::ProducerIndex;
use super::axes::model_feature_order;
use super::dependencies::{
    agreed_else_replay, agreed_feature_record_ids, has_named_ids, AffectedSource,
};
use super::outputs::CommaList;
use crate::container::ContainerScan;
use crate::decode::operation::Edges;
use crate::feature::rows::AffectedIdKind;
use crate::feature::schema::SchemaClass;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId as IrFeatureId;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::EdgeId;
use std::collections::{BTreeMap, BTreeSet};

fn native_ids(namespace: &'static str, feature_id: u32, ids: &[u32]) -> String {
    format!("{namespace}#{feature_id}:{}", CommaList(ids))
}

pub(in super::super) fn feature_edge_selection(
    scan: &ContainerScan,
    ir: &CadIr,
    feature_id: u32,
    schema_class: Option<SchemaClass>,
) -> Result<Option<Edges>, CodecError> {
    let blend = matches!(
        schema_class,
        Some(SchemaClass::Round | SchemaClass::Chamfer)
    );
    let affected = if blend {
        None
    } else {
        agreed_else_replay(
            &scan.features.affected_ids,
            feature_id,
            AffectedIdKind::Edges,
            || {
                agreed_feature_record_ids(
                    &scan.features.replay_affected_ids,
                    feature_id,
                    |record| record.feature_id,
                    |record| record.edge_ids.as_slice(),
                )
            },
        )
    };
    let (ids, namespace) = if let Some((ids, source)) = affected {
        let namespace = match source {
            AffectedSource::Named => "creo:allfeatur:edgs_affected",
            AffectedSource::Replay => "creo:allfeatur:replay_edgs_affected",
        };
        (ids, namespace)
    } else if !blend
        && has_named_ids(
            &scan.features.affected_ids,
            feature_id,
            AffectedIdKind::Edges,
        )
    {
        return Ok(None);
    } else {
        let Some(ids) = scan
            .features
            .legacy_rounds
            .iter()
            .find(|round| round.feature_id == feature_id)
            .and_then(|round| round.edge_ids.as_deref())
        else {
            return Ok(None);
        };
        (ids, "creo:legacy_ascii:feature_edges")
    };
    let native = native_ids(namespace, feature_id, ids);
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
    let present_edges: BTreeSet<&EdgeId> = ir.geometry.edges.iter().map(|edge| &edge.id).collect();
    let present = edges
        .iter()
        .filter(|edge| present_edges.contains(edge))
        .count();
    if unique && present == edges.len() {
        return Ok(Some(Edges::Current {
            entities: edges,
            native,
        }));
    }
    Ok(Some(
        match generated_entity_refs(
            scan,
            NameKind::Edge,
            feature_id,
            ids,
            &model_feature_order(scan)?,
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

pub(in super::super) fn feature_face_selection(
    scan: &ContainerScan,
    feature_id: u32,
) -> Result<crate::decode::operation::Faces, CodecError> {
    use super::knit::feature_result_surface_ids_by_feature;
    use crate::decode::operation::Faces;
    let Some((ids, source)) = affected_geometry(
        &scan.features.affected_ids,
        &scan.features.replay_affected_ids,
        feature_id,
    ) else {
        return Ok(Faces::Unread);
    };
    let namespace = match source {
        AffectedSource::Named => "creo:allfeatur:geoms_affected",
        AffectedSource::Replay => "creo:allfeatur:replay_geoms_affected",
    };
    let native = native_ids(namespace, feature_id, ids);
    if !ids.is_empty() && ids.iter().all(|id| is_input_surface(scan, feature_id, *id)) {
        if let Some(faces) = generated_entity_refs(
            scan,
            NameKind::Surface,
            feature_id,
            ids,
            &model_feature_order(scan)?,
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

fn is_input_surface(scan: &ContainerScan, feature_id: u32, id: u32) -> bool {
    crate::surface::unique_surface_row(&scan.surfaces.rows, id)
        .is_some_and(|row| row.feature_id != feature_id)
}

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

pub(in super::super) fn generated_entity_refs(
    scan: &ContainerScan,
    kind: NameKind,
    holder_feature_id: u32,
    ids: &[u32],
    feature_order: &BTreeMap<IrFeatureId, usize>,
    result_ids: &BTreeMap<u32, Vec<u32>>,
) -> Result<Option<Vec<(IrFeatureId, u32)>>, CodecError> {
    let mut wanted = BTreeSet::new();
    for &id in ids {
        if !wanted.insert(id) {
            return Ok(None);
        }
    }
    let holder = IrFeatureId::mint(format!("creo:model:feature#{holder_feature_id}"))
        .map_err(|_| CodecError::Malformed("constructed Creo feature ID is invalid".into()))?;
    let holder_position = feature_order.get(&holder).copied();
    let producers = ProducerIndex::among(scan, |id| wanted.contains(&id));
    let mut generated = Vec::new();
    for &id in ids {
        let Some(feature_id) = producers.producer(kind, id) else {
            return Ok(None);
        };
        let feature = IrFeatureId::mint(format!("creo:model:feature#{feature_id}"))
            .map_err(|_| CodecError::Malformed("constructed Creo feature ID is invalid".into()))?;
        if feature_order
            .get(&feature)
            .is_none_or(|&position| holder_position.is_some_and(|holder| position >= holder))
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

pub(super) fn feature_result_edge_ids_by_feature(
    rows: &[crate::curve::CurveTopologyRow],
) -> BTreeMap<u32, Vec<u32>> {
    let unique = cadmpeg_core::decode::unique_keys(rows.iter().map(|row| row.id));
    let mut by_feature = BTreeMap::<u32, Vec<u32>>::new();
    for row in rows {
        if unique.contains(&row.id) {
            by_feature.entry(row.feature_id).or_default().push(row.id);
        }
    }
    by_feature
}

pub(in super::super) fn affected_geometry<'a>(
    affected_ids: &'a [crate::feature::rows::FeatureAffectedIds],
    replay_affected_ids: &'a [crate::feature::rows::FeatureReplayAffectedIds],
    feature_id: u32,
) -> Option<(&'a [u32], AffectedSource)> {
    agreed_else_replay(affected_ids, feature_id, AffectedIdKind::Geometry, || {
        agreed_feature_record_ids(
            replay_affected_ids,
            feature_id,
            |record| record.feature_id,
            |record| record.geometry_ids.as_slice(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{
        feature_result_edge_ids_by_feature, generated_entity_refs, BTreeMap, IrFeatureId, NameKind,
    };
    use crate::test_support::curve_topology_row;

    #[test]
    fn only_rounds_and_chamfers_withhold_affected_rosters_as_input_edges() {
        use crate::feature::rows::{AffectedIdKind, FeatureAffectedIds};
        use crate::feature::schema::SchemaClass;
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.affected_ids.push(FeatureAffectedIds {
            feature_id: 7,
            kind: AffectedIdKind::Edges,
            ids: vec![12],
            offset: 0,
        });
        let ir = cadmpeg_ir::document::CadIr::empty();
        for class in [SchemaClass::Round, SchemaClass::Chamfer] {
            assert_eq!(
                super::feature_edge_selection(&scan, &ir, 7, Some(class)).expect("selection"),
                None
            );
        }
        assert!(matches!(
            super::feature_edge_selection(&scan, &ir, 7, Some(SchemaClass::Draft))
                .expect("selection"),
            Some(crate::decode::operation::Edges::Native(_))
        ));
    }

    #[test]
    fn duplicate_edge_id_poisons_only_that_edge_not_whole_feature() {
        let rows = [
            curve_topology_row(100, 1, [0, 0]),
            curve_topology_row(200, 1, [0, 0]),
            curve_topology_row(200, 2, [0, 0]),
        ];
        let by_feature = feature_result_edge_ids_by_feature(&rows);
        assert_eq!(by_feature.get(&1), Some(&vec![100]));
        assert_eq!(by_feature.get(&2), None);
    }

    #[test]
    fn only_a_feature_before_the_holder_generated_what_the_holder_selects() {
        let scan = crate::test_support::one_surface_feature_scan(
            10,
            crate::feature::schema::SchemaClass::Surface,
            crate::surface::SurfaceKind::Plane,
        );
        let id = |feature: u32| {
            IrFeatureId::mint(format!("creo:model:feature#{feature}")).expect("feature id")
        };
        let results = BTreeMap::from([(10, vec![7])]);
        for (order, found) in [
            (vec![10, 20], true),
            (vec![20, 10], false),
            (vec![10], true),
            (vec![20], false),
        ] {
            let order = order.into_iter().map(id).zip(0..).collect();
            let faces = generated_entity_refs(&scan, NameKind::Surface, 20, &[7], &order, &results)
                .expect("references");
            assert_eq!(faces, found.then(|| vec![(id(10), 7)]), "{order:?}");
        }
    }
}
