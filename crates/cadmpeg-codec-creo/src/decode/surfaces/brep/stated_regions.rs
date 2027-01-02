// SPDX-License-Identifier: Apache-2.0
//! Regions of a face whose stored loop paths end within the stated accuracy of
//! their vertices.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::Point3;

use super::NativePcurveCandidates;
use crate::container::ContainerScan;
use crate::curve::{ChartPaths, CurveTopologyRow};
use crate::decode::analytic::carriers::valid_parameter_polygon;
use crate::topology::{HalfEdgeId, HalfEdgeVertexIncidence, Loop, Side};
use cadmpeg_core::decode::exactly_one;

type ChartPath = Vec<[f64; 2]>;

/// The face whose loops are grouped, with the evidence that places them.
pub(super) struct StatedFace<'input> {
    pub(super) face_id: u32,
    pub(super) surface: &'input SurfaceGeometry,
    pub(super) incidence: &'input BTreeMap<HalfEdgeId, &'input HalfEdgeVertexIncidence>,
    pub(super) solved_vertices: &'input BTreeMap<u32, [f64; 3]>,
    pub(super) native_pcurves: &'input NativePcurveCandidates,
    pub(super) chart_paths: &'input ChartPaths<'input>,
}

/// The chart of a surface on which one unit of `v` is one unit of length.
#[derive(Clone, Copy)]
struct LengthChart {
    u_length: f64,
    periodic: bool,
}

impl LengthChart {
    fn of(surface: &SurfaceGeometry) -> Option<Self> {
        match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => Some(Self {
                u_length: 1.0,
                periodic: false,
            }),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder)) => Some(Self {
                u_length: cylinder.radius().get(),
                periodic: true,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Span {
    min: f64,
    max: f64,
}

impl Span {
    fn of(values: impl Iterator<Item = f64>) -> Self {
        values.fold(
            Self {
                min: f64::INFINITY,
                max: f64::NEG_INFINITY,
            },
            |span, value| Self {
                min: span.min.min(value),
                max: span.max.max(value),
            },
        )
    }

    fn shifted(self, shift: f64) -> Self {
        Self {
            min: self.min + shift,
            max: self.max + shift,
        }
    }

    fn is_apart_from(self, other: Self, margin: f64) -> bool {
        self.max + margin < other.min || other.max + margin < self.min
    }
}

struct LoopExtent {
    u: Span,
    v: Span,
}

impl LoopExtent {
    fn is_apart_from(&self, other: &Self, chart: LengthChart, margin: f64) -> bool {
        if self.v.is_apart_from(other.v, margin) {
            return true;
        }
        let margin = margin / chart.u_length;
        if !chart.periodic {
            return self.u.is_apart_from(other.u, margin);
        }
        let near = nearest_turn(other.u.min, self.u.min, TAU) - other.u.min;
        [near - TAU, near, near + TAU]
            .into_iter()
            .all(|shift| self.u.is_apart_from(other.u.shifted(shift), margin))
    }
}

fn stored_paths(scan: &ContainerScan, face: &StatedFace<'_>, curve_id: u32) -> Vec<ChartPath> {
    if scan.surfaces.withholds_curve_charts(curve_id)
        || scan
            .curves
            .ambiguous_two_chart_curve_ids
            .contains(&curve_id)
    {
        return Vec::new();
    }
    let sampled: Vec<ChartPath> = face
        .chart_paths
        .of(curve_id)
        .iter()
        .filter_map(|record| {
            let on_face = record.faces.map(|id| id == face.face_id);
            let path = |second: bool| -> ChartPath {
                record
                    .samples
                    .iter()
                    .map(|[first, last]| if second { *last } else { *first })
                    .collect()
            };
            match on_face {
                [true, false] => Some(path(false)),
                [false, true] => Some(path(true)),
                _ => None,
            }
        })
        .collect();
    if !sampled.is_empty() {
        return sampled;
    }
    face.native_pcurves
        .get(&(curve_id, face.face_id))
        .into_iter()
        .flatten()
        .map(|(endpoints, _)| endpoints.to_vec())
        .collect()
}

fn model_point(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    [u, v]: [f64; 2],
) -> Result<Option<Point3>, CodecError> {
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, u, v),
        )?)?
        .map(cadmpeg_ir::scalar::FinitePoint3::get),
    )
}

/// The only stored path between `ends`, in their order. A path that ends within
/// `accuracy` of them in both orders runs in its stored direction.
fn traversed_path(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    paths: Vec<ChartPath>,
    [start, end]: [Point3; 2],
    accuracy: f64,
    stored_reversed: Option<bool>,
) -> Result<Option<ChartPath>, CodecError> {
    let Some(mut path) = cadmpeg_core::decode::exactly_one(paths.into_iter()) else {
        return Ok(None);
    };
    let (Some(&first), Some(&last)) = (path.first(), path.last()) else {
        return Ok(None);
    };
    let (Some(first), Some(last)) = (
        model_point(ctx, surface, first)?,
        model_point(ctx, surface, last)?,
    ) else {
        return Ok(None);
    };
    let joins =
        |from: Point3, to: Point3| from.distance(start) <= accuracy && to.distance(end) <= accuracy;
    let reversed = match (joins(first, last), joins(last, first)) {
        (true, false) => Some(false),
        (false, true) => Some(true),
        (true, true) => stored_reversed,
        (false, false) => None,
    };
    let Some(reversed) = reversed else {
        return Ok(None);
    };
    if reversed {
        path.reverse();
    }
    Ok(Some(path))
}

