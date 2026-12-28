// SPDX-License-Identifier: Apache-2.0
//! FC05 cap circle and parent cylinder transfer.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::AnnotationBuilder;

use crate::axis::{Axis, Sign};
use crate::container::ContainerScan;
use crate::decode::analytic::equations::CylinderEquation;
use crate::decode::analytic::planes::fc05_cylinder_resolved_plane_witness;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::uniqueness::UniqueById;

use super::{fc05_cap_pair_model_frame, fc05_model_frame, stated_carrier};

const EPS_FC05_CAP_FRAME: f64 = 1.0e-9;

pub(in crate::decode) struct Fc05CircleCylinder {
    pub(in crate::decode) cylinder_id: u32,
    pub(in crate::decode) axis_index: Axis,
    pub(in crate::decode) axis_sign: Sign,
    pub(in crate::decode) cap_ordinate: f64,
    pub(in crate::decode) legacy: CylinderEquation,
}

/// Resolves an FC05 circle record to its unique adjacent cylinder and cap
/// frame. Rejects duplicate curve topology rows and circles missing
/// `cap_ordinate_row_frame`.
pub(in crate::decode) fn fc05_circle_model_cylinder(
    scan: &ContainerScan,
    circle: &crate::curve::Fc05Circle,
    topology_rows: &UniqueById<'_, crate::curve::CurveTopologyRow>,
) -> Option<Fc05CircleCylinder> {
    let topology = topology_rows.get(circle.curve_id)?;
    let cap = crate::uniqueness::exactly_one(topology.bounded_face_ids().filter_map(|face| {
        crate::surface::unique_surface_row(&scan.surfaces.rows, face)
            .filter(|row| row.kind == crate::surface::SurfaceKind::Plane)?;
        crate::surface::unique_outline_plane(&scan.planes.outlines, face)
    }))?;
    let cylinder_id = crate::uniqueness::exactly_one(topology.bounded_face_ids().filter(|face| {
        crate::surface::unique_surface_row(&scan.surfaces.rows, *face)
            .is_some_and(|row| row.kind == crate::surface::SurfaceKind::Cylinder)
    }))?;
    let cap_ordinate = circle.cap_ordinate_row_frame?;
    let axis_index = Axis::ALL
        .into_iter()
        .find(|axis| cap.normal()[axis.index()].abs() > 1.0 - EPS_FC05_CAP_FRAME)?;
    let (reference, axis_sign) = match circle.angle_parameter {
        crate::curve::Fc05AngleParameterRelation::Inconsistent => (
            circle.sample_direction_row_frame.get(),
            Sign::of_component(cap.normal()[axis_index.index()]),
        ),
        crate::curve::Fc05AngleParameterRelation::Consistent {
            sense,
            reference_direction_row_frame,
        } => (reference_direction_row_frame, Sign::from(sense).reversed()),
    };
    let (origin, axis, ref_direction) = fc05_model_frame(
        axis_index,
        cap.origin[axis_index.index()],
        circle.center_row_frame,
        reference,
        axis_sign,
    );
    Some(Fc05CircleCylinder {
        cylinder_id,
        axis_index,
        axis_sign,
        cap_ordinate,
        legacy: CylinderEquation {
            origin,
            axis,
            ref_direction,
            radius: circle.radius_mm,
        },
    })
}

struct Fc05CapSpec {
    curve_id: u32,
    offset: usize,
    cap_offset: f64,
}

struct Fc05TransferSpec<'a> {
    cylinder_id: u32,
    axis_index: Axis,
    legacy: CylinderEquation,
    surface_origin_override: Option<f64>,
    surface_offset: usize,
    surface_tag: &'static str,
    caps: &'a [Fc05CapSpec],
    surface_before_caps: bool,
}

fn admit_fc05_cylinder_and_caps(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
    spec: Fc05TransferSpec<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let Fc05TransferSpec {
        cylinder_id,
        axis_index,
        legacy,
        surface_origin_override,
        surface_offset,
        surface_tag,
        caps,
        surface_before_caps,
    } = spec;
    let (witness, position_assumed) =
        fc05_cylinder_resolved_plane_witness(scan, cylinder_id, legacy, ir, source_carriers);
    let mut surface_origin = witness.origin;
    if let Some(axis_origin) = surface_origin_override {
        surface_origin[axis_index.index()] = axis_origin;
    }
    let admit_surface = |ir: &mut CadIr,
                         annotations: &mut AnnotationBuilder,
                         losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
                         source_carriers: &mut SourceUnitCarriers|
     -> Result<bool, cadmpeg_core::CodecError> {
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            cylinder_id,
        )?;
        if source_carriers.holds_surface(&surface_id) {
            return Ok(false);
        }
        let Some(cylinder_surface) = stated_carrier(
            losses,
            crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred,
            format_args!("surface row {cylinder_id}"),
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::from(surface_origin),
                Vector3::from(witness.axis),
                Vector3::from(witness.ref_direction),
                legacy.radius,
            ),
        ) else {
            return Ok(false);
        };
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            surface_id,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            CarrierRecord {
                section: "VisibGeom",
                offset: surface_offset,
                tag: surface_tag,
                object: format_args!("VisibGeom:{cylinder_id}"),
            },
        )?;
        if position_assumed {
            losses.push(
                crate::loss::CreoLossCode::CylinderPositionAssumed.note(format!(
                    "Cylinder {cylinder_id} has different positions in its cap circle at byte \
                 {surface_offset} and in its reference circle, and no plane decides; the cap \
                 circle is used"
                )),
            );
        }
        Ok(true)
    };
    let admit_caps = |ir: &mut CadIr,
                      annotations: &mut AnnotationBuilder,
                      losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
                      source_carriers: &mut SourceUnitCarriers|
     -> Result<bool, cadmpeg_core::CodecError> {
        let mut admitted_or_present = false;
        for cap in caps {
            let id = crate::identity::compose_checked::<CurveId>(
                &crate::identity::VISIBGEOM_CURVE,
                cap.curve_id,
            )?;
            if source_carriers.holds_curve(&id) {
                admitted_or_present = true;
                continue;
            }
            let mut center = witness.origin;
            center[axis_index.index()] = cap.cap_offset;
            let Some(circle_curve) = stated_carrier(
                losses,
                crate::loss::CreoLossCode::VisibGeomCurveUntransferred,
                format_args!("curve row {}", cap.curve_id),
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    Point3::from(center),
                    Vector3::from(witness.axis),
                    Vector3::from(witness.ref_direction),
                    legacy.radius,
                ),
            ) else {
                continue;
            };
            source_carriers.admit_row_curve(
                ctx,
                ir,
                annotations,
                id,
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)),
                CarrierRecord {
                    section: "VisibGeom",
                    offset: cap.offset,
                    tag: "fc05_cap_circle",
                    object: format_args!("VisibGeom:{}", cap.curve_id),
                },
            )?;
            admitted_or_present = true;
        }
        Ok(admitted_or_present)
    };
    if surface_before_caps {
        if !admit_surface(ir, annotations, losses, source_carriers)? {
            return Ok(());
        }
        admit_caps(ir, annotations, losses, source_carriers)?;
    } else if admit_caps(ir, annotations, losses, source_carriers)? {
        admit_surface(ir, annotations, losses, source_carriers)?;
    }
    Ok(())
}

