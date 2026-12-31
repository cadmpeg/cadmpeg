// SPDX-License-Identifier: Apache-2.0
//! Selection of the E5 result bodies against the stored result coordinates.
//!
//! The stream stores one face roster for each feature stage. The file stores
//! the vertices of each result population in a counted `05 08 01` table, or
//! only in a compact display mesh. A roster is a result when its lifted
//! vertices account for those coordinates.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

use super::decode::E5Carriers;
use super::graph::{E5Body, E5Face, E5Graph, E5Rosters, E5Topology};
use crate::families::StoredNodePositions;

const RESULT_VERTEX_TOLERANCE: f64 = 2.0e-3;

#[derive(Default)]
pub(super) struct E5Selection {
    pub(super) topology: Option<E5Topology>,
    pub(super) points: Option<Vec<FinitePoint3>>,
    pub(super) stage_tie: bool,
    pub(super) unread_faces: Vec<u32>,
    pub(super) unread_results: UnreadResults,
    pub(super) unstored_body: bool,
}

pub(super) enum UnreadResults {
    Tables(StoredResults),
    Counted(usize),
}

impl Default for UnreadResults {
    fn default() -> Self {
        Self::Counted(0)
    }
}

impl UnreadResults {
    fn of_records(stored: StoredResults, unread: usize) -> Self {
        if stored.exact {
            Self::Tables(stored)
        } else {
            Self::Counted(unread)
        }
    }

    pub(super) fn count(&self, vertices: &[FinitePoint3]) -> usize {
        match self {
            Self::Tables(stored) => stored.unaccounted(vertices),
            Self::Counted(unread) => *unread,
        }
    }
}

struct Lifted {
    topology: E5Topology,
    points: Option<Vec<Point3>>,
}

#[derive(Debug, PartialEq, Eq)]
enum Placement {
    Unlifted,
    Unstored,
    Stored(Vec<usize>),
}

struct Lifter<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    graph: &'a E5Graph<'a>,
    carriers: &'a E5Carriers,
    refusal: crate::nurbs::LaneRefusals,
}

impl Lifter<'_, '_> {
    fn lift(&mut self, roster: &E5Body) -> Result<Option<Lifted>, CodecError> {
        let Some((mut topology, _)) = self.graph.resolve_readable(vec![roster.clone()]) else {
            return Ok(None);
        };
        let (points, _) = super::decode::place_e5_vertices(
            self.ctx,
            &mut topology,
            self.carriers,
            &mut self.refusal,
        )?;
        let points = (!points.is_empty()).then_some(points);
        Ok(Some(Lifted { topology, points }))
    }
}

impl E5Selection {
    fn of(graph: &E5Graph<'_>, bodies: Vec<E5Body>) -> Self {
        let resolved = graph.resolve_readable(bodies);
        let (topology, unread_faces) = resolved.unzip();
        Self {
            topology,
            unread_faces: unread_faces.unwrap_or_default(),
            ..Self::default()
        }
    }
}

fn same_result(graph: &E5Graph<'_>, left: &Lifted, right: &Lifted) -> bool {
    if graph.same_shape(&left.topology, &right.topology) {
        return true;
    }
    let (Some(one), Some(other)) = (PlacedFaces::of(left), PlacedFaces::of(right)) else {
        return false;
    };
    let faces = |lifted: &Lifted| -> Vec<super::graph::E5BodyFace> {
        lifted
            .topology
            .bodies
            .iter()
            .flat_map(|body| body.faces.iter().copied())
            .collect()
    };
    let (left, right) = (faces(left), faces(right));
    left.len() == right.len()
        && left.iter().zip(&right).all(|(left, right)| {
            let (Some(&first), Some(&second)) = (
                one.faces.get(&left.record_id),
                other.faces.get(&right.record_id),
            ) else {
                return false;
            };
            left.orientation == right.orientation
                && graph.same_carrier(first, second)
                && first.loops.len() == second.loops.len()
                && first
                    .loops
                    .iter()
                    .zip(&second.loops)
                    .all(|(first, second)| {
                        same_positions(&one.loop_ends(first), &other.loop_ends(second))
                    })
        })
}

