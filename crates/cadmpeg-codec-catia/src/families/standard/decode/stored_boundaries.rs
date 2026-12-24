// SPDX-License-Identifier: Apache-2.0
//! Face boundaries read from the stored edge rows, the visualization-point
//! table, and the directed display boundaries.
//!
//! The positions that the terminal handles of the edge rows select divide each
//! display boundary into runs. A run between two positions is one use of the
//! edge row with the same ends and the same points between them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::BodyKind;

use super::point_table::{unordered, BoundTable, PointBits, SpineRows, StoredPositions};
use crate::families::standard::topology::StandardTopology;
use crate::solve::union_find::UnionFind;
use crate::visualization_table::VisualizationTables;

/// Steps of the row-closing search for each face, row, and row point.
// resource-cap: MAX_CLOSING_STEPS_PER_ITEM = 4
const MAX_CLOSING_STEPS_PER_ITEM: usize = 64;

/// The boundaries of one face run.
pub(crate) struct StoredBoundaries {
    pub(super) topology: StandardTopology,
    /// The two owner faces of each edge row, with the repeated slots that the
    /// boundaries fill.
    pub(super) owners: Vec<[usize; 2]>,
    pub(super) body_kind: BodyKind,
    /// The points between the ends of each edge row, from the table that gives
    /// the boundaries.
    pub(super) edge_samples: Vec<Option<Vec<Point3>>>,
    pub(super) assumptions: BoundaryAssumptions,
}

/// How many parts of the boundaries do not follow from the stored rows alone.
pub(super) struct BoundaryAssumptions {
    /// Faces whose rows and display boundary do not close. They have no
    /// boundary in the topology.
    pub(super) open_faces: usize,
    /// Runs that took the only row between their ends, against the points
    /// between them.
    pub(super) inferred_runs: usize,
    /// Rows that repeat one owner face and take their second owner from a run
    /// with other points than theirs.
    pub(super) inferred_owners: usize,
    /// Stored vertices that share their coordinate with another stored vertex.
    pub(super) coincident_vertices: usize,
    /// Positions selected from outside the incidence tolerance.
    pub(super) relaxed_positions: usize,
    /// Faces whose trim packet is empty.
    pub(super) empty_trims: usize,
    /// Boundaries that close in both directions and that no stored use directs.
    pub(super) undirected_boundaries: usize,
}

