// SPDX-License-Identifier: Apache-2.0
//! Decode-report assembly from coverage counters and container census.

use crate::container::SectionRole;
use std::collections::BTreeSet;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

use crate::container::{self, ContainerScan};
use crate::loss::CreoLossCode;

use super::super::section::{Section, SectionGeometry};
use super::super::surfaces::brep::BrepTransferDiagnostics;
use super::report_coverage::push_coverage_drop_losses;
use super::report_losses::{
    push_brep_transfer_note, push_carrier_transfer_notes, push_legacy_value_losses,
    push_report_loss, push_structural_layer_notes, push_unread_legacy_rows,
};
use cadmpeg_ir::codec::DecodeBody;

pub(in super::super) fn has_transferred_geometry(ir: &CadIr, sections: &[Section]) -> bool {
    let geometry = &ir.geometry;
    !geometry.points.is_empty()
        || !geometry.vertices.is_empty()
        || !geometry.edges.is_empty()
        || !geometry.coedges.is_empty()
        || !geometry.loops.is_empty()
        || !geometry.faces.is_empty()
        || !geometry.shells.is_empty()
        || !geometry.regions.is_empty()
        || !geometry.bodies.is_empty()
        || geometry.surfaces.iter().any(|surface| {
            surface
                .geometry
                .solved()
                .is_some_and(|solved| !matches!(solved, SolvedSurfaceGeometry::Unknown { .. }))
        })
        || geometry.curves.iter().any(|curve| {
            curve
                .geometry
                .solved()
                .is_some_and(|solved| !matches!(solved, SolvedCurveGeometry::Unknown { .. }))
        })
        || !geometry.subds.is_empty()
        || !geometry.pcurves.is_empty()
        || geometry.procedural_surfaces.iter().any(|surface| {
            !matches!(
                surface.definition(),
                ProceduralSurfaceDefinition::Unknown { .. }
            )
        })
        || geometry.procedural_curves.iter().any(|curve| {
            !matches!(
                curve.definition(),
                ProceduralCurveDefinition::Unknown { .. }
            )
        })
        || sections
            .iter()
            .flat_map(|section| &section.curves)
            .any(|curve| !matches!(curve.stored.geometry, SectionGeometry::Native { .. }))
        || !ir.model.tessellations.is_empty()
}