/// Transfers single FC05 cap circles and FC05 cylinder cap pairs into neutral
/// IR, reconciling every cylinder against adjacent resolved and stored tangent
/// planes.
pub(in crate::decode) fn transfer_fc05_cap_cylinders(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), cadmpeg_core::CodecError> {
    let topology_rows = UniqueById::new(&scan.curves.topology_rows, |row| row.id);
    for circle in &scan.curves.fc05_circles {
        let Some(resolved) = fc05_circle_model_cylinder(scan, circle, &topology_rows) else {
            continue;
        };
        let pair_frame = scan
            .curves
            .fc05_cylinder_cap_pairs
            .iter()
            .find(|pair| pair.surface_id == resolved.cylinder_id)
            .and_then(|pair| fc05_cap_pair_model_frame(scan, pair));
        let (legacy, surface_origin_override) = if let Some(frame) = pair_frame {
            let (origin, axis, ref_direction) = fc05_model_frame(
                resolved.axis_index,
                resolved.legacy.origin[resolved.axis_index.index()],
                circle.center_row_frame,
                match circle.angle_parameter {
                    crate::curve::Fc05AngleParameterRelation::Inconsistent => {
                        circle.sample_direction_row_frame.get()
                    }
                    crate::curve::Fc05AngleParameterRelation::Consistent {
                        reference_direction_row_frame,
                        ..
                    } => reference_direction_row_frame,
                },
                frame.axis_sign,
            );
            (
                CylinderEquation {
                    origin,
                    axis,
                    ref_direction,
                    radius: circle.radius_mm,
                },
                Some(frame.origin[resolved.axis_index.index()]),
            )
        } else {
            (resolved.legacy, None)
        };
        let cap = Fc05CapSpec {
            curve_id: circle.curve_id,
            offset: circle.offset,
            cap_offset: legacy.origin[resolved.axis_index.index()],
        };
        admit_fc05_cylinder_and_caps(
            ctx,
            scan,
            ir,
            annotations,
            losses,
            source_carriers,
            Fc05TransferSpec {
                cylinder_id: resolved.cylinder_id,
                axis_index: resolved.axis_index,
                legacy,
                surface_origin_override,
                surface_offset: circle.offset,
                surface_tag: "fc05_axis_cylinder",
                caps: &[cap],
                surface_before_caps: false,
            },
        )?;
    }
    for pair in &scan.curves.fc05_cylinder_cap_pairs {
        let Some(frame) = fc05_cap_pair_model_frame(scan, pair) else {
            continue;
        };
        let legacy = CylinderEquation {
            origin: frame.origin,
            axis: frame.unit_vector(),
            ref_direction: frame.ref_direction,
            radius: pair.radius_mm,
        };
        let caps: Vec<Fc05CapSpec> = pair
            .cap_edges
            .iter()
            .map(|edge| {
                let cap_offset =
                    crate::surface::unique_outline_plane(&scan.planes.outlines, edge.cap_plane_id)
                        .map_or_else(
                            || {
                                frame.origin[frame.axis_index.index()]
                                    + frame.axis_sign.scale() * edge.cap_ordinate_row_frame
                            },
                            |plane| plane.origin[frame.axis_index.index()],
                        );
                let offset = scan
                    .curves
                    .fc05_circles
                    .iter()
                    .find(|circle| circle.curve_id == edge.curve_id)
                    .map_or(pair.offset, |circle| circle.offset);
                Fc05CapSpec {
                    curve_id: edge.curve_id,
                    offset,
                    cap_offset,
                }
            })
            .collect();
        admit_fc05_cylinder_and_caps(
            ctx,
            scan,
            ir,
            annotations,
            losses,
            source_carriers,
            Fc05TransferSpec {
                cylinder_id: pair.surface_id,
                axis_index: frame.axis_index,
                legacy,
                surface_origin_override: None,
                surface_offset: pair.offset,
                surface_tag: "fc05_cap_pair_cylinder",
                caps: &caps,
                surface_before_caps: true,
            },
        )?;
    }
    Ok(())
}