impl StoredBoundaries {
    /// Reads the boundaries of the face run in `spine`. `owners` gives the two
    /// face references of each edge row.
    ///
    /// Returns `None` when no point table holds a stored position at both ends
    /// of every row, or a boundary does not close on its stored vertices.
    pub(crate) fn read(
        ctx: &DecodeContext<'_>,
        tables: &VisualizationTables,
        spine: &[u8],
        owners: &[[usize; 2]],
    ) -> Result<Option<Self>, CodecError> {
        let Some(spine) = SpineRows::read(ctx, spine)? else {
            return Ok(None);
        };
        let face_count = spine.cycles.len();
        if spine.edge_rows.len() != owners.len()
            || owners.iter().flatten().any(|face| *face >= face_count)
        {
            return Ok(None);
        }
        let positions = StoredPositions::new(&spine.points);
        let mut bound = Vec::<BoundTable<'_>>::new();
        for table in tables.tables() {
            if let Some(table) = BoundTable::bind(table, &spine, &positions) {
                if !bound.iter().any(|known| known.table.same_rows(table.table)) {
                    bound.push(table);
                }
            }
        }
        let Some(fewest) = bound.iter().map(|table| table.unselected_positions).min() else {
            return Ok(None);
        };
        let mut best = None::<(usize, RowUses, BoundTable<'_>)>;
        for table in bound {
            if table.unselected_positions != fewest {
                continue;
            }
            let uses = RowUses::read(&spine, &table, owners);
            let open = uses.open_faces();
            if best.as_ref().is_none_or(|(fewest, ..)| open < *fewest) {
                best = Some((open, uses, table));
            }
        }
        let Some((_, uses, table)) = best else {
            return Ok(None);
        };
        uses.into_boundaries(spine, &positions, &table)
    }
}

/// One part of a display boundary between two successive positions.
struct Run {
    face: usize,
    /// `None` for a cycle that passes no position.
    ends: Option<[usize; 2]>,
    interior: Vec<PointBits>,
    /// Equal for runs and rows through the same points in either direction.
    path: usize,
    /// The edge row the run is a use of, and whether it runs with the row.
    row: Option<(usize, Option<bool>)>,
}

/// One use of an edge row.
struct RowUse {
    face: usize,
    /// Whether the use runs with the row. `None` when the stored points of a
    /// closed row read the same in both directions.
    forward: Option<bool>,
}

/// One closed boundary as its edge rows and their directions.
type RowLoop = Vec<(usize, Option<bool>)>;

/// The uses that the display boundaries make of the edge rows.
struct RowUses {
    owners: Vec<[usize; 2]>,
    /// The positions at the ends of each row.
    ends: Vec<[usize; 2]>,
    /// The entries between the ends of each row.
    interiors: Vec<Vec<PointBits>>,
    /// The path of each row, as in [`Run::path`].
    paths: Vec<usize>,
    runs: Vec<Run>,
    /// The runs of each cycle of each face.
    cycles: Vec<Vec<Vec<usize>>>,
    uses: Vec<Vec<RowUse>>,
    /// The rows that name a face without a run of their own on it.
    unplaced: Vec<Vec<usize>>,
    /// The boundaries of the faces that their rows close.
    closed_by_rows: Vec<Option<Vec<RowLoop>>>,
    /// Whether the second run of a row that repeats one face passes the points
    /// of the row.
    second_run_through_points: Vec<bool>,
    inferred_runs: usize,
    undirected_boundaries: usize,
}

/// Numbers the point sequences that differ in both directions.
#[derive(Default)]
struct Paths(HashMap<Vec<PointBits>, usize>);

impl Paths {
    fn of(&mut self, interior: &[PointBits]) -> usize {
        let next = self.0.len();
        let path = if interior.iter().le(interior.iter().rev()) {
            interior.to_vec()
        } else {
            interior.iter().rev().copied().collect()
        };
        *self.0.entry(path).or_insert(next)
    }
}

impl RowUses {
    fn read(spine: &SpineRows, table: &BoundTable<'_>, owners: &[[usize; 2]]) -> Self {
        let mut paths = Paths::default();
        let mut runs = Vec::new();
        let mut cycles = Vec::with_capacity(spine.cycles.len());
        for (face, stored) in spine.cycles.iter().enumerate() {
            let mut face_cycles = Vec::with_capacity(stored.len());
            for cycle in stored {
                let first = runs.len();
                runs.extend(table.runs(cycle).into_iter().map(|run| Run {
                    face,
                    ends: Some(run.ends),
                    path: paths.of(&run.interior),
                    interior: run.interior,
                    row: None,
                }));
                if runs.len() == first {
                    let interior = table.interior(cycle.iter());
                    runs.push(Run {
                        face,
                        ends: None,
                        path: paths.of(&interior),
                        interior,
                        row: None,
                    });
                }
                face_cycles.push((first..runs.len()).collect());
            }
            cycles.push(face_cycles);
        }
        let interiors = spine
            .edge_rows
            .iter()
            .map(|row| table.interior(row.iter()))
            .collect::<Vec<_>>();
        let mut read = Self {
            owners: owners.to_vec(),
            ends: table.ends.clone(),
            paths: interiors.iter().map(|row| paths.of(row)).collect(),
            interiors,
            runs,
            uses: owners.iter().map(|_| Vec::new()).collect(),
            unplaced: cycles.iter().map(|_| Vec::new()).collect(),
            closed_by_rows: cycles.iter().map(|_| None).collect(),
            second_run_through_points: vec![false; owners.len()],
            cycles,
            inferred_runs: 0,
            undirected_boundaries: 0,
        };
        read.place_named_rows();
        read.place_repeated_owners();
        read.close_by_rows();
        read.place_further_uses();
        read
    }

