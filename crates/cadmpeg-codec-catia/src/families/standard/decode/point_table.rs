// SPDX-License-Identifier: Apache-2.0
//! The counted rows of a standard spine and the visualization-point table that
//! gives the coordinates of their handles.
//!
//! A position is one distinct coordinate of the counted vertex table. Several
//! stored vertices can share one position.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::convert::{f32_from_f64, truncate_f64_to_i64};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

use super::edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE;
use crate::families::standard::fbb;
use crate::families::standard::topology::EdgeRow;
use crate::visualization_table::VisualizationTable;

/// The largest distance from a table entry to the one position it selects when
/// no position is within the incidence tolerance.
pub(super) const RELAXED_POSITION_TOLERANCE: f64 = 1.5e-2;

/// The binary32 bits of one stored coordinate.
pub(super) type PointBits = [u32; 3];

/// The counted rows of a standard spine and the handle cycles of its trims.
pub(super) struct SpineRows {
    pub(super) edge_rows: Vec<EdgeRow>,
    pub(super) vertex_points: Vec<FinitePoint3>,
    /// The stored coordinate of each vertex.
    pub(super) points: Vec<PointBits>,
    /// The boundary cycles of the trim packet of each face.
    pub(super) cycles: Vec<Vec<Vec<u32>>>,
    /// Faces whose trim packet is empty.
    pub(super) empty_trims: usize,
}

impl SpineRows {
    pub(super) fn read(ctx: &DecodeContext<'_>, spine: &[u8]) -> Result<Option<Self>, CodecError> {
        let Some(run) = fbb::selected_standard_run(ctx, spine)? else {
            return Ok(None);
        };
        Ok((|| {
            let tables = fbb::parse_edge_tables(spine, run.after_faces())?;
            let vertex_points = fbb::parse_vertex_table(spine, tables.vertex_table)?;
            let trims = fbb::parse_trim_chain(
                spine,
                run.face_start(),
                run.face_count(),
                tables.handle_width,
            )?;
            let points = vertex_points
                .iter()
                .map(|point| {
                    let [x, y, z] = <[f64; 3]>::from(point.get()).map(f32_from_f64);
                    Some([x?.to_bits(), y?.to_bits(), z?.to_bits()])
                })
                .collect::<Option<Vec<_>>>()?;
            let cycles = trims
                .iter()
                .map(|trim| fbb::boundary_cycles(trim.packet.triangles()).unwrap_or_default())
                .collect();
            let empty_trims = trims
                .iter()
                .filter(|trim| trim.packet.handles().is_empty())
                .count();
            Some(Self {
                edge_rows: tables.rows,
                vertex_points,
                points,
                cycles,
                empty_trims,
            })
        })())
    }
}

/// The distinct coordinates of a vertex table and the vertices at each.
pub(super) struct StoredPositions {
    points: Vec<PointBits>,
    pub(super) vertices: Vec<Vec<usize>>,
    by_point: HashMap<PointBits, usize>,
    /// The positions in each cell of a grid with the relaxed tolerance as its
    /// pitch.
    grid: HashMap<[i64; 3], Vec<usize>>,
}

/// How a table entry selects a stored position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    WithinTolerance(usize),
    Relaxed(usize),
}

impl StoredPositions {
    pub(super) fn new(points: &[PointBits]) -> Self {
        let mut stored = Self {
            points: Vec::new(),
            vertices: Vec::new(),
            by_point: HashMap::new(),
            grid: HashMap::new(),
        };
        for (vertex, point) in points.iter().enumerate() {
            let position = *stored.by_point.entry(*point).or_insert(stored.points.len());
            if position == stored.points.len() {
                stored.points.push(*point);
                stored.vertices.push(Vec::new());
                if let Some(cell) = grid_cell(coordinates(*point)) {
                    stored.grid.entry(cell).or_default().push(position);
                }
            }
            stored.vertices[position].push(vertex);
        }
        stored
    }