/// The oriented stored paths of every edge of `lp`, each confirmed within
/// `accuracy` of its solved endpoints.
fn loop_edges(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    face: &StatedFace<'_>,
    lp: &Loop,
    accuracy: f64,
) -> Result<Option<Vec<ChartPath>>, CodecError> {
    let mut edges = Vec::new();
    if edges.try_reserve_exact(lp.half_edges().len()).is_err() {
        return Ok(None);
    }
    for half_edge in lp.half_edges() {
        let ends = face.incidence.get(half_edge).and_then(|binding| {
            let start = face.solved_vertices.get(&binding.start_vertex_id.get())?;
            let end = face.solved_vertices.get(&binding.end_vertex_id?.get())?;
            Some([start, end].map(|point| Point3::from(*point)))
        });
        let Some(ends) = ends else {
            return Ok(None);
        };
        let paths = stored_paths(scan, face, half_edge.curve_id);
        let stored_reversed = exactly_one(
            scan.curves
                .joined_topology_rows()
                .filter(|row| row.id == half_edge.curve_id),
        )
        .and_then(CurveTopologyRow::paths_run_reversed)
        .map(|reversed| reversed != (half_edge.side == Side::One));
        let Some(edge) = traversed_path(ctx, face.surface, paths, ends, accuracy, stored_reversed)?
        else {
            return Ok(None);
        };
        edges.push(edge);
    }
    Ok(Some(edges))
}

/// The chart extent of a loop that closes without a turn round the surface.
fn loop_extent(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    face: &StatedFace<'_>,
    chart: LengthChart,
    lp: &Loop,
    accuracy: f64,
) -> Result<Option<LoopExtent>, CodecError> {
    let Some(edges) = loop_edges(ctx, scan, face, lp, accuracy)? else {
        return Ok(None);
    };
    let mut path = ChartPath::new();
    for edge in edges {
        let shift = match (path.last(), edge.first()) {
            (Some([previous, _]), Some([next, _])) if chart.periodic => {
                nearest_turn(*next, *previous, TAU) - next
            }
            _ => 0.0,
        };
        path.extend(edge.into_iter().map(|[u, v]| [u + shift, v]));
    }
    let (Some([first, _]), Some([last, _])) = (path.first(), path.last()) else {
        return Ok(None);
    };
    if (chart.periodic && (last - first).abs() > PI) || !valid_parameter_polygon(&path) {
        return Ok(None);
    }
    Ok(Some(LoopExtent {
        u: Span::of(path.iter().map(|[u, _]| *u)),
        v: Span::of(path.iter().map(|[_, v]| *v)),
    }))
}

fn separate_nonperiodic_nurbs_regions<'a>(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    face: &StatedFace<'_>,
    loops: &[&'a Loop],
    accuracy: f64,
) -> Result<Option<Vec<Vec<&'a Loop>>>, CodecError> {
    if !matches!(
        face.surface,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ) || super::surface_periods(face.surface) != [None, None]
    {
        return Ok(None);
    }
    let mut polygons = Vec::new();
    if polygons.try_reserve_exact(loops.len()).is_err() {
        return Ok(None);
    }
    for lp in loops {
        let Some(edges) = loop_edges(ctx, scan, face, lp, accuracy)? else {
            return Ok(None);
        };
        let mut polygon = ChartPath::new();
        for edge in edges {
            let Some((_, rest)) = edge.split_last() else {
                return Ok(None);
            };
            if rest.is_empty() {
                return Ok(None);
            }
            polygon.extend_from_slice(rest);
        }
        if !valid_parameter_polygon(&polygon) || !super::regions::simple_polygon(&polygon) {
            return Ok(None);
        }
        polygons.push(polygon);
    }
    let Some(groups) =
        super::regions::group_polygons(&polygons, super::regions::PolygonGroupMode::DisjointOnly)
    else {
        return Ok(None);
    };
    let mut regions: Vec<Vec<&'a Loop>> = groups
        .into_iter()
        .map(|group| group.into_iter().map(|index| loops[index]).collect())
        .collect();
    regions.sort_by_key(|region| {
        region
            .first()
            .and_then(|lp| lp.half_edges().first().copied())
    });
    Ok(Some(regions))
}

/// One region for each loop of a plane, cylinder, or non-periodic NURBS face,
/// where the stated accuracy confirms every stored loop path and keeps all
/// loops apart.
pub(super) fn separate_regions<'a>(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    face: &StatedFace<'_>,
    loops: &[&'a Loop],
) -> Result<Option<Vec<Vec<&'a Loop>>>, CodecError> {
    let Some(accuracy) = scan.framing.model_accuracy else {
        return Ok(None);
    };
    if loops.len() < 2 {
        return Ok(None);
    }
    let accuracy = accuracy.get();
    let Some(chart) = LengthChart::of(face.surface) else {
        return separate_nonperiodic_nurbs_regions(ctx, scan, face, loops, accuracy);
    };
    let mut extents: Vec<LoopExtent> = Vec::new();
    for lp in loops {
        let Some(extent) = loop_extent(ctx, scan, face, chart, lp, accuracy)? else {
            return Ok(None);
        };
        if !extents
            .iter()
            .all(|other| extent.is_apart_from(other, chart, 2.0 * accuracy))
        {
            return Ok(None);
        }
        extents.push(extent);
    }
    let mut regions: Vec<_> = loops.iter().map(|lp| vec![*lp]).collect();
    regions.sort_by_key(|region| {
        region
            .first()
            .and_then(|lp| lp.half_edges().first().copied())
    });
    Ok(Some(regions))
}
