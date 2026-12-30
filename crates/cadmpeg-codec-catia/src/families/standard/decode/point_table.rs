// SPDX-License-Identifier: Apache-2.0
//! The counted rows of a standard spine and the visualization-point table that
//! gives the coordinates of their handles.
//!
//! A position is one distinct coordinate of the counted vertex table. Several
//! stored vertices can share one position.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

use super::edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE;
use crate::families::standard::fbb;
use crate::families::standard::topology::EdgeRow;
use crate::mesh_boundary::boundary_cycles;
use crate::visualization_table::VisualizationTable;

pub(super) const RELAXED_POSITION_TOLERANCE: f64 = 1.5e-2;

pub(super) type PointBits = [u32; 3];

pub(super) struct SpineRows {
    pub(super) edge_rows: Vec<EdgeRow>,
    pub(super) vertex_points: Vec<FinitePoint3>,
    pub(super) points: Vec<PointBits>,
    pub(super) cycles: Vec<Vec<Vec<u32>>>,
    pub(super) empty_trims: usize,
}

impl SpineRows {
    pub(super) fn read(ctx: &DecodeContext<'_>, spine: &[u8]) -> Result<Option<Self>, CodecError> {
        let Some(run) = fbb::selected_standard_run(ctx, spine)? else {
            return Ok(None);
        };
        Ok((|| {
            let tables = fbb::parse_edge_tables(spine, run.after_faces())?;
            let vertex_points = tables.vertices(spine)?;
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
                .map(|trim| boundary_cycles(trim.packet.triangles()).unwrap_or_default())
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

pub(super) struct StoredPositions {
    pub(super) vertices: Vec<Vec<usize>>,
    by_point: HashMap<PointBits, usize>,
    grid: PointGrid<[f64; 3], 3>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selection {
    WithinTolerance(usize),
    Relaxed(usize),
}

impl StoredPositions {
    pub(super) fn new(points: &[PointBits]) -> Self {
        let mut stored = Self {
            vertices: Vec::new(),
            by_point: HashMap::new(),
            grid: PointGrid::new(RELAXED_POSITION_TOLERANCE),
        };
        for (vertex, point) in points.iter().enumerate() {
            let next = stored.vertices.len();
            let position = *stored.by_point.entry(*point).or_insert(next);
            if position == next {
                stored.grid.push(coordinates(*point));
                stored.vertices.push(Vec::new());
            }
            stored.vertices[position].push(vertex);
        }
        stored
    }

    fn near(&self, point: PointBits) -> Option<Selection> {
        let close = self
            .grid
            .nearby(coordinates(point))
            .map(|(position, distance)| (position, distance <= STANDARD_SURFACE_POINT_TOLERANCE))
            .collect::<Vec<_>>();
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

pub(super) struct BoundTable<'a> {
    pub(super) table: &'a VisualizationTable,
    position_by_entry: HashMap<PointBits, usize>,
    pub(super) ends: Vec<[usize; 2]>,
    pub(super) relaxed_positions: usize,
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
            unselected_positions: positions.vertices.len().checked_sub(selected.len())?,
        })
    }

    fn entry(&self, handle: u32) -> Option<PointBits> {
        self.table.row_bits(handle)
    }

    fn position(&self, handle: u32) -> Option<usize> {
        self.position_by_entry.get(&self.entry(handle)?).copied()
    }

    fn interior_entry(&self, handle: u32) -> Option<PointBits> {
        self.entry(handle)
            .filter(|entry| !self.position_by_entry.contains_key(entry))
    }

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

    pub(super) fn runs(&self, cycle: &[u32]) -> Vec<TrimRun> {
        let places = self.passed_positions(cycle);
        let next = places.iter().cycle().skip(1);
        places
            .iter()
            .zip(next)
            .map(|(&(first, start), &(last, end))| {
                let (between, wrapped) = if last > first {
                    let between = cycle
                        .get(..last)
                        .and_then(|prefix| prefix.get(first..))
                        .and_then(|slice| slice.get(1..))
                        .unwrap_or(&[]);
                    (between, &cycle[..0])
                } else {
                    let between = cycle
                        .get(first..)
                        .and_then(|slice| slice.get(1..))
                        .unwrap_or(&[]);
                    let wrapped = cycle.get(..last).unwrap_or(&[]);
                    (between, wrapped)
                };
                TrimRun {
                    ends: [start, end],
                    interior: self.interior(between.iter().chain(wrapped)),
                }
            })
            .collect()
    }

    pub(super) fn interior<'h>(&self, handles: impl Iterator<Item = &'h u32>) -> Vec<PointBits> {
        handles
            .filter_map(|handle| self.interior_entry(*handle))
            .collect()
    }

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

pub(super) struct TrimRun {
    pub(super) ends: [usize; 2],
    pub(super) interior: Vec<PointBits>,
}

#[cfg(test)]
mod tests {
    use super::{BoundTable, PointBits, SpineRows, StoredPositions};
    use crate::visualization_table::VisualizationTable;

    fn bits(point: [f32; 3]) -> PointBits {
        point.map(f32::to_bits)
    }

    fn on_line(index: u8) -> PointBits {
        bits([f32::from(index), 0.0, 0.0])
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