    /// The one position within the incidence tolerance of `point`, or else the
    /// one within the relaxed tolerance.
    fn near(&self, point: PointBits) -> Option<Selection> {
        let [x, y, z] = coordinates(point);
        let cell = grid_cell([x, y, z])?;
        let mut close = Vec::new();
        for index in 0..27 {
            let step = [index / 9 - 1, index / 3 % 3 - 1, index % 3 - 1];
            let near = [
                cell[0].checked_add(step[0])?,
                cell[1].checked_add(step[1])?,
                cell[2].checked_add(step[2])?,
            ];
            for &position in self.grid.get(&near).into_iter().flatten() {
                let [sx, sy, sz] = coordinates(self.points[position]);
                let distance = (x - sx).hypot(y - sy).hypot(z - sz);
                if distance <= RELAXED_POSITION_TOLERANCE {
                    close.push((position, distance <= STANDARD_SURFACE_POINT_TOLERANCE));
                }
            }
        }
        let mut within = close.iter().filter(|(_, within)| *within);
        match (within.next(), within.next(), close.as_slice()) {
            (Some((position, _)), None, _) => Some(Selection::WithinTolerance(*position)),
            (None, _, [(position, _)]) => Some(Selection::Relaxed(*position)),
            _ => None,
        }
    }
}

fn coordinates(point: PointBits) -> [f64; 3] {
    point.map(|bits| f64::from(f32::from_bits(bits)))
}

fn grid_cell(point: [f64; 3]) -> Option<[i64; 3]> {
    let [x, y, z] =
        point.map(|value| truncate_f64_to_i64((value / RELAXED_POSITION_TOLERANCE).floor()));
    Some([x?, y?, z?])
}

/// One point table whose terminal-handle entries all select a position.
pub(super) struct BoundTable<'a> {
    pub(super) table: &'a VisualizationTable,
    position_by_entry: HashMap<PointBits, usize>,
    /// The positions of the first and the last handle of each edge row.
    pub(super) ends: Vec<[usize; 2]>,
    pub(super) relaxed_positions: usize,
    /// Positions that no terminal handle selects.
    pub(super) unselected_positions: usize,
}

impl<'a> BoundTable<'a> {
    pub(super) fn bind(
        table: &'a VisualizationTable,
        spine: &SpineRows,
        positions: &StoredPositions,
    ) -> Option<Self> {
        let mut position_by_entry = positions.by_point.clone();
        let mut relaxed = HashSet::new();
        let mut selected = HashSet::new();
        let mut ends = Vec::with_capacity(spine.edge_rows.len());
        for row in &spine.edge_rows {
            let mut pair = [0; 2];
            for (end, handle) in pair.iter_mut().zip([row.first()?, row.last()?]) {
                let entry = table.row_bits(*handle)?;
                *end = if let Some(position) = position_by_entry.get(&entry) {
                    *position
                } else {
                    let position = match positions.near(entry)? {
                        Selection::WithinTolerance(position) => position,
                        Selection::Relaxed(position) => {
                            relaxed.insert(position);
                            position
                        }
                    };
                    position_by_entry.insert(entry, position);
                    position
                };
                selected.insert(*end);
            }
            ends.push(pair);
        }
        Some(Self {
            table,
            position_by_entry,
            ends,
            relaxed_positions: relaxed.len(),
            unselected_positions: positions.points.len() - selected.len(),
        })
    }

    fn entry(&self, handle: u32) -> Option<PointBits> {
        self.table.row_bits(handle)
    }

    fn position(&self, handle: u32) -> Option<usize> {
        self.position_by_entry.get(&self.entry(handle)?).copied()
    }

    /// The entry of a handle that holds no stored position.
    fn interior_entry(&self, handle: u32) -> Option<PointBits> {
        self.entry(handle)
            .filter(|entry| !self.position_by_entry.contains_key(entry))
    }

    /// The places in `cycle` that hold a stored position. Consecutive handles
    /// at one position are one place.
    fn passed_positions(&self, cycle: &[u32]) -> Vec<(usize, usize)> {
        let mut previous = cycle.last().and_then(|handle| self.position(*handle));
        let mut places = Vec::new();
        for (place, handle) in cycle.iter().enumerate() {
            let here = self.position(*handle);
            if let Some(here) = here {
                if previous != Some(here) || cycle.len() == 1 {
                    places.push((place, here));
                }
            }
            previous = here;
        }
        places
    }