struct PlacedFaces<'a> {
    topology: &'a E5Topology,
    faces: HashMap<u32, &'a E5Face>,
    points: HashMap<u32, Point3>,
}

impl<'a> PlacedFaces<'a> {
    fn of(lifted: &'a Lifted) -> Option<Self> {
        let topology = &lifted.topology;
        let points = lifted.points.as_ref()?;
        Some(Self {
            topology,
            faces: topology
                .faces
                .iter()
                .map(|face| (face.record_id, face))
                .collect(),
            points: topology
                .vertex_refs
                .iter()
                .copied()
                .zip(points.iter().copied())
                .collect(),
        })
    }

    fn loop_ends(&self, loop_: &super::graph::E5Loop) -> Vec<Point3> {
        loop_
            .members
            .iter()
            .filter_map(|member| self.topology.edges.get(&member.edge_use))
            .flat_map(|edge| [edge.start_vertex, edge.end_vertex])
            .filter_map(|vertex| self.points.get(&vertex).copied())
            .collect()
    }
}

fn same_positions(left: &[Point3], right: &[Point3]) -> bool {
    let mut free = right.to_vec();
    left.len() == right.len()
        && left.iter().all(|point| {
            let found = free
                .iter()
                .position(|other| point.distance(*other) <= RESULT_VERTEX_TOLERANCE);
            found.is_some_and(|index| {
                free.swap_remove(index);
                true
            })
        })
}

pub(super) fn select(
    ctx: &DecodeContext<'_>,
    stream: &[u8],
    file: &[u8],
    carriers: &E5Carriers,
    stored_node_positions: StoredNodePositions,
    refusal: &crate::nurbs::LaneRefusals,
) -> Result<E5Selection, CodecError> {
    let Some(graph) = E5Graph::read(stream) else {
        return Ok(E5Selection::default());
    };
    let Some(rosters) = graph.rosters() else {
        return Ok(E5Selection::default());
    };
    let decided = rosters.result().and(rosters.candidates.first().copied());
    let mut lifter = Lifter {
        ctx,
        graph: &graph,
        carriers,
        refusal: refusal.clone(),
    };
    let Some(stored) = StoredResults::read(file, decided.is_none(), stored_node_positions) else {
        return without_coordinates(&graph, &rosters, &mut lifter);
    };
    if rosters.all.len() == 1 && decided.is_some() {
        return Ok(E5Selection {
            unread_results: UnreadResults::of_records(stored, 0),
            ..without_coordinates(&graph, &rosters, &mut lifter)?
        });
    }
    let mut lifted = Vec::new();
    let mut placed = Vec::new();
    for roster in &rosters.all {
        let one = lifter.lift(roster)?;
        placed.push(
            one.as_ref()
                .and_then(|lifted| lifted.points.as_ref())
                .map_or(Placement::Unlifted, |points| stored.place(points)),
        );
        lifted.push(one);
    }
    let same_shape = |left: usize, right: usize| match (&lifted[left], &lifted[right]) {
        (Some(left), Some(right)) => same_result(&graph, left, right),
        _ => false,
    };
    let faces: Vec<usize> = rosters
        .all
        .iter()
        .map(|roster| roster.faces.len())
        .collect();
    let cover = stored.cover(&placed, &faces, same_shape);

    if let Some(result) = decided {
        if cover.rosters.len() < 2 || !cover.rosters.contains(&result) {
            return Ok(E5Selection {
                unstored_body: cover.unread == 0
                    && !cover.rosters.is_empty()
                    && !cover.rosters.contains(&result)
                    && matches!(placed[result], Placement::Unstored),
                unread_results: UnreadResults::of_records(stored, cover.unread),
                ..E5Selection::of(&graph, vec![rosters.all[result].clone()])
            });
        }
    } else if cover.rosters.is_empty() {
        return Ok(E5Selection {
            unread_results: UnreadResults::of_records(stored, 0),
            ..without_coordinates(&graph, &rosters, &mut lifter)?
        });
    }

    let bodies = cover
        .rosters
        .iter()
        .map(|&index| rosters.all[index].clone())
        .collect();
    let selection = E5Selection::of(&graph, bodies);
    let Some(topology) = &selection.topology else {
        return without_coordinates(&graph, &rosters, &mut lifter);
    };
    let mut positions = BTreeMap::new();
    for &index in &cover.rosters {
        if let (Some(lifted), Placement::Stored(classes)) = (&lifted[index], &placed[index]) {
            for (&vertex, &class) in lifted.topology.vertex_refs.iter().zip(classes) {
                positions.insert(vertex, stored.positions.points()[class]);
            }
        }
    }
    let points = if stored.exact {
        topology
            .vertex_refs
            .iter()
            .map(|vertex| FinitePoint3::new(*positions.get(vertex)?))
            .collect()
    } else {
        None
    };
    Ok(E5Selection {
        points,
        stage_tie: cover.shorter,
        unread_results: UnreadResults::Counted(cover.unread),
        ..selection
    })
}

