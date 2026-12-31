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

use super::{fc05_cap_pair_model_frame, fc05_model_frame, stated_carrier, EPS_FC05_CAP_FRAME};

pub(in crate::decode) struct Fc05CircleCap {
    pub(in crate::decode) cylinder_id: u32,
    pub(in crate::decode) axis_index: Axis,
    pub(in crate::decode) cap_offset: f64,
    pub(in crate::decode) reference: [f64; 2],
    pub(in crate::decode) axis_sign: Sign,
}

impl Fc05CircleCap {
    pub(in crate::decode) fn cylinder(
        &self,
        circle: &crate::curve::Fc05Circle,
        axis_sign: Sign,
    ) -> CylinderEquation {
        let (origin, axis, ref_direction) = fc05_model_frame(
            self.axis_index,
            self.cap_offset,
            circle.center_row_frame,
            self.reference,
            axis_sign,
        );
        CylinderEquation {
            origin,
            axis,
            ref_direction,
            radius: circle.radius_mm,
        }
    }
}

/// Resolves an FC05 circle record to its unique adjacent cylinder and cap
/// frame. Rejects duplicate curve topology rows and circles missing
/// `cap_ordinate_row_frame`.
pub(in crate::decode) fn fc05_circle_model_cylinder(
    scan: &ContainerScan,
    circle: &crate::curve::Fc05Circle,
    topology_rows: &UniqueById<'_, crate::curve::CurveTopologyRow>,
) -> Option<Fc05CircleCap> {
    let topology = topology_rows.get(circle.curve_id)?;
    let cap = cadmpeg_core::decode::exactly_one(topology.bounded_face_ids().filter_map(|face| {
        crate::surface::unique_surface_row(&scan.surfaces.rows, face)
            .filter(|row| row.kind == crate::surface::SurfaceKind::Plane)?;
        crate::surface::unique_outline_plane(&scan.planes.outlines, face)
    }))?;
    let cylinder_id =
        cadmpeg_core::decode::exactly_one(topology.bounded_face_ids().filter(|face| {
            crate::surface::unique_surface_row(&scan.surfaces.rows, *face)
                .is_some_and(|row| row.kind == crate::surface::SurfaceKind::Cylinder)
        }))?;
    circle.cap_ordinate_row_frame?;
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
    Some(Fc05CircleCap {
        cylinder_id,
        axis_index,
        cap_offset: cap.origin[axis_index.index()],
        reference,
        axis_sign,
    })
}

struct Fc05Sink<'a, 'c> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'c>,
    ir: &'a mut CadIr,
    annotations: &'a mut AnnotationBuilder,
    losses: &'a mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &'a mut SourceUnitCarriers,
}

impl Fc05Sink<'_, '_> {
    fn admit_surface(
        &mut self,
        cylinder_id: u32,
        surface_origin: [f64; 3],
        witness: CylinderEquation,
        offset: usize,
        tag: &'static str,
        position_assumed: bool,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let surface_id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            cylinder_id,
        )?;
        let Some(cylinder_surface) = stated_carrier(
            self.losses,
            crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred,
            format_args!("surface row {cylinder_id}"),
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::from(surface_origin),
                Vector3::from(witness.axis),
                Vector3::from(witness.ref_direction),
                witness.radius,
            ),
        ) else {
            return Ok(false);
        };
        if !self.source_carriers.admit_row_surface(
            self.ctx,
            self.ir,
            self.annotations,
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            CarrierRecord {
                section: "VisibGeom",
                offset,
                tag,
                object: format_args!("VisibGeom:{cylinder_id}"),
            },
        )? {
            return Ok(false);
        }
        if position_assumed {
            self.losses.push(
                crate::loss::CreoLossCode::CylinderPositionAssumed
                    .note(format!(
                        "Cylinder {cylinder_id} has different positions in its cap circle at byte \
                     {offset} and in its reference circle, and no plane decides; the cap \
                     circle is used"
                    ))
                    .with_entity(surface_id.as_str()),
            );
        }
        Ok(true)
    }

    fn admit_cap(
        &mut self,
        curve_id: u32,
        offset: usize,
        center: [f64; 3],
        witness: CylinderEquation,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let id = crate::identity::compose_checked::<CurveId>(
            &crate::identity::VISIBGEOM_CURVE,
            curve_id,
        )?;
        if self.source_carriers.holds_curve(&id) {
            return Ok(true);
        }
        let Some(circle_curve) = stated_carrier(
            self.losses,
            crate::loss::CreoLossCode::VisibGeomCurveUntransferred,
            format_args!("curve row {curve_id}"),
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::from(center),
                Vector3::from(witness.axis),
                Vector3::from(witness.ref_direction),
                witness.radius,
            ),
        ) else {
            return Ok(false);
        };
        self.source_carriers.admit_row_curve(
            self.ctx,
            self.ir,
            self.annotations,
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)),
            CarrierRecord {
                section: "VisibGeom",
                offset,
                tag: "fc05_cap_circle",
                object: format_args!("VisibGeom:{curve_id}"),
            },
        )?;
        Ok(true)
    }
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
    let mut sink = Fc05Sink {
        ctx,
        ir,
        annotations,
        losses,
        source_carriers,
    };
    let surface_rows = crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    for circle in &scan.curves.fc05_circles {
        let Some(cap) = fc05_circle_model_cylinder(scan, circle, &topology_rows) else {
            continue;
        };
        let pair_frame = scan
            .curves
            .fc05_cylinder_cap_pairs
            .iter()
            .find(|pair| pair.surface_id == cap.cylinder_id)
            .and_then(|pair| fc05_cap_pair_model_frame(scan, pair));
        let axis_sign = pair_frame.map_or(cap.axis_sign, |frame| frame.axis_sign);
        let legacy = cap.cylinder(circle, axis_sign);
        let (witness, position_assumed) = fc05_cylinder_resolved_plane_witness(
            scan,
            &surface_rows,
            cap.cylinder_id,
            legacy,
            sink.ir,
            sink.source_carriers,
        );
        if !sink.admit_cap(circle.curve_id, circle.offset, witness.origin, witness)? {
            continue;
        }
        let mut surface_origin = witness.origin;
        if let Some(frame) = pair_frame {
            surface_origin[cap.axis_index.index()] = frame.origin[cap.axis_index.index()];
        }
        sink.admit_surface(
            cap.cylinder_id,
            surface_origin,
            witness,
            circle.offset,
            "fc05_axis_cylinder",
            position_assumed,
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
        let (witness, position_assumed) = fc05_cylinder_resolved_plane_witness(
            scan,
            &surface_rows,
            pair.surface_id,
            legacy,
            sink.ir,
            sink.source_carriers,
        );
        if !sink.admit_surface(
            pair.surface_id,
            witness.origin,
            witness,
            pair.offset,
            "fc05_cap_pair_cylinder",
            position_assumed,
        )? {
            continue;
        }
        for edge in &pair.cap_edges {
            let mut center = witness.origin;
            center[frame.axis_index.index()] =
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
            sink.admit_cap(edge.curve_id, offset, center, witness)?;
        }
    }
    Ok(())
}