    /// The runs of `cycle` between successive positions.
    pub(super) fn runs(&self, cycle: &[u32]) -> Vec<TrimRun> {
        let places = self.passed_positions(cycle);
        let next = places.iter().cycle().skip(1);
        places
            .iter()
            .zip(next)
            .map(|(&(first, start), &(last, end))| {
                let (between, wrapped) = if last > first {
                    (&cycle[first + 1..last], &cycle[..0])
                } else {
                    (&cycle[first + 1..], &cycle[..last])
                };
                TrimRun {
                    ends: [start, end],
                    interior: self.interior(between.iter().chain(wrapped)),
                }
            })
            .collect()
    }

    /// The entries of `handles` that hold no stored position.
    pub(super) fn interior<'h>(&self, handles: impl Iterator<Item = &'h u32>) -> Vec<PointBits> {
        handles
            .filter_map(|handle| self.interior_entry(*handle))
            .collect()
    }

    /// The points between the first and the last handle of each edge row.
    pub(super) fn samples(&self, rows: &[EdgeRow]) -> Vec<Option<Vec<Point3>>> {
        rows.iter()
            .map(|row| {
                let between = row.get(1..row.len().checked_sub(1)?)?;
                between
                    .iter()
                    .map(|handle| {
                        let [x, y, z] = coordinates(self.entry(*handle)?);
                        Some(Point3::new(x, y, z))
                    })
                    .collect()
            })
            .collect()
    }
}

pub(super) fn unordered([left, right]: [usize; 2]) -> [usize; 2] {
    [left.min(right), left.max(right)]
}

/// One part of a directed trim cycle between two successive positions.
pub(super) struct TrimRun {
    pub(super) ends: [usize; 2],
    /// The entries between the ends.
    pub(super) interior: Vec<PointBits>,
}

#[cfg(test)]
mod tests {
    use super::{BoundTable, PointBits, Selection, SpineRows, StoredPositions};
    use crate::visualization_table::VisualizationTable;

    fn bits(point: [f32; 3]) -> PointBits {
        point.map(f32::to_bits)
    }

    /// Point `index` on a line with unit spacing.
    fn on_line(index: u8) -> PointBits {
        bits([f32::from(index), 0.0, 0.0])
    }

    #[test]
    fn a_table_entry_selects_the_one_stored_coordinate_within_tolerance() {
        let stored = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.012, 0.0, 0.0]].map(bits);
        let positions = StoredPositions::new(&stored);
        let near = |x: f32| positions.near(bits([x, 0.0, 0.0]));
        assert_eq!(near(0.0005), Some(Selection::WithinTolerance(0)));
        assert_eq!(near(0.01), Some(Selection::Relaxed(0)));
        assert_eq!(near(0.02), None);
        assert_eq!(near(1.0005), Some(Selection::WithinTolerance(1)));
        assert_eq!(near(1.006), None);
    }

    #[test]
    fn a_table_that_leaves_a_stored_coordinate_unselected_is_not_selected() {
        let points = [0, 1, 2].map(on_line);
        let spine = SpineRows {
            edge_rows: vec![vec![0, 1], vec![1, 0]],
            vertex_points: Vec::new(),
            points: points.to_vec(),
            cycles: Vec::new(),
            empty_trims: 0,
        };
        let positions = StoredPositions::new(&points);
        let table = VisualizationTable::of_row_bits(&points);
        let bound = BoundTable::bind(&table, &spine, &positions).expect("bound table");
        assert_eq!(bound.unselected_positions, 1);
    }

    #[test]
    fn the_samples_of_a_row_lie_between_handles_that_only_select_a_position() {
        let points = [0, 1].map(on_line);
        let rows = vec![vec![0, 1, 2], vec![2, 0]];
        let spine = SpineRows {
            edge_rows: rows.clone(),
            vertex_points: Vec::new(),
            points: points.to_vec(),
            cycles: Vec::new(),
            empty_trims: 0,
        };
        let positions = StoredPositions::new(&points);
        let table = VisualizationTable::of_row_bits(&[
            bits([0.0005, 0.0, 0.0]),
            bits([0.5, 0.25, 0.0]),
            on_line(1),
        ]);
        let bound = BoundTable::bind(&table, &spine, &positions).expect("bound table");
        assert_eq!(
            bound.samples(&rows),
            [
                Some(vec![cadmpeg_ir::math::Point3::new(0.5, 0.25, 0.0)]),
                Some(Vec::new())
            ]
        );
    }
}