    /// Assigns a run to each row on the faces the row names.
    fn place_named_rows(&mut self) {
        let mut runs_between = HashMap::<(usize, [usize; 2]), Vec<usize>>::new();
        for (index, run) in self.runs.iter().enumerate() {
            if let Some(ends) = run.ends {
                let key = (run.face, unordered(ends));
                runs_between.entry(key).or_default().push(index);
            }
        }
        let mut rows_between = BTreeMap::<(usize, [usize; 2]), Vec<usize>>::new();
        for (row, (&[left, right], ends)) in self.owners.iter().zip(&self.ends).enumerate() {
            let second = (right != left).then_some(right);
            for face in std::iter::once(left).chain(second) {
                let key = (face, unordered(*ends));
                rows_between.entry(key).or_default().push(row);
            }
        }
        for ((face, ends), rows) in rows_between {
            let runs = runs_between
                .get(&(face, ends))
                .map_or(&[][..], Vec::as_slice);
            let mut runs_through = HashMap::<usize, Vec<usize>>::new();
            for &run in runs {
                let path = self.runs[run].path;
                runs_through.entry(path).or_default().push(run);
            }
            let mut rows_through = HashMap::<usize, usize>::new();
            for &row in &rows {
                *rows_through.entry(self.paths[row]).or_default() += 1;
            }
            let mut unmatched = Vec::new();
            for &row in &rows {
                let path = self.paths[row];
                let matching = runs_through.get(&path).map_or(&[][..], Vec::as_slice);
                let has_twin = rows_through[&path] > 1;
                match *matching {
                    [] => unmatched.push(row),
                    [run] if !has_twin => self.place(run, row),
                    [first, second] if !has_twin && self.is_seam(row, first, second) => {
                        self.place(first, row);
                        self.place(second, row);
                    }
                    _ => self.unplaced[face].push(row),
                }
            }
            let mut open = runs.iter().filter(|run| self.runs[**run].row.is_none());
            match (&unmatched[..], open.next(), open.next()) {
                (&[row], Some(&run), None) => self.place(run, row),
                _ => self.unplaced[face].append(&mut unmatched),
            }
        }
    }

    /// Whether a row that repeats its owner takes both runs of that face.
    fn is_seam(&self, row: usize, first: usize, second: usize) -> bool {
        let [left, right] = self.owners[row];
        let closed = self.ends[row][0] == self.ends[row][1];
        left == right && (closed || self.runs[first].ends != self.runs[second].ends)
    }

    fn place(&mut self, run: usize, row: usize) {
        let forward = self.direction(run, row);
        let run = &mut self.runs[run];
        run.row = Some((row, forward));
        self.uses[row].push(RowUse {
            face: run.face,
            forward,
        });
    }

    /// Whether `run` goes from the first to the last end of `row`.
    fn direction(&self, run: usize, row: usize) -> Option<bool> {
        let run = &self.runs[run];
        let ends = self.ends[row];
        if ends[0] != ends[1] {
            return Some(run.ends == Some(ends));
        }
        let interior = &self.interiors[row];
        let along = run.interior == *interior;
        let against = run.interior.iter().eq(interior.iter().rev());
        match (along, against) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => PointOrder::of([&run.interior]).direction(interior),
        }
    }

    /// The direction of the only directed use of `row`.
    fn only_direction(&self, row: usize) -> Option<bool> {
        let mut directed = self.uses[row].iter().filter_map(|usage| usage.forward);
        match (directed.next(), directed.next()) {
            (Some(forward), None) => Some(forward),
            _ => None,
        }
    }