fn without_coordinates(
    graph: &E5Graph<'_>,
    rosters: &E5Rosters,
    lifter: &mut Lifter<'_, '_>,
) -> Result<E5Selection, CodecError> {
    if let Some(result) = rosters.result() {
        return Ok(E5Selection::of(graph, vec![result.clone()]));
    }
    let tied = if rosters.candidates.is_empty() {
        super::graph::longest_rosters(&rosters.all)
    } else {
        rosters.candidates.clone()
    };
    let (Some(&first), Some(&last)) = (tied.first(), tied.last()) else {
        return Ok(E5Selection::default());
    };
    let mut lifted = Vec::new();
    for &index in &tied {
        lifted.extend(lifter.lift(&rosters.all[index])?);
    }
    let one_length = rosters
        .all
        .iter()
        .all(|roster| roster.faces.len() == rosters.all[first].faces.len());
    let equal = tied.len() > 1
        && lifted.len() == tied.len()
        && (rosters.bound || one_length)
        && lifted
            .windows(2)
            .all(|pair| same_result(graph, &pair[0], &pair[1]));
    let result = if equal { first } else { last };
    Ok(E5Selection {
        stage_tie: !equal,
        ..E5Selection::of(graph, vec![rosters.all[result].clone()])
    })
}

pub(super) struct StoredResults {
    positions: PointGrid<Point3, 3>,
    multiplicity: Vec<usize>,
    populations: Vec<Vec<usize>>,
    exact: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Cover {
    rosters: Vec<usize>,
    unread: usize,
    shorter: bool,
}

struct Group<'a> {
    positions: &'a [usize],
    rosters: Vec<usize>,
    equal: bool,
}

impl StoredResults {
    fn read(file: &[u8], meshes: bool, stored_node_positions: StoredNodePositions) -> Option<Self> {
        let (tables, _truncated) = crate::container::counted_vertex_tables(file);
        if !tables.is_empty() {
            return Some(Self::new(&tables, true));
        }
        let meshes = if meshes {
            stored_node_positions(file)
        } else {
            Vec::new()
        };
        (!meshes.is_empty()).then(|| Self::new(&meshes, false))
    }

