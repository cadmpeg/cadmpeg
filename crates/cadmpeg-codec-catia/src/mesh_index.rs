// SPDX-License-Identifier: Apache-2.0
//! The points of a display mesh, found by place.

use std::borrow::Cow;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::Tessellation;

use crate::surface_distance::vertex_rounding;

pub(crate) const INCIDENCE_MM: f64 = 1.0e-3;
pub(crate) const INDEX_CELL_MM: f64 = 1.0;

/// How far a display vertex can lie from the stored point that it shows: the
/// incidence tolerance, and the rounding of display coordinates to binary32.
pub(crate) fn corner_reach(point: Point3) -> f64 {
    (INCIDENCE_MM + vertex_rounding(point)).min(INDEX_CELL_MM)
}

pub(crate) fn mesh_points(mesh: &Tessellation) -> Vec<Point3> {
    let vertices = mesh.vertices().into_iter();
    vertices.map(FinitePoint3::get).collect()
}

pub(crate) struct MeshIndex<'a> {
    points: Cow<'a, [Point3]>,
    cells: Vec<((i64, i64, i64), usize)>,
}

impl<'a> MeshIndex<'a> {
    pub(crate) fn new(points: impl Into<Cow<'a, [Point3]>>) -> Self {
        let points = points.into();
        let mut cells = points
            .iter()
            .enumerate()
            .map(|(index, &point)| (cell_of(point), index))
            .collect::<Vec<_>>();
        cells.sort_unstable();
        Self { points, cells }
    }

    pub(crate) fn point(&self, at: usize) -> Point3 {
        self.points[at]
    }

    /// The display vertices that can show the stored corner `point`.
    pub(crate) fn corner_sites(&self, point: Point3) -> Vec<usize> {
        self.within(point, corner_reach(point))
    }

    fn within(&self, query: Point3, radius: f64) -> Vec<usize> {
        self.around(query, radius)
            .filter(|&at| self.points[at].distance(query) <= radius)
            .collect()
    }

    pub(crate) fn around(&self, query: Point3, radius: f64) -> impl Iterator<Item = usize> + '_ {
        let (low, high) = (
            cell_of(Point3::new(
                query.x - radius,
                query.y - radius,
                query.z - radius,
            )),
            cell_of(Point3::new(
                query.x + radius,
                query.y + radius,
                query.z + radius,
            )),
        );
        (low.0..=high.0)
            .flat_map(move |x| (low.1..=high.1).map(move |y| (x, y)))
            .flat_map(move |(x, y)| (low.2..=high.2).map(move |z| (x, y, z)))
            .flat_map(|cell| {
                let first = self.cells.partition_point(|(key, _)| *key < cell);
                let sites = self.cells[first..].iter();
                sites
                    .take_while(move |(key, _)| *key == cell)
                    .map(|&(_, at)| at)
            })
    }
}

fn cell_of(point: Point3) -> (i64, i64, i64) {
    (
        cell_coord(point.x),
        cell_coord(point.y),
        cell_coord(point.z),
    )
}

fn cell_coord(value: f64) -> i64 {
    cadmpeg_core::convert::truncate_f64_to_i64((value / INDEX_CELL_MM).floor()).unwrap_or(0)
}