    /// Finds the second use of every row that repeats one owner face.
    ///
    /// The two uses of a row run in opposite directions. The second use is the
    /// one open run against the first, and a run through the points of the row
    /// is preferred.
    fn place_repeated_owners(&mut self) {
        let mut open = HashMap::<[usize; 2], BTreeSet<usize>>::new();
        let mut open_through = HashMap::<([usize; 2], usize), BTreeSet<usize>>::new();
        let none = BTreeSet::new();
        for (index, run) in self.runs.iter().enumerate() {
            if let (Some(ends), None) = (run.ends, run.row) {
                open.entry(ends).or_default().insert(index);
                let key = (ends, run.path);
                open_through.entry(key).or_default().insert(index);
            }
        }
        for row in 0..self.owners.len() {
            if self.owners[row][0] != self.owners[row][1] || self.uses[row].len() != 1 {
                continue;
            }
            let [start, end] = self.ends[row];
            let ends = match self.only_direction(row) {
                _ if start == end => [start, end],
                Some(true) => [end, start],
                Some(false) => [start, end],
                None => continue,
            };
            let candidates = open.get(&ends).unwrap_or(&none);
            let through = open_through.get(&(ends, self.paths[row])).unwrap_or(&none);
            let run = match (through.len(), candidates.len()) {
                (1, _) => {
                    self.second_run_through_points[row] = true;
                    through.first()
                }
                (0, 1) => candidates.first(),
                _ => None,
            };
            let Some(&run) = run else {
                continue;
            };
            if let Some(open) = open.get_mut(&ends) {
                open.remove(&run);
            }
            if let Some(open) = open_through.get_mut(&(ends, self.runs[run].path)) {
                open.remove(&run);
            }
            self.place(run, row);
        }
    }

    /// Closes the faces whose display boundary passes by a stored vertex.
    ///
    /// The rows of such a face that have no run join the ends of the runs that
    /// have one. A closed face directs the rows that it shares, so a face whose
    /// boundaries all have a stated direction closes before the others.
    fn close_by_rows(&mut self) {
        let points = self.interiors.iter().map(Vec::len).sum::<usize>();
        let items = points + self.interiors.len() + self.unplaced.len();
        let budget = WorkBudget::new(
            items
                .checked_mul(MAX_CLOSING_STEPS_PER_ITEM)
                .unwrap_or(items),
        );
        let mut waiting = BTreeMap::<usize, OpenFace>::new();
        let mut shared = HashMap::<usize, Vec<(usize, [usize; 2])>>::new();
        for face in 0..self.unplaced.len() {
            if self.unplaced[face].is_empty() {
                continue;
            }
            let Some(open) = self.open_face(face, &budget) else {
                continue;
            };
            for (row, place) in open.rows() {
                shared.entry(row).or_default().push((face, place));
            }
            waiting.insert(face, open);
        }
        let mut queue = waiting
            .iter()
            .filter_map(|(face, open)| Some((open.needs_direction()?, *face)))
            .collect::<BTreeSet<_>>();
        while let Some((_, face)) = queue.pop_first() {
            if !budget.charge() {
                return;
            }
            let Some(open) = waiting.remove(&face) else {
                continue;
            };
            let rows = std::mem::take(&mut self.unplaced[face]);
            self.close_face(face, open);
            for row in rows {
                for &(other, place) in shared.get(&row).into_iter().flatten() {
                    let Some(open) = waiting.get_mut(&other) else {
                        continue;
                    };
                    if !budget.charge() {
                        return;
                    }
                    if let Some(needs) = open.needs_direction() {
                        queue.remove(&(needs, other));
                    }
                    if let Some(forward) = self.only_direction(row) {
                        open.direct(place, !forward);
                    }
                    if let Some(needs) = open.needs_direction() {
                        queue.insert((needs, other));
                    }
                }
            }
        }
    }

    /// The boundaries that the placed runs and the unplaced rows of `face`
    /// join, or `None` when they do not close or the search stops.
    fn open_face(&self, face: usize, budget: &WorkBudget) -> Option<OpenFace> {
        let mut open_runs = Vec::new();
        let mut chains = Vec::new();
        let mut loops = Vec::new();
        for cycle in &self.cycles[face] {
            let Some(gap) = cycle.iter().position(|run| self.runs[*run].row.is_none()) else {
                loops.push(self.placed_rows(cycle));
                continue;
            };
            let mut part = Vec::new();
            for &run in cycle[gap..].iter().chain(&cycle[..gap]) {
                if self.runs[run].row.is_some() {
                    part.push(run);
                    continue;
                }
                open_runs.push(&self.runs[run].interior);
                chains.extend(self.placed_chain(&part));
                part.clear();
            }
            chains.extend(self.placed_chain(&part));
        }
        let order = PointOrder::of(open_runs);
        for &row in &self.unplaced[face] {
            let interior = &self.interiors[row];
            let forward = match self.only_direction(row) {
                Some(forward) => Some(!forward),
                None if budget.charge_by(order.lookups(interior)) => order.direction(interior),
                None => return None,
            };
            chains.push(RowChain {
                ends: self.ends[row],
                rows: ChainRows::Unplaced(row),
                forward,
            });
        }
        Some(OpenFace::new(loops, chain_cycles(chains)?))
    }