    fn new(populations: &[Vec<FinitePoint3>], exact: bool) -> Self {
        let mut stored = Self {
            positions: PointGrid::new(RESULT_VERTEX_TOLERANCE),
            multiplicity: Vec::new(),
            populations: Vec::new(),
            exact,
        };
        let merge = if exact { 0.0 } else { RESULT_VERTEX_TOLERANCE };
        for population in populations {
            let mut named = Vec::new();
            for &point in population {
                let class = stored.nearest(point.get(), merge).unwrap_or_else(|| {
                    stored.multiplicity.push(0);
                    stored.positions.push(point.get())
                });
                if exact {
                    increment(&mut stored.multiplicity[class]);
                }
                named.push(class);
            }
            named.sort_unstable();
            if !exact {
                named.dedup();
                for &class in &named {
                    increment(&mut stored.multiplicity[class]);
                }
            }
            stored.populations.push(named);
        }
        stored
    }

    fn nearest(&self, point: Point3, tolerance: f64) -> Option<usize> {
        self.positions
            .nearby(point)
            .filter(|(_, distance)| *distance <= tolerance)
            .min_by(|(left, near), (right, far)| near.total_cmp(far).then(left.cmp(right)))
            .map(|(class, _)| class)
    }

    fn unaccounted(&self, vertices: &[FinitePoint3]) -> usize {
        let mut free = vec![0usize; self.multiplicity.len()];
        for vertex in vertices {
            if let Some(class) = self.nearest(vertex.get(), RESULT_VERTEX_TOLERANCE) {
                increment(&mut free[class]);
            }
        }
        let mut unread = 0_usize;
        let mut populations: Vec<&Vec<usize>> = self.populations.iter().collect();
        populations.sort_by_key(|population| population.len());
        for population in populations {
            let taken = population
                .iter()
                .take_while(|&&class| {
                    let Some(left) = free[class].checked_sub(1_usize) else {
                        return false;
                    };
                    free[class] = left;
                    true
                })
                .count();
            if taken < population.len() {
                for &class in &population[..taken] {
                    increment(&mut free[class]);
                }
                increment(&mut unread);
            }
        }
        unread
    }

    fn place(&self, vertices: &[Point3]) -> Placement {
        let mut used = HashMap::<usize, usize>::new();
        let classes: Option<Vec<usize>> = vertices
            .iter()
            .map(|&vertex| {
                let class = self.nearest(vertex, RESULT_VERTEX_TOLERANCE)?;
                let count: &mut usize = used.entry(class).or_default();
                *count = count.checked_add(1_usize)?;
                (*count <= self.multiplicity[class]).then_some(class)
            })
            .collect();
        classes.map_or(Placement::Unstored, Placement::Stored)
    }

    fn cover(
        &self,
        placed: &[Placement],
        faces: &[usize],
        same_shape: impl Fn(usize, usize) -> bool,
    ) -> Cover {
        let most_faces = |rosters: &[usize]| {
            rosters
                .iter()
                .map(|&roster| faces[roster])
                .max()
                .unwrap_or(0)
        };
        let unlifted: Vec<usize> = (0..placed.len())
            .filter(|&roster| placed[roster] == Placement::Unlifted)
            .collect();
        let unlifted_faces = most_faces(&unlifted);
        let mut by_positions = BTreeMap::<Vec<usize>, Vec<usize>>::new();
        for (index, positions) in placed.iter().enumerate() {
            if let Placement::Stored(positions) = positions {
                let mut positions = positions.clone();
                positions.sort_unstable();
                by_positions.entry(positions).or_default().push(index);
            }
        }
        let mut read = vec![false; self.populations.len()];
        let mut taken = HashSet::new();
        for (index, population) in self.populations.iter().enumerate() {
            let Some(rosters) = by_positions
                .get(population)
                .filter(|_| self.exact && !read[index])
            else {
                continue;
            };
            let tables: Vec<usize> = (index..self.populations.len())
                .filter(|&other| &self.populations[other] == population)
                .collect();
            let equal = rosters.windows(2).all(|pair| same_shape(pair[0], pair[1]));
            if equal || rosters.len() <= tables.len() {
                for (&table, &roster) in tables.iter().zip(rosters) {
                    read[table] = true;
                    taken.insert(roster);
                }
            }
        }
        for (index, population) in self.populations.iter().enumerate() {
            if read[index] {
                continue;
            }
            let held = by_positions
                .iter()
                .filter(|(positions, _)| contains_all(population, positions))
                .filter_map(|(positions, rosters)| {
                    let most = most_faces(rosters);
                    let rosters: Vec<usize> = rosters
                        .iter()
                        .copied()
                        .filter(|&roster| self.exact || faces[roster] == most)
                        .filter(|roster| !taken.contains(roster))
                        .collect();
                    (!rosters.is_empty()).then(|| Group {
                        positions,
                        equal: rosters.windows(2).all(|pair| same_shape(pair[0], pair[1])),
                        rosters,
                    })
                })
                .collect();
            if let Some(rosters) =
                self.covering(population, held, |roster| faces[roster] >= unlifted_faces)
            {
                read[index] = true;
                taken.extend(rosters);
            }
        }
        let shorter = !self.exact
            && by_positions.values().any(|rosters| {
                let most = most_faces(rosters);
                rosters.iter().any(|roster| taken.contains(roster))
                    && rosters.iter().any(|&roster| faces[roster] < most)
            });
        let mut rosters: Vec<usize> = taken.into_iter().collect();
        rosters.sort_unstable();
        Cover {
            rosters,
            unread: read.iter().filter(|read| !**read).count(),
            shorter,
        }
    }