pub(in super::super) fn build_report(
    scan: &ContainerScan,
    classification: &crate::dialect::DialectClassification,
    ir: &CadIr,
    coverage: cadmpeg_ir::report::decode::Coverage,
    brep_diagnostics: &BrepTransferDiagnostics,
    transferred_geometry: bool,
    container_only: bool,
) -> Result<DecodeBody, cadmpeg_core::CodecError> {
    struct OptionalCount<T>(Option<T>);
    impl<T: std::fmt::Display> std::fmt::Display for OptionalCount<T> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match &self.0 {
                Some(value) => write!(f, "{value}"),
                None => f.write_str("n/a"),
            }
        }
    }

    let geom_sections = scan
        .framing
        .sections
        .iter()
        .filter(|s| s.role() == SectionRole::PsbGeometry)
        .count();
    let mut losses = Vec::new();
    losses.extend(scan.framing.local_work_cap_losses.iter().cloned());
    for offset in &scan.framing.unowned_physical_geometry {
        push_report_loss(
            &mut losses,
            CreoLossCode::PhysicalGeometryOwnerUnresolved,
            format_args!(
                "Physical DEPDB_DATA section at byte {offset} contains geometry-looking labels \
                 without a proven visible-geometry namespace owner; its complete bytes are retained."
            ),
        );
    }
    losses.extend(crate::decode::analytic::pcurves::unresolved_pcurve_chart_losses(scan));

    if let Some(loss) = classification.loss() {
        losses.push(loss);
    }

    let srf = OptionalCount(scan.framing.census.srf_array_count);
    let crv = OptionalCount(scan.framing.census.crv_array_count);
    push_report_loss(&mut losses, CreoLossCode::ContainerCensus, format_args!(
        "PSB container decoded structurally: {} section(s), {} layout, VisibGeom namespace \
         census srf_array={srf} / crv_array={crv}; {} typed surface rows, {} labeled curve \
         prototypes, {} canonical curve-topology rows, and {} closed native loops were decoded. \
         Outline-backed planes, guarded non-axis support frames, complete ND first-instance \
         plane, cylinder, cone, torus, and interpolation-spline prototypes, unbound straight positional \
         surface-of-extrusion planes, \
         topology-bound planes with analytic boundary carriers, `fc 05` cylinders with a \
         resolved axis-normal cap plane, four-entry two-cap and blind \
         circular-sweep cylinders, \
         four-entry simple-hole cylinders with complete cap outlines, radius-anchored \
         class-911 counterbore and bore patches, and compact simple-hole cylinders with \
         complete positional carriers, complementary split-outline cylinders \
         bound to an axis-normal plane, complete positional cylinder bodies, \
         complete local-system and planar-envelope positional cones, and complete \
         local-system positional tori transfer as carriers; \
         other parameter bodies remain structural records.",
        scan.framing.sections.len(),
        scan.framing.layout.token(),
        scan.surfaces.rows.len(),
        scan.curves.prototypes.len(),
        scan.curves.topology_rows.len(),
        scan.topology.loops.len(),
    ));

    let transferred_plane_ids: BTreeSet<_> = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Plane(_))
            )
        })
        .map(|surface| &surface.id)
        .collect();
    let namespaces = crate::decode::surfaces::NativeSurfaceNamespaces::new(scan);
    for row in &scan.surfaces.rows {
        if row.kind != crate::surface::SurfaceKind::Plane {
            continue;
        }
        let id = namespaces.surface_id(row.id)?;
        let transferred = transferred_plane_ids.contains(&id);
        if !container_only && !transferred {
            losses.push(CreoLossCode::PlaneCarrierUnresolved.note(format!(
                "Plane {} at byte {} has no transferred carrier; its source records remain native",
                row.id, row.offset
            )));
        }
    }

    let unresolved_string_array_rows = match scan.framing.layout.legacy_ascii() {
        Some(legacy) => legacy
            .persistence
            .unresolved_string_value_count
            .checked_sub(legacy.persistence.unread_string_scalars.len())
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "the unread legacy type-10 scalar rows outnumber the unresolved type-10 rows",
                )
            })?,
        None => 0,
    };
    push_legacy_value_losses(&mut losses, &coverage, unresolved_string_array_rows);
    push_unread_legacy_rows(&mut losses, scan)?;

    push_brep_transfer_note(&mut losses, brep_diagnostics, &ir.geometry, geom_sections)?;

    push_carrier_transfer_notes(&mut losses, scan, &coverage, container_only);
    push_structural_layer_notes(&mut losses, scan);
    let mut solve_work_caps = Vec::new();
    for bound in scan
        .curves
        .expressions
        .iter()
        .flat_map(|record| &record.solve_blocks)
        .flat_map(|block| block.work_caps.iter().copied())
    {
        if !solve_work_caps.contains(&bound) {
            solve_work_caps.push(bound);
        }
    }
    push_coverage_drop_losses(&mut losses, &coverage, &solve_work_caps)?;
    let mut text_work_caps = std::collections::BTreeMap::<&str, usize>::new();
    for (bound, count) in scan
        .curves
        .expressions
        .iter()
        .flat_map(|record| &record.text_work_caps)
    {
        *text_work_caps.entry(bound).or_default() += count;
    }
    for (bound, count) in text_work_caps {
        push_report_loss(
            &mut losses,
            CreoLossCode::CurveExpressionTextCapped,
            format_args!(
                "{count} curve-equation relation condition(s) or assignment(s) have no value: \
                 their string text exceeded {bound}."
            ),
        );
    }
    let replaced = scan
        .curves
        .expressions
        .iter()
        .filter(|record| {
            record
                .lines
                .iter()
                .any(|line| line.text.contains(char::REPLACEMENT_CHARACTER))
        })
        .map(|record| record.entity_id.to_string())
        .collect::<Vec<_>>();
    losses.extend(CreoLossCode::CurveExpressionTextNotUtf8.notes_naming(
        "U+FFFD replaces the bytes that are not UTF-8 in the lines of these curve equations",
        &replaced,
    ));

    Ok({
        let mut body = DecodeBody::new(if container_only {
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {}
        } else {
            cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                transferred_geometry,
            )
        });
        body.coverage = coverage;
        body.losses = losses;
        body.notes = container::notes(scan);
        body
    })
}

#[cfg(test)]
mod tests {}