    /// Closes `face`. A boundary without a stated direction takes the direction
    /// of its first row.
    fn close_face(&mut self, face: usize, open: OpenFace) {
        let mut loops = open.loops;
        for cycle in open.cycles {
            let along = cycle.votes[1] >= cycle.votes[0];
            self.undirected_boundaries += usize::from(cycle.is_undirected());
            for link in &cycle.links {
                if let ChainRows::Unplaced(row) = link.chain.rows {
                    let forward = Some(link.along == along);
                    self.uses[row].push(RowUse { face, forward });
                }
            }
            loops.push(cycle.into_rows(along));
        }
        self.closed_by_rows[face] = Some(loops);
    }

    fn placed_rows(&self, runs: &[usize]) -> RowLoop {
        runs.iter().filter_map(|run| self.runs[*run].row).collect()
    }

    /// The chain of successive placed runs.
    fn placed_chain(&self, runs: &[usize]) -> Option<RowChain> {
        let start = self.runs[*runs.first()?].ends?[0];
        let end = self.runs[*runs.last()?].ends?[1];
        Some(RowChain {
            ends: [start, end],
            rows: ChainRows::Placed(self.placed_rows(runs)),
            forward: Some(true),
        })
    }

    /// Reads every remaining run as a further use of the row it follows.
    ///
    /// Two parts of a body that touch along an edge share one row, and the row
    /// names the faces of one part only.
    fn place_further_uses(&mut self) {
        let mut rows_between = HashMap::<[usize; 2], Vec<usize>>::new();
        let mut rows_through = HashMap::<([usize; 2], usize), Vec<usize>>::new();
        for (row, (ends, path)) in self.ends.iter().zip(&self.paths).enumerate() {
            let ends = unordered(*ends);
            rows_between.entry(ends).or_default().push(row);
            rows_through.entry((ends, *path)).or_default().push(row);
        }
        for index in 0..self.runs.len() {
            let run = &self.runs[index];
            let (Some(ends), None) = (run.ends, run.row) else {
                continue;
            };
            if self.closed_by_rows[run.face].is_some() || !self.unplaced[run.face].is_empty() {
                continue;
            }
            let ends = unordered(ends);
            let rows = rows_between.get(&ends).map(Vec::as_slice);
            let through = rows_through.get(&(ends, run.path)).map(Vec::as_slice);
            match (through, rows) {
                (Some(&[row]), _) => self.place(index, row),
                (None, Some(&[row])) => {
                    self.inferred_runs += 1;
                    self.place(index, row);
                }
                _ => {}
            }
        }
    }

    fn is_open(&self, face: usize) -> bool {
        !self.unplaced[face].is_empty()
            || (self.closed_by_rows[face].is_none()
                && self.cycles[face]
                    .iter()
                    .flatten()
                    .any(|run| self.runs[*run].row.is_none()))
    }

    fn open_faces(&self) -> usize {
        (0..self.cycles.len())
            .filter(|face| self.is_open(*face))
            .count()
    }

