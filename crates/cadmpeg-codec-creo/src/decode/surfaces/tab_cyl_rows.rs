// SPDX-License-Identifier: Apache-2.0
//! Transfer of complete `tab_cyl` rows with a control-point directrix.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::{bezier, NurbsCurve, NurbsSurface};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::polynomial::{quadratic_roots, Coefficient};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::AnnotationBuilder;

use super::positional::{add_transferred, admit_tabulated_extrusion, TabulatedExtrusion};
use super::prototypes::relative_records;
use crate::container::ContainerScan;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::loss::CreoLossCode;
use crate::surface::tab_cyl_rows::{control_point_rows, ControlPointRow};
use crate::uniqueness::UniqueById;

/// How far the stored box of a row can be from the box of its surface, relative
/// to the larger of one and the two stored coordinates of the axis.
const EPS_ROW_BOX: f64 = 1.0e-9;
/// How far a stored directrix interval can pass the ends of its knot domain.
const EPS_DIRECTRIX_DOMAIN: f64 = 1.0e-6;

/// Transfers each `tab_cyl` row that states its frame, its directrix, and its
/// two box corners, when the row has no carrier and the corners bound the surface.
pub(in super::super) fn transfer_tab_cyl_control_point_rows(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, CodecError> {
    if scan.framing.layout != crate::container::Layout::Nd {
        return Ok(0);
    }
    let unique_rows = UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let mut transferred = 0_usize;
    for section in &scan.framing.sections {
        let rows = relative_records(
            &scan.surfaces.rows,
            section,
            |row| row.offset,
            |row, offset| row.offset = offset,
        );
        if rows.is_empty() {
            continue;
        }
        let Some(payload) = crate::container::section_region(&scan.framing.data, section) else {
            continue;
        };
        for (relative, stated) in control_point_rows(payload, &rows) {
            let Some(row) = unique_rows.get(relative.id) else {
                continue;
            };
            let surface_id = crate::identity::compose_checked::<SurfaceId>(
                &crate::identity::VISIBGEOM_SURFACE,
                row.id,
            )?;
            if source_carriers.holds_surface(&surface_id) {
                continue;
            }
            let (directrix, surface) = match carriers(&stated) {
                Ok(carriers) => carriers,
                Err(reason) => {
                    CreoLossCode::TabulatedCylinderRowUnverified.push(
                        losses,
                        format_args!(
                            "{} surface row {} at offset {} states a tabulated cylinder {reason}",
                            section.name(),
                            row.id,
                            row.offset
                        ),
                    );
                    continue;
                }
            };
            let admitted = admit_tabulated_extrusion(
                ctx,
                ir,
                annotations,
                source_carriers,
                TabulatedExtrusion {
                    section: section.name(),
                    row,
                    surface_tag: "tabulated_cylinder_control_point_surface",
                    construction_tag: "tabulated_cylinder_control_point_extrusion",
                    directrix_record: CarrierRecord {
                        section: section.name(),
                        offset: row.offset,
                        tag: "tabulated_cylinder_control_point_directrix",
                        object: format_args!("{}:tab_cyl_directrix#{}", section.name(), row.id),
                    },
                    directrix,
                    surface,
                    parameter_interval: directrix_domain(&stated),
                    direction: stated.axis,
                },
            )?;
            add_transferred(&mut transferred, usize::from(admitted))?;
        }
    }
    Ok(transferred)
}

/// The knot domain of the stored curve, and the stored chart interval where that
/// passes an end of it. The edges of the row reach the ends of its chart.
fn directrix_domain(row: &ControlPointRow) -> [f64; 2] {
    let [start, end] = row.u_range;
    [start.min(0.0), end.max(1.0)]
}

/// The directrix at `v = 0` and the surface, which keeps the stored chart. A
/// point of the surface is the directrix point moved by `v` along the axis.
fn carriers(row: &ControlPointRow) -> Result<(NurbsCurve, NurbsSurface), String> {
    let ([u_start, u_end], [v_start, v_end]) = (row.u_range, row.v_range);
    if u_start >= u_end || v_start >= v_end {
        return Err("whose chart interval does not increase".to_owned());
    }
    if u_start < -EPS_DIRECTRIX_DOMAIN || u_end > 1.0 + EPS_DIRECTRIX_DOMAIN {
        return Err("whose chart interval leaves the directrix domain".to_owned());
    }
    if !corners_bound_surface(row) {
        return Err("whose box differs from its two stored corners".to_owned());
    }
    let [start, end] = directrix_domain(row);
    let [to_end, _] = bezier::split(&row.controls, end);
    let [_, controls] = bezier::split(&to_end, start / end);
    let directrix = NurbsCurve::from_lanes(
        3,
        vec![start, start, start, start, end, end, end, end],
        controls.into_iter().map(Point3::from).collect(),
        None,
        false,
    )
    .map_err(|error| format!("whose directrix forms no carrier: {error}"))?;
    let surface = NurbsSurface::extruded(&directrix, Vector3::from(row.axis), row.v_range)
        .map_err(|error| format!("that forms no carrier: {error}"))?;
    Ok((directrix, surface))
}

fn corners_bound_surface(row: &ControlPointRow) -> bool {
    let [first, second] = row.corners;
    (0..3).all(|axis| {
        let [low, high] = coordinate_range(row.controls.map(|point| point[axis]), row.u_range);
        let [near, far] = row.v_range.map(|v| v * row.axis[axis]);
        let tolerance = EPS_ROW_BOX * first[axis].abs().max(second[axis].abs()).max(1.0);
        let agrees = |stated: f64, computed: f64| (stated - computed).abs() <= tolerance;
        agrees(first[axis].min(second[axis]), low + near.min(far))
            && agrees(first[axis].max(second[axis]), high + near.max(far))
    })
}

/// The least and greatest value, over `interval`, of the cubic Bezier function
/// with these coefficients.
fn coordinate_range([p0, p1, p2, p3]: [f64; 4], interval: [f64; 2]) -> [f64; 2] {
    let sum = |terms: [f64; 4]| {
        Coefficient::summed(
            terms.iter().sum(),
            terms.iter().map(|term| term.abs()).sum(),
        )
    };
    let at = |u: f64| {
        let w = 1.0 - u;
        w * w * w * p0 + 3.0 * w * w * u * p1 + 3.0 * w * u * u * p2 + u * u * u * p3
    };
    quadratic_roots(
        sum([p3, -3.0 * p2, 3.0 * p1, -p0]),
        sum([2.0 * p2, -4.0 * p1, 2.0 * p0, 0.0]),
        sum([p1, -p0, 0.0, 0.0]),
    )
    .into_iter()
    .filter(|turn| *turn > interval[0] && *turn < interval[1])
    .chain(interval)
    .map(at)
    .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| {
        [low.min(value), high.max(value)]
    })
}

#[cfg(test)]
mod tests;
