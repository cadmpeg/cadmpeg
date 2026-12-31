// SPDX-License-Identifier: Apache-2.0
//! Rail and ruling boundaries proved by stored chart paths and solved vertices.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::topology::parallel;

use crate::container::ContainerScan;
use crate::decode::analytic::vertices::{finite_model_point, model_points_agree};
use crate::surface::{PositionalRuledArcZFrame, PositionalRuledArcZRail, PositionalRuledRail};
use crate::uniqueness::UniqueById;

const EPS_CHART: f64 = 1.0e-9;
const EPS_CARRIER_AGREEMENT: f64 = 1.0e-9;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct RuledBoundary {
    pub(super) geometry: CurveGeometry,
    pub(super) range: [f64; 2],
    pub(super) path: [[f64; 2]; 2],
    pub(super) offset: usize,
}

impl RuledBoundary {
    pub(super) fn same_edge(&self, other: &Self) -> bool {
        self.geometry == other.geometry && self.range == other.range
    }

    pub(super) fn matches_carrier(&self, geometry: &CurveGeometry) -> bool {
        if let (Some(SolvedCurveGeometry::Line(stated)), Some(SolvedCurveGeometry::Line(other))) =
            (self.geometry.solved(), geometry.solved())
        {
            let point = stated.origin().get();
            let scale = point.x.abs().max(point.y.abs()).max(point.z.abs()).max(1.0);
            return parallel::lines(
                (other.origin().get(), *other.direction()),
                (point, *stated.direction()),
                EPS_CARRIER_AGREEMENT,
            )
            .is_some_and(|(_, apart)| apart <= EPS_CARRIER_AGREEMENT * scale);
        }
        let (
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(stated)),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(other)),
        ) = (&self.geometry, geometry)
        else {
            return false;
        };
        let radius = stated.radius().get();
        model_points_agree(stated.center(), other.center())
            && (radius - other.radius().get()).abs() <= EPS_CARRIER_AGREEMENT * radius.max(1.0)
            && stated
                .frame()
                .axis()
                .as_raw()
                .cross(*other.frame().axis().as_raw())
                .norm()
                <= EPS_CARRIER_AGREEMENT
    }
}

pub(super) fn collect(
    scan: &ContainerScan,
    edge_vertices: &BTreeMap<u32, [u32; 2]>,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
) -> BTreeMap<(u32, u32), RuledBoundary> {
    let records = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let mut boundaries = BTreeMap::new();
    let mut retain = |curve, face, path: &[[f64; 2]], offset| {
        if scan.surfaces.withholds_curve_charts(curve)
            || scan.curves.ambiguous_two_chart_curve_ids.contains(&curve)
        {
            return;
        }
        let Some(frame) = records
            .get(face)
            .and_then(crate::surface::SurfaceParameterRecord::ruled_arc_z_frame)
        else {
            return;
        };
        let found = (|| {
            let [start, end] = *edge_vertices.get(&curve)?;
            boundary(
                &frame,
                path,
                [*solved_vertices.get(&start)?, *solved_vertices.get(&end)?],
                offset,
            )
        })();
        state(&mut boundaries, (curve, face), found);
    };
    for (curve, faces, paths, offset) in scan
        .curves
        .pcurves
        .iter()
        .map(|row| {
            (
                row.curve_id,
                row.faces,
                [row.face_0_endpoints, row.face_1_endpoints],
                row.offset,
            )
        })
        .chain(scan.curves.bound_prototype_pcurves.iter().map(|row| {
            (
                row.curve_id,
                row.faces,
                [row.face_0_endpoints, row.face_1_endpoints],
                row.offset,
            )
        }))
    {
        for (face, path) in faces.into_iter().zip(paths) {
            if let Some(face) = face {
                retain(curve, face.get(), &path, offset);
            }
        }
    }
    for row in &scan.curves.two_chart_pcurves {
        for (face, index) in row.faces.into_iter().zip(0..2) {
            let path: Vec<_> = row
                .samples
                .iter()
                .filter_map(|pair| pair.get(index).copied())
                .collect();
            retain(row.curve_id, face, &path, row.offset);
        }
    }
    boundaries
        .into_iter()
        .filter_map(|(key, boundary)| Some((key, boundary?)))
        .collect()
}

fn state(
    boundaries: &mut BTreeMap<(u32, u32), Option<RuledBoundary>>,
    key: (u32, u32),
    found: Option<RuledBoundary>,
) {
    boundaries
        .entry(key)
        .and_modify(|previous| {
            if !previous
                .as_ref()
                .zip(found.as_ref())
                .is_some_and(|(first, next)| first.same_edge(next) && first.path == next.path)
            {
                *previous = None;
            }
        })
        .or_insert(found);
}