    fn into_boundaries(
        mut self,
        spine: SpineRows,
        positions: &StoredPositions,
        table: &BoundTable<'_>,
    ) -> Result<Option<StoredBoundaries>, CodecError> {
        let open = (0..self.cycles.len())
            .map(|face| self.is_open(face))
            .collect::<Vec<_>>();
        for uses in &mut self.uses {
            uses.retain(|usage| !open[usage.face]);
        }
        let mut inferred_owners = 0;
        let rows = self.owners.iter_mut().zip(&self.uses);
        for ((owners, uses), through) in rows.zip(&self.second_run_through_points) {
            let other = uses.iter().find(|usage| usage.face != owners[0]);
            if let (true, Some(other)) = (owners[0] == owners[1], other) {
                owners[1] = other.face;
                inferred_owners += usize::from(!through);
            }
        }
        let mut last_direction = self
            .uses
            .iter()
            .map(|uses| uses.iter().find_map(|usage| usage.forward))
            .collect::<Vec<_>>();
        let mut undirected_boundaries = self.undirected_boundaries;
        let mut faces = Vec::with_capacity(open.len());
        for (face, open) in open.iter().enumerate() {
            let loops = if *open {
                Vec::new()
            } else if let Some(loops) = self.closed_by_rows[face].take() {
                loops
            } else {
                self.cycles[face]
                    .iter()
                    .map(|cycle| self.placed_rows(cycle))
                    .collect()
            };
            let directed = loops.into_iter().map(|rows| {
                rows.into_iter()
                    .map(|(row, forward)| {
                        let forward = forward.unwrap_or_else(|| {
                            undirected_boundaries += usize::from(last_direction[row].is_none());
                            let forward = !last_direction[row].unwrap_or(false);
                            last_direction[row] = Some(forward);
                            forward
                        });
                        (row, !forward)
                    })
                    .collect::<Vec<_>>()
            });
            faces.push(directed.collect::<Vec<_>>());
        }
        let body_kind = self.body_kind(&faces, &open)?;
        let edge_vertices = split_shared_positions(&faces, &self.ends, positions)?;
        let edge_samples = table.samples(&spine.edge_rows);
        let topology = StandardTopology::new(&faces, edge_vertices, spine.vertex_points);
        Ok(topology.map(|topology| StoredBoundaries {
            topology,
            owners: self.owners,
            body_kind,
            edge_samples,
            assumptions: BoundaryAssumptions {
                open_faces: open.iter().filter(|open| **open).count(),
                inferred_runs: self.inferred_runs,
                inferred_owners,
                coincident_vertices: positions
                    .vertices
                    .iter()
                    .filter(|vertices| vertices.len() > 1)
                    .map(Vec::len)
                    .sum(),
                relaxed_positions: table.relaxed_positions,
                empty_trims: spine.empty_trims,
                undirected_boundaries,
            },
        }))
    }

    /// Classifies the body from the uses of each row.
    ///
    /// A row closes when it is used equally often in both directions. A face
    /// without a closed boundary counts as the use that its rows name.
    fn body_kind(
        &self,
        faces: &[Vec<Vec<(usize, bool)>>],
        open: &[bool],
    ) -> Result<BodyKind, CodecError> {
        let mut parts = UnionFind::new(faces.len());
        let mut directions = vec![[0usize; 2]; self.owners.len()];
        let mut first_face = vec![None; self.owners.len()];
        for (face, loops) in faces.iter().enumerate() {
            for &(row, reversed) in loops.iter().flatten() {
                directions[row][usize::from(reversed)] += 1;
                parts.union(face, *first_face[row].get_or_insert(face))?;
            }
        }
        let mut closes = BTreeMap::<usize, bool>::new();
        for (face, loops) in faces.iter().enumerate() {
            if loops.is_empty() && !open[face] {
                closes.insert(parts.find(face)?, false);
            }
        }
        for (row, [forward, reversed]) in directions.into_iter().enumerate() {
            let Some(face) = first_face[row] else {
                continue;
            };
            let [left, right] = self.owners[row];
            let unstated = usize::from(open[left]) + usize::from(left != right && open[right]);
            let excess = forward.abs_diff(reversed);
            let closed = excess <= unstated && (unstated - excess).is_multiple_of(2);
            *closes.entry(parts.find(face)?).or_insert(true) &= closed;
        }
        let bounded = closes.len();
        let closed = closes.values().filter(|closed| **closed).count();
        Ok(match closed {
            0 => BodyKind::Sheet,
            _ if closed == bounded => BodyKind::Solid,
            _ => BodyKind::General,
        })
    }
}

/// Successive rows on one face boundary.
struct RowChain {
    ends: [usize; 2],
    rows: ChainRows,
    /// Whether the boundary runs from the first to the last end. `None` when
    /// nothing states it.
    forward: Option<bool>,
}

enum ChainRows {
    /// Rows with a run on the face, from the first to the last end.
    Placed(RowLoop),
    /// One row without a run on the face.
    Unplaced(usize),
}

