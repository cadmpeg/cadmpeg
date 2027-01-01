// SPDX-License-Identifier: Apache-2.0
//! Transfer source-owned boundary-plane charts.

use super::generator::{resolve_curve_generator, shared_generator, CylinderPatch};
use crate::container::ContainerScan;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::uniqueness::UniqueById;
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::scalar::covers_full_turn;
use cadmpeg_ir::{
    document::CadIr,
    geometry::{SolvedSurfaceGeometry, SurfaceGeometry},
    math::{Point3, Vector3},
    AnnotationBuilder,
};
use std::collections::BTreeSet;

pub(in crate::decode) fn transfer_active_boundary_planes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    for plane in &scan.planes.datum_boundary_planes {
        let refusal = || {
            crate::loss::CreoLossCode::ActiveBoundaryPlaneUnresolved.note(format!(
            "ActDatums plane {} at byte {} requires one complete chart and a unique same-feature visible successor {}; its source remains native",
            plane.row.id, plane.row.offset, plane.row.next_surface,
        ))
        };
        if !plane.admitted {
            losses.push(refusal());
            continue;
        }
        let Some(frame) = plane
            .local_system
            .as_ref()
            .map(crate::surface::PlaneLocalSystem::frame)
        else {
            losses.push(refusal());
            continue;
        };
        let (Some(origin), Some(normal), Some(reference)) =
            (frame.origin, frame.normal(), frame.u_axis())
        else {
            losses.push(refusal());
            continue;
        };
        let id =
            crate::identity::compose_checked(&crate::identity::ACTDATUM_SURFACE, plane.row.id)?;
        let geometry = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::from(origin),
            Vector3::from(normal),
            Vector3::from(reference),
        )
        .map_err(CodecError::malformed)?;
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(geometry)),
            CarrierRecord {
                section: "ActDatums",
                offset: plane.row.offset,
                tag: "active_boundary_plane_chart",
                object: format_args!("ActDatums:{}", plane.row.id),
            },
        )?;
    }
    Ok(())
}

pub(in crate::decode) fn retain_proved_boundaries(
    eligible_faces: &mut std::collections::BTreeMap<u32, Vec<&crate::topology::Loop>>,
    refused_curves: &std::collections::BTreeSet<u32>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    eligible_faces.retain(|face, loops| {
        let refused = loops
            .iter()
            .flat_map(|lp| lp.half_edges())
            .map(|half_edge| half_edge.curve_id)
            .find(|curve| refused_curves.contains(curve));
        if let Some(curve) = refused {
            losses.push(crate::loss::CreoLossCode::RevolutionBoundaryIntervalUnresolved.note(format!(
                "Source face {face} remains native because its boundary curve {curve} has no proved revolution interval"
            )));
        }
        refused.is_none()
    });
}

const EPS_INTERVAL_ANGLE: f64 = 1.0e-10;
const EPS_INTERVAL_POSITION: f64 = 1.0e-9;

pub(in crate::decode) enum CircleInterval {
    Unrelated,
    Unresolved,
    Admitted(cadmpeg_ir::scalar::IncreasingParameterInterval),
}

/// The stored cylinder frames of the faces, and the parameters of the curves,
/// that bound a revolution edge.
pub(in crate::decode) struct RevolutionBoundaries<'a> {
    visible: BTreeSet<u32>,
    nonvisible: BTreeSet<u32>,
    surfaces: UniqueById<'a, crate::surface::SurfaceParameterRecord>,
    datum_cylinders: UniqueById<'a, crate::datum::DatumCylinder>,
    curves: UniqueById<'a, crate::curve::CurveParameterRecord>,
}

impl<'a> RevolutionBoundaries<'a> {
    pub(in crate::decode) fn new(scan: &'a ContainerScan<'_>) -> Self {
        let ids = |rows: &[crate::surface::SurfaceRow]| rows.iter().map(|row| row.id).collect();
        Self {
            visible: ids(&scan.surfaces.rows),
            nonvisible: ids(&scan.surfaces.nonvisible_rows),
            surfaces: UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id),
            datum_cylinders: UniqueById::new(&scan.planes.datum_cylinders, |cylinder| cylinder.id),
            curves: UniqueById::new(&scan.curves.parameters, |record| record.curve_id),
        }
    }

    fn frame(&self, face: u32) -> Option<crate::surface::PositionalCylinderFrame> {
        if self.visible.contains(&face) {
            return self.surfaces.get(face)?.positional_cylinder_frame();
        }
        if self.nonvisible.contains(&face) {
            return None;
        }
        self.datum_cylinders
            .get(face)
            .map(|cylinder| cylinder.frame)
    }
}