    fn covering(
        &self,
        population: &[usize],
        mut held: Vec<Group<'_>>,
        longest_known: impl Fn(usize) -> bool,
    ) -> Option<Vec<usize>> {
        let mut free = BTreeMap::<usize, usize>::new();
        for &class in population {
            let count: &mut usize = free.entry(class).or_default();
            *count = count.checked_add(1_usize)?;
        }
        held.sort_by_key(|group| group.positions.len());
        let mut uses = BTreeMap::<usize, usize>::new();
        for group in &held {
            for &class in group.positions {
                let count: &mut usize = uses.entry(class).or_default();
                *count = count.checked_add(group.rosters.len())?;
            }
        }
        for index in 0..held.len() {
            let group = &held[index];
            let kept = group.rosters.len();
            let excess = group
                .positions
                .iter()
                .map(|class| {
                    if uses[class] >= free[class] {
                        uses[class].abs_diff(free[class])
                    } else {
                        0
                    }
                })
                .max()
                .unwrap_or(0);
            let stage = held
                .get(index.checked_add(1_usize)?..)?
                .iter()
                .any(|longer| contains_all(longer.positions, group.positions));
            let dropped = match (stage, group.equal) {
                (true, true) => excess.min(kept),
                (true, false) if excess > 0 => kept,
                (false, true) => excess.min(kept.checked_sub(1_usize)?),
                (_, false) => 0,
            };
            for class in group.positions {
                if let Some(uses) = uses.get_mut(class) {
                    *uses = uses.checked_sub(dropped)?;
                }
            }
            held[index].rosters.truncate(kept.checked_sub(dropped)?);
        }
        let accounted = if self.exact {
            uses.len() == free.len() && uses == free
        } else {
            uses.iter().all(|(class, uses)| *uses <= free[class])
                && held
                    .iter()
                    .flat_map(|group| &group.rosters)
                    .all(|&roster| longest_known(roster))
        };
        let rosters: Vec<usize> = held.into_iter().flat_map(|group| group.rosters).collect();
        (accounted && !rosters.is_empty()).then_some(rosters)
    }
}

fn increment(slot: &mut usize) {
    debug_assert!(*slot < usize::MAX);
    if let Some(next) = slot.checked_add(1_usize) {
        *slot = next;
    }
}

fn contains_all(longer: &[usize], shorter: &[usize]) -> bool {
    let mut rest = longer.iter();
    shorter
        .iter()
        .all(|wanted| rest.by_ref().any(|found| found == wanted))
}

#[cfg(test)]
mod tests;
