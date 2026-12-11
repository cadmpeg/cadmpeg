// SPDX-License-Identifier: Apache-2.0
//! Shell wall direction from linked source and offset surfaces.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::options::WallSide;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::scalar::PositiveLength;

use super::knit::thicken_plane_offset;
use crate::container::ContainerScan;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::operation::ThickenSide;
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

/// Infer the wall side from oriented source-unit carriers and the wall dimension.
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
            if !source.is_some_and(|row| row.feature_id != feature_id)
                || !output.is_some_and(|row| row.feature_id == feature_id)
                || !sources.insert(source_id)
                || !outputs.insert(output_id)
            {
                return None;
            }
            planes.insert(source_id, oriented_plane(ir, carriers, source_id)?);
            planes.insert(output_id, oriented_plane(ir, carriers, output_id)?);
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