/// A chain in a cycle, and whether the cycle passes it from its first end.
struct Link {
    chain: RowChain,
    along: bool,
}

/// Chains that join at their ends into one closed boundary.
struct ChainCycle {
    links: Vec<Link>,
    /// The chains whose direction runs against and along the cycle.
    votes: [usize; 2],
}

impl ChainCycle {
    fn is_contradicted(&self) -> bool {
        self.votes[0] > 0 && self.votes[1] > 0
    }

    fn is_undirected(&self) -> bool {
        self.votes == [0, 0]
    }

    fn new(links: Vec<Link>) -> Self {
        let mut votes = [0; 2];
        for link in &links {
            if let Some(forward) = link.chain.forward {
                votes[usize::from(forward == link.along)] += 1;
            }
        }
        Self { links, votes }
    }

    /// The rows of the boundary along or against the cycle, from its first
    /// chain.
    fn into_rows(self, along: bool) -> RowLoop {
        let mut links = self.links;
        if !along {
            links[1..].reverse();
        }
        let mut rows = Vec::new();
        for link in links {
            match link.chain.rows {
                ChainRows::Placed(placed) => rows.extend(placed),
                ChainRows::Unplaced(row) => rows.push((row, Some(link.along == along))),
            }
        }
        rows
    }
}

/// A face that its placed runs and its unplaced rows close.
struct OpenFace {
    /// The boundaries whose runs all have a row.
    loops: Vec<RowLoop>,
    cycles: Vec<ChainCycle>,
    /// Cycles whose chains state both directions.
    contradicted: usize,
    /// Cycles whose chains state no direction.
    undirected: usize,
}

impl OpenFace {
    fn new(loops: Vec<RowLoop>, cycles: Vec<ChainCycle>) -> Self {
        Self {
            loops,
            contradicted: cycles
                .iter()
                .filter(|cycle| cycle.is_contradicted())
                .count(),
            undirected: cycles.iter().filter(|cycle| cycle.is_undirected()).count(),
            cycles,
        }
    }

    /// Each unplaced row, with its cycle and its link in that cycle.
    fn rows(&self) -> impl Iterator<Item = (usize, [usize; 2])> + '_ {
        self.cycles.iter().enumerate().flat_map(|(cycle, chains)| {
            let links = chains.links.iter().enumerate();
            links.filter_map(move |(place, link)| match link.chain.rows {
                ChainRows::Unplaced(row) => Some((row, [cycle, place])),
                ChainRows::Placed(_) => None,
            })
        })
    }

    /// Whether a cycle has no stated direction. `None` when the chains of one
    /// cycle disagree.
    fn needs_direction(&self) -> Option<bool> {
        (self.contradicted == 0).then_some(self.undirected > 0)
    }

    /// States the direction of the row at `place`.
    fn direct(&mut self, [cycle, link]: [usize; 2], forward: bool) {
        let cycle = &mut self.cycles[cycle];
        self.contradicted -= usize::from(cycle.is_contradicted());
        self.undirected -= usize::from(cycle.is_undirected());
        let link = &mut cycle.links[link];
        if let Some(stated) = link.chain.forward.replace(forward) {
            cycle.votes[usize::from(stated == link.along)] -= 1;
        }
        cycle.votes[usize::from(forward == link.along)] += 1;
        self.contradicted += usize::from(cycle.is_contradicted());
        self.undirected += usize::from(cycle.is_undirected());
    }
}

/// Joins chains at their ends into cycles.
///
/// Returns `None` unless exactly two chain ends meet at every position the
/// chains reach.
fn chain_cycles(chains: Vec<RowChain>) -> Option<Vec<ChainCycle>> {
    let mut meeting = HashMap::<usize, Vec<[usize; 2]>>::with_capacity(chains.len());
    for (index, chain) in chains.iter().enumerate() {
        for (end, position) in chain.ends.iter().enumerate() {
            meeting.entry(*position).or_default().push([index, end]);
        }
    }
    if meeting.values().any(|ends| ends.len() != 2) {
        return None;
    }
    let mut chains = chains.into_iter().map(Some).collect::<Vec<_>>();
    let mut cycles = Vec::new();
    for first in 0..chains.len() {
        let mut links = Vec::new();
        let [mut index, mut entered] = [first, 0];
        while let Some(chain) = chains[index].take() {
            let left = [index, 1 - entered];
            let next = meeting[&chain.ends[left[1]]]
                .iter()
                .find(|end| **end != left)?;
            links.push(Link {
                along: entered == 0,
                chain,
            });
            [index, entered] = *next;
        }
        if !links.is_empty() {
            cycles.push(ChainCycle::new(links));
        }
    }
    Some(cycles)
}