pub(in crate::decode) fn circle_parameter_range(
    boundaries: &RevolutionBoundaries<'_>,
    geometry: &mut cadmpeg_ir::geometry::CurveGeometry,
    faces: [u32; 2],
    points: [[f64; 3]; 2],
    curve_id: u32,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> CircleInterval {
    let frames = faces.map(|face| {
        boundaries
            .frame(face)
            .filter(|frame| frame.parameter_bounds().is_some())
    });
    if !matches!(
        geometry.solved(),
        Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Circle(_))
    ) || frames.iter().all(Option::is_none)
    {
        return CircleInterval::Unrelated;
    }
    if frames.iter().flatten().all(|frame| {
        frame
            .parameter_bounds()
            .is_some_and(|bounds| covers_full_turn(bounds[0][1] - bounds[0][0], EPS_INTERVAL_ANGLE))
    }) {
        return CircleInterval::Unrelated;
    }
    let Some(range) = crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
        geometry,
        points,
        frames
            .into_iter()
            .flatten()
            .filter_map(|frame| Some((frame, frame.parameter_bounds()?))),
        crate::decode::analytic::edges::CylinderIntervalTolerances {
            position_scale: EPS_INTERVAL_POSITION,
            angle_eps: EPS_INTERVAL_ANGLE,
        },
    )
    .and_then(cadmpeg_ir::scalar::IncreasingParameterInterval::new) else {
        losses.push(crate::loss::CreoLossCode::RevolutionBoundaryIntervalUnresolved.note(format!("Curve {curve_id} on source faces {} and {} has no unique circle interval inside their stored revolution domains", faces[0],faces[1])));
        return CircleInterval::Unresolved;
    };
    CircleInterval::Admitted(range)
}

pub(in crate::decode) fn generator_carrier(
    boundaries: &RevolutionBoundaries<'_>,
    row: &crate::curve::CurveTopologyRow,
    points: [[f64; 3]; 2],
) -> Option<Result<cadmpeg_ir::geometry::CurveGeometry, &'static str>> {
    let record = boundaries.curves.get(row.id)?;
    matches!(record.type_byte, 0x00 | 0x01 | 0x06 | 0x08).then_some(())?;
    let (_, [first, second], paths) = resolve_curve_generator(record, row, |face| {
        let frame = boundaries.frame(face)?;
        let bounds = frame.parameter_bounds()?;
        Some(CylinderPatch { frame, bounds }).filter(CylinderPatch::is_partial)
    })?;
    paths
        .iter()
        .any(|path| path[0][0] == path[1][0] && path[0][1] != path[1][1])
        .then_some(())?;
    Some(shared_generator(&[first, second], paths, points).ok_or(
        "the complete endpoint charts require one shared stored cylinder generator and agreeing full paths",
    ))
}

pub(super) fn native_solid_feature_ids(
    scan: &ContainerScan<'_>,
    ir: &CadIr,
) -> std::collections::BTreeSet<u32> {
    let solid_bodies: std::collections::BTreeSet<&str> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| {
            body.kind == cadmpeg_ir::topology::BodyKind::Solid
                && body.id.as_str().starts_with("creo:visibgeom:body#")
        })
        .map(|body| body.id.as_str())
        .collect();
    if solid_bodies.is_empty() {
        return std::collections::BTreeSet::new();
    }
    let owners = cadmpeg_ir::topology::owners::BodyOwners::strict(&ir.geometry);
    let visible_faces = crate::decode::source_carriers::visible_face_index(ir);
    crate::identity::uniquely_identified_rows(&scan.surfaces.rows, |row| row.id)
        .into_iter()
        .filter(|row| row.feature_id != 0)
        .filter(|row| {
            visible_faces
                .get(&row.id)
                .copied()
                .flatten()
                .and_then(|face| owners.of_face(face))
                .is_some_and(|id| solid_bodies.contains(id.as_str()))
        })
        .map(|row| row.feature_id)
        .collect()
}

#[cfg(test)]
pub(in crate::decode) fn native_solid_contains_feature(
    scan: &ContainerScan<'_>,
    ir: &CadIr,
    feature_id: u32,
) -> bool {
    feature_id != 0 && native_solid_feature_ids(scan, ir).contains(&feature_id)
}