fn boundary(
    frame: &PositionalRuledArcZFrame,
    path: &[[f64; 2]],
    vertices: [[f64; 3]; 2],
    offset: usize,
) -> Option<RuledBoundary> {
    let range = frame.parameter_range()?;
    let normalize = |[u, v]: [f64; 2]| Some([chart_coordinate(u)?, chart_coordinate(v)?]);
    let (first, last) = (normalize(*path.first()?)?, normalize(*path.last()?)?);
    (path.len() >= 2 && first != last).then_some(())?;
    let [start_vertex, end_vertex] = vertices.map(finite_model_point);
    let (start_vertex, end_vertex) = (start_vertex?, end_vertex?);
    let first_point = finite_model_point(chart_point(frame, range, first))?;
    let last_point = finite_model_point(chart_point(frame, range, last))?;
    let forward =
        model_points_agree(first_point, start_vertex) && model_points_agree(last_point, end_vertex);
    let backward =
        model_points_agree(first_point, end_vertex) && model_points_agree(last_point, start_vertex);
    let [start, end] = match (forward, backward) {
        (true, false) => [first, last],
        (false, true) => [last, first],
        _ => return None,
    };
    let mut previous = first;
    for &sample in path {
        let current = normalize(sample)?;
        for ((value, previous), (first, last)) in current
            .into_iter()
            .zip(previous)
            .zip(first.into_iter().zip(last))
        {
            let directed = (last - first).signum();
            ((value - previous) * directed >= -EPS_CHART).then_some(())?;
        }
        previous = current;
    }
    let constant = |axis: usize| {
        path.iter().all(|uv| {
            uv.get(axis)
                .zip(start.get(axis))
                .is_some_and(|(value, start)| (value - start).abs() <= EPS_CHART)
        })
    };
    let (geometry, curve_range) = if constant(0) {
        straight(vertices)?
    } else if constant(1) {
        let rail = match start {
            [_, 0.0] => frame.first,
            [_, 1.0] => frame.second,
            _ => return None,
        };
        match rail {
            PositionalRuledRail::Line(_) => straight(vertices)?,
            PositionalRuledRail::ArcZ(arc) => {
                circular(&arc, [angle(range, start[0]), angle(range, end[0])])?
            }
        }
    } else {
        return None;
    };
    Some(RuledBoundary {
        geometry,
        range: curve_range,
        path: [start, end].map(|[u, v]| [angle(range, u), v]),
        offset,
    })
}

fn chart_coordinate(value: f64) -> Option<f64> {
    if value.abs() <= EPS_CHART {
        Some(0.0)
    } else if (value - 1.0).abs() <= EPS_CHART {
        Some(1.0)
    } else {
        (0.0..=1.0).contains(&value).then_some(value)
    }
}

fn angle([start, end]: [f64; 2], fraction: f64) -> f64 {
    start + fraction * (end - start)
}

fn chart_point(frame: &PositionalRuledArcZFrame, range: [f64; 2], [u, v]: [f64; 2]) -> [f64; 3] {
    let point = |rail| match rail {
        PositionalRuledRail::Line(line) => {
            let start: [f64; 3] = line.start.get().into();
            let end: [f64; 3] = line.end.get().into();
            std::array::from_fn(|index| start[index] + u * (end[index] - start[index]))
        }
        PositionalRuledRail::ArcZ(arc) => {
            let center = arc.center.get();
            let radial = radial_direction(&arc, angle(range, u)).scale(arc.radius.get());
            [
                center.x + radial.x,
                center.y + radial.y,
                center.z + radial.z,
            ]
        }
    };
    let (first, second) = (point(frame.first), point(frame.second));
    std::array::from_fn(|index| first[index] + v * (second[index] - first[index]))
}

fn radial_direction(arc: &PositionalRuledArcZRail, angle: f64) -> Vector3 {
    let reference = *arc.ref_direction.as_raw();
    let transverse = arc.axis.as_raw().cross(reference);
    let cos = angle.cos();
    let sin = angle.sin();
    Vector3::new(
        reference.x * cos + transverse.x * sin,
        reference.y * cos + transverse.y * sin,
        reference.z * cos + transverse.z * sin,
    )
}

fn straight([start, end]: [[f64; 3]; 2]) -> Option<(CurveGeometry, [f64; 2])> {
    let (direction, length) =
        UnitVector3::normalized_with_length(Point3::from(end).vector_from(Point3::from(start)))?;
    let line = LineCurve::try_new(Point3::from(start), *direction.as_raw()).ok()?;
    Some((
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        [0.0, length.get()],
    ))
}

fn circular(
    arc: &PositionalRuledArcZRail,
    [start, end]: [f64; 2],
) -> Option<(CurveGeometry, [f64; 2])> {
    let axis = if end > start {
        arc.axis
    } else {
        arc.axis.reversed()
    };
    let reference = UnitVector3::normalized(radial_direction(arc, start))?;
    let frame = OrthonormalFrame3::from_units(axis, reference)?;
    Some((
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(CircleCurve::new(
            arc.center, frame, arc.radius,
        ))),
        [0.0, (end - start).abs()],
    ))
}

#[cfg(test)]
mod tests;
