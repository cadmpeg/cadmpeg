// SPDX-License-Identifier: Apache-2.0
//! Shell removed face and wall direction from linked source and offset surfaces.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::scalar::PositiveLength;

use super::axes::model_feature_ids;
use super::knit::{
    feature_result_surface_ids, feature_result_surface_ids_by_feature, generated_surface_face_refs,
    thicken_plane_offset,
};
use super::selections::feature_face_selection;
use crate::container::ContainerScan;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::operation::{Faces, ThickenSide};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::decode::uniqueness::exactly_one;

const EPS_SHELL_DIMENSION_AGREEMENT: f64 = 1.0e-9;

fn oriented_plane(ir: &CadIr, carriers: &SourceUnitCarriers, id: u32) -> Option<PlaneEquation> {
    let surface = exactly_one(ir.geometry.surfaces.iter().filter(|surface| {
        crate::identity::matches_numbered_identity(
            surface.id.as_str(),
            "creo:visibgeom:surface#",
            id,
        )
    }))?;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
        carriers.surface_geometry(surface)
    else {
        return None;
    };
    let origin = plane.origin().get();
    let normal = plane.frame().axis().as_raw();
    Some(PlaneEquation {
        origin: [origin.x, origin.y, origin.z],
        normal: [normal.x, normal.y, normal.z],
    })
}

/// The faces a shell removes: the affected-geometry roster where the feature
/// stores one, else the face its entity table references without an offset. The
/// flag tells the second source from the first.
pub(super) fn removed_faces(
    scan: &ContainerScan,
    feature_id: u32,
) -> Result<(Faces, bool), CodecError> {
    let has_roster = scan.features.affected_ids.iter().any(|record| {
        record.feature_id == feature_id
            && record.kind == crate::feature::rows::AffectedIdKind::Geometry
    }) || scan
        .features
        .replay_affected_ids
        .iter()
        .any(|record| record.feature_id == feature_id);
    if has_roster {
        return Ok((feature_face_selection(scan, feature_id)?, false));
    }
    let Some(id) = referenced_removed_face(scan, feature_id) else {
        return Ok((Faces::Unread, false));
    };
    let faces = generated_surface_face_refs(
        &[id],
        &scan.surfaces.rows,
        &feature_result_surface_ids_by_feature(&scan.features.entity_tables, &scan.surfaces.rows),
        &model_feature_ids(scan)?,
    )?;
    Ok(faces.map_or((Faces::Unread, false), |faces| {
        let native = format!("creo:allfeatur:shell_face_reference#{feature_id}:{id}");
        (Faces::generated(faces, native), true)
    }))
}

/// The preceding surface of the only related-form class-214 entry, where the
/// table holds a class-210 link and it is the only result surface without one
/// among the producers of the named and the linked surfaces.
fn referenced_removed_face(scan: &ContainerScan, feature_id: u32) -> Option<u32> {
    let entries = || {
        scan.features
            .entity_tables
            .iter()
            .filter(|table| table.feature_id == feature_id)
            .flat_map(|table| table.entries.iter().map(move |entry| (table, entry)))
    };
    let preceding = |id: u32| {
        crate::surface::unique_surface_row(&scan.surfaces.rows, id)
            .filter(|row| row.feature_id != feature_id)
    };
    let mut offset = BTreeSet::new();
    for (_, entry) in entries().filter(|(_, entry)| entry.class_id() == 210) {
        let source_id = entry.related_entity_id()?;
        preceding(source_id)?;
        offset.insert(source_id);
    }
    let removed = exactly_one(entries().filter_map(|(table, entry)| {
        (entry.class_id() == 214 && table.contains_non_surface_entity_id(entry.entity_id))
            .then(|| entry.related_entity_id())
            .flatten()
    }))?;
    if offset.is_empty() || offset.contains(&removed) {
        return None;
    }
    let removed_producer = preceding(removed)?.feature_id;
    let mut producers = BTreeSet::from([removed_producer]);
    for id in &offset {
        producers.insert(preceding(*id)?.feature_id);
    }
    for producer in producers {
        let results = feature_result_surface_ids(
            &scan.features.entity_tables,
            &scan.surfaces.rows,
            producer,
        )?;
        if producer == removed_producer && !results.contains(&removed) {
            return None;
        }
        if results
            .iter()
            .any(|id| *id != removed && !offset.contains(id))
        {
            return None;
        }
    }
    Some(removed)
}

/// Infer the wall side from the offset plane walls, whose source-unit carriers
/// are oriented, and the wall dimension.
pub(super) fn wall_side(
    scan: &ContainerScan,
    feature_id: u32,
    ir: &CadIr,
    carriers: &SourceUnitCarriers,
    thickness: Option<PositiveLength>,
) -> Option<WallSide> {
    let thickness = thickness?;
    let mut planes = BTreeMap::new();
    let mut transitions = Vec::new();
    let mut sources = BTreeSet::new();
    let mut outputs = BTreeSet::new();
    for table in scan
        .features
        .entity_tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
    {
        for entry in table.entries.iter().filter(|entry| entry.class_id() == 210) {
            let source_id = entry.related_entity_id()?;
            let output_id = entry.entity_id;
            let source = crate::surface::unique_surface_row(&scan.surfaces.rows, source_id);
            let output = crate::surface::unique_surface_row(&scan.surfaces.rows, output_id);
            if source.is_none_or(|row| row.feature_id == feature_id)
                || output.is_none_or(|row| row.feature_id != feature_id)
                || !sources.insert(source_id)
                || !outputs.insert(output_id)
            {
                return None;
            }
            for id in [source_id, output_id] {
                planes.extend(oriented_plane(ir, carriers, id).map(|plane| (id, plane)));
            }
            transitions.push((source_id, output_id));
        }
    }
    let (offset, side) = thicken_plane_offset(&transitions, &planes, &scan.surfaces.rows)?;
    if (offset.get() - thickness.get()).abs()
        > EPS_SHELL_DIMENSION_AGREEMENT * thickness.get().max(1.0)
    {
        return None;
    }
    Some(match side {
        ThickenSide::Forward => WallSide::Outside,
        ThickenSide::Reverse => WallSide::Inside,
    })
}

#[cfg(test)]
mod tests;