/// The first place of each point in each run of a set.
struct PointOrder(HashMap<PointBits, Vec<(usize, usize)>>);

impl PointOrder {
    fn of<'a>(runs: impl IntoIterator<Item = &'a Vec<PointBits>>) -> Self {
        let mut places = HashMap::<_, Vec<(usize, usize)>>::new();
        for (run, points) in runs.into_iter().enumerate() {
            for (place, point) in points.iter().enumerate() {
                let known = places.entry(*point).or_default();
                if known.last().is_none_or(|(last, _)| *last != run) {
                    known.push((run, place));
                }
            }
        }
        Self(places)
    }

    fn places(&self, point: &PointBits) -> &[(usize, usize)] {
        self.0.get(point).map_or(&[], Vec::as_slice)
    }

    /// The places that [`Self::direction`] reads for `row`.
    fn lookups(&self, row: &[PointBits]) -> usize {
        row.iter().map(|point| self.places(point).len()).sum()
    }

    /// The direction in which the runs pass the points of `row`. A run that
    /// shares points with the row in one order counts by their number.
    fn direction(&self, row: &[PointBits]) -> Option<bool> {
        let mut shared = BTreeMap::<usize, Vec<usize>>::new();
        for &(run, place) in row.iter().flat_map(|point| self.places(point)) {
            shared.entry(run).or_default().push(place);
        }
        let mut votes = [0usize; 2];
        for places in shared.values() {
            let steps = |forward: bool| {
                let in_order = |pair: &&[usize]| {
                    if forward {
                        pair[0] < pair[1]
                    } else {
                        pair[0] > pair[1]
                    }
                };
                places.windows(2).filter(in_order).count()
            };
            let (along, against) = (steps(true), steps(false));
            if along != against {
                votes[usize::from(along > against)] += places.len();
            }
        }
        (votes[0] != votes[1]).then_some(votes[1] > votes[0])
    }
}

/// The stored vertex at each end of every row.
///
/// The boundaries join the row ends at one position into vertex fans. Stored
/// vertices with one coordinate take one fan each, in table order.
fn split_shared_positions(
    faces: &[Vec<Vec<(usize, bool)>>],
    ends: &[[usize; 2]],
    positions: &StoredPositions,
) -> Result<Vec<[usize; 2]>, CodecError> {
    let mut pairs = ends
        .iter()
        .map(|pair| pair.map(|position| positions.vertices[position][0]))
        .collect::<Vec<_>>();
    if positions
        .vertices
        .iter()
        .all(|vertices| vertices.len() == 1)
    {
        return Ok(pairs);
    }
    let mut fans = UnionFind::new(2 * ends.len());
    for rows in faces.iter().flatten() {
        let next = rows.iter().cycle().skip(1);
        for (&(row, reversed), &(next, next_reversed)) in rows.iter().zip(next) {
            fans.union(
                2 * row + usize::from(!reversed),
                2 * next + usize::from(next_reversed),
            )?;
        }
    }
    let mut fans_at = HashMap::<usize, HashMap<usize, usize>>::new();
    for (row, pair) in ends.iter().enumerate() {
        for (end, position) in pair.iter().enumerate() {
            let vertices = &positions.vertices[*position];
            let Some(last) = vertices.len().checked_sub(1).filter(|last| *last > 0) else {
                continue;
            };
            let known = fans_at.entry(*position).or_default();
            let next = known.len();
            let fan = *known.entry(fans.find(2 * row + end)?).or_insert(next);
            pairs[row][end] = vertices[fan.min(last)];
        }
    }
    Ok(pairs)
}

#[cfg(test)]
mod tests;
