// SPDX-License-Identifier: Apache-2.0
//! Selection of the E5 result bodies against the stored result coordinates.
//!
//! The stream stores one face roster for each feature stage. The file stores
//! the vertices of each result population in a counted `05 08 01` table, or
//! only in a compact display mesh. A roster is a result when its lifted
//! vertices account for those coordinates.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::convert::truncate_f64_to_i64;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;

use super::decode::E5Carriers;
use super::graph::{E5Body, E5Face, E5Graph, E5Rosters, E5Topology};

/// Largest distance between a lifted vertex and the coordinate it accounts for.
const RESULT_VERTEX_TOLERANCE: f64 = 2.0e-3;

/// The result bodies of one stream.
#[derive(Default)]
pub(super) struct E5Selection {
    /// The resolved result graph.
    pub(super) topology: Option<E5Topology>,
    /// Stored vertex positions in `vertex_refs` order, when counted tables
    /// select more than the record evidence does.
    pub(super) points: Option<Vec<FinitePoint3>>,
    /// No stored coordinates select the roster among the longest ones.
    pub(super) stage_tie: bool,
    /// Faces of the result whose records do not resolve.
    pub(super) unread_faces: Vec<u32>,
    pub(super) unread_results: UnreadResults,
    /// The transferred roster accounts for no stored table, and other rosters
    /// account for every table.
    pub(super) unstored_body: bool,
}

/// The stored result populations that the result does not account for.
pub(super) enum UnreadResults {
    /// The vertices of the result that the record evidence selects decide.
    Tables(StoredResults),
    /// The populations that the selection by coordinates leaves.
    Counted(usize),
}

impl Default for UnreadResults {
    fn default() -> Self {
        Self::Counted(0)
    }
}

impl UnreadResults {
    /// For a result that the record evidence selects. `unread` counts the
    /// display meshes that select no roster.
    fn of_records(stored: StoredResults, unread: usize) -> Self {
        if stored.exact {
            Self::Tables(stored)
        } else {
            Self::Counted(unread)
        }
    }

    /// The number of populations, for a result with `vertices`.
    pub(super) fn count(&self, vertices: &[FinitePoint3]) -> usize {
        match self {
            Self::Tables(stored) => stored.unaccounted(vertices),
            Self::Counted(unread) => *unread,
        }
    }
}

/// One roster resolved alone, with its vertex positions in `vertex_refs` order.
struct Lifted {
    topology: E5Topology,
    points: Option<Vec<Point3>>,
}

/// How the lifted vertices of one roster meet the stored positions.
#[derive(Debug, PartialEq, Eq)]
enum Placement {
    /// The roster has no lifted vertices.
    Unlifted,
    /// A lifted vertex is not stored, or more vertices share a position than
    /// the file stores there.
    Unstored,
    /// The stored position of each vertex.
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
    /// The faces of `bodies` that resolve.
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

/// Whether two rosters store one result: equal records, or face by face one
/// carrier, one root sense, and loops through the same vertices.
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

/// The faces of one roster, and the vertex positions of their loops.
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

/// Whether two sets of positions pair off within the selection tolerance.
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

/// Select the result bodies of `stream`, a record stream of `file`.
///
/// `carriers` are the direct carriers of the stream.
pub(super) fn select(
    ctx: &DecodeContext<'_>,
    stream: &[u8],
    file: &[u8],
    carriers: &E5Carriers,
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
    let Some(stored) = StoredResults::read(file, decided.is_none()) else {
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
                positions.insert(vertex, stored.positions[class]);
            }
        }
    }
    let points = if stored.exact {
        topology
            .vertex_refs
            .iter()
            .map(|vertex| positions.get(vertex).copied())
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

/// The result by record evidence, one of several equal results, or the last of
/// the longest rosters.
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

/// The stored coordinates of the result populations.
pub(super) struct StoredResults {
    /// Distinct positions.
    positions: Vec<FinitePoint3>,
    /// How many result vertices the file stores at each position.
    multiplicity: Vec<usize>,
    /// The sorted positions of each population, repeated as a table repeats
    /// them.
    populations: Vec<Vec<usize>>,
    /// The populations are vertex tables. A display mesh also stores positions
    /// that are not vertices.
    exact: bool,
    grid: HashMap<[i64; 3], Vec<usize>>,
}

/// The rosters that account for the stored results.
#[derive(Debug, PartialEq, Eq)]
struct Cover {
    /// Selected rosters in record order.
    rosters: Vec<usize>,
    /// Populations that no selection accounts for.
    unread: usize,
    /// A mesh leaves out a shorter roster on the positions of a selected one.
    shorter: bool,
}

/// Rosters that lift onto the same positions.
struct Group<'a> {
    positions: &'a [usize],
    rosters: Vec<usize>,
    /// Every roster of the group stores the same shape.
    equal: bool,
}

impl StoredResults {
    /// The counted vertex tables, or the compact display meshes of a file that
    /// stores no table and `meshes` admits them.
    fn read(file: &[u8], meshes: bool) -> Option<Self> {
        let tables = crate::container::counted_vertex_tables(file);
        if !tables.is_empty() {
            return Some(Self::new(&tables, true));
        }
        let meshes = if meshes {
            crate::compact_mesh::stored_positions(file)
        } else {
            Vec::new()
        };
        (!meshes.is_empty()).then(|| Self::new(&meshes, false))
    }

    fn new(populations: &[Vec<FinitePoint3>], exact: bool) -> Self {
        let mut stored = Self {
            positions: Vec::new(),
            multiplicity: Vec::new(),
            populations: Vec::new(),
            exact,
            grid: HashMap::new(),
        };
        let merge = if exact { 0.0 } else { RESULT_VERTEX_TOLERANCE };
        for population in populations {
            let mut named = Vec::new();
            for &point in population {
                let class = stored.nearest(point.get(), merge).unwrap_or_else(|| {
                    let class = stored.positions.len();
                    stored.positions.push(point);
                    stored.multiplicity.push(0);
                    stored
                        .grid
                        .entry(cell(point.get()))
                        .or_default()
                        .push(class);
                    class
                });
                if exact {
                    stored.multiplicity[class] += 1;
                }
                named.push(class);
            }
            named.sort_unstable();
            if !exact {
                named.dedup();
                for &class in &named {
                    stored.multiplicity[class] += 1;
                }
            }
            stored.populations.push(named);
        }
        stored
    }

    fn nearest(&self, point: Point3, tolerance: f64) -> Option<usize> {
        let [x, y, z] = cell(point);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let [Some(x), Some(y), Some(z)] =
                        [x.checked_add(dx), y.checked_add(dy), z.checked_add(dz)]
                    else {
                        continue;
                    };
                    let key = [x, y, z];
                    for &class in self.grid.get(&key).into_iter().flatten() {
                        let distance = self.positions[class].get().distance(point);
                        if distance <= tolerance && best.is_none_or(|(least, _)| distance < least) {
                            best = Some((distance, class));
                        }
                    }
                }
            }
        }
        best.map(|(_, class)| class)
    }

    /// How many populations have a row without a vertex. A population with a
    /// vertex for each row uses these vertices up, the shortest one first.
    fn unaccounted(&self, vertices: &[FinitePoint3]) -> usize {
        let mut free = vec![0usize; self.positions.len()];
        for vertex in vertices {
            if let Some(class) = self.nearest(vertex.get(), RESULT_VERTEX_TOLERANCE) {
                free[class] += 1;
            }
        }
        let mut unread = 0;
        let mut populations: Vec<&Vec<usize>> = self.populations.iter().collect();
        populations.sort_by_key(|population| population.len());
        for population in populations {
            let taken = population
                .iter()
                .take_while(|&&class| {
                    let left = free[class].checked_sub(1);
                    free[class] = left.unwrap_or(0);
                    left.is_some()
                })
                .count();
            if taken < population.len() {
                for &class in &population[..taken] {
                    free[class] += 1;
                }
                unread += 1;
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
                let count = used.entry(class).or_default();
                *count += 1;
                (*count <= self.multiplicity[class]).then_some(class)
            })
            .collect();
        classes.map_or(Placement::Unstored, Placement::Stored)
    }

    /// Select the rosters that account for the stored positions.
    ///
    /// `placed[i]` and `faces[i]`, a number of faces, belong to roster `i`. A
    /// roster with the vertices of one whole table is that result. The other
    /// populations take the rosters of [`Self::covering`]. A mesh does not
    /// count its vertices: it takes the roster with the most faces of those on
    /// the same positions, and no roster shorter than one without lifted
    /// vertices.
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
        for index in 0..self.populations.len() {
            let population = &self.populations[index];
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

    /// The rosters of `held` that together account for one population.
    ///
    /// A roster whose positions a longer roster contains is an earlier stage,
    /// unless the population repeats those positions. One of several rosters
    /// with one shape is enough. The rosters account for every row of a table;
    /// on a mesh they are the longest rosters and share no vertex.
    fn covering(
        &self,
        population: &[usize],
        mut held: Vec<Group<'_>>,
        longest_known: impl Fn(usize) -> bool,
    ) -> Option<Vec<usize>> {
        let mut free = BTreeMap::<usize, usize>::new();
        for &class in population {
            *free.entry(class).or_default() += 1;
        }
        held.sort_by_key(|group| group.positions.len());
        let mut uses = BTreeMap::<usize, usize>::new();
        for group in &held {
            for &class in group.positions {
                *uses.entry(class).or_default() += group.rosters.len();
            }
        }
        for index in 0..held.len() {
            let group = &held[index];
            let kept = group.rosters.len();
            let excess = group
                .positions
                .iter()
                .map(|class| uses[class].max(free[class]) - free[class])
                .max()
                .unwrap_or(0);
            let stage = held[index + 1..]
                .iter()
                .any(|longer| contains_all(longer.positions, group.positions));
            let dropped = match (stage, group.equal) {
                (true, true) => excess.min(kept),
                (true, false) if excess > 0 => kept,
                (false, true) => excess.min(kept - 1),
                (_, false) => 0,
            };
            for class in group.positions {
                if let Some(uses) = uses.get_mut(class) {
                    *uses -= dropped;
                }
            }
            held[index].rosters.truncate(kept - dropped);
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

/// Whether sorted `longer` contains sorted `shorter` with repetitions.
fn contains_all(longer: &[usize], shorter: &[usize]) -> bool {
    let mut rest = longer.iter();
    shorter
        .iter()
        .all(|wanted| rest.by_ref().any(|found| found == wanted))
}

/// Grid cell of a position. The cell edge is the selection tolerance.
fn cell(point: Point3) -> [i64; 3] {
    [point.x, point.y, point.z]
        .map(|value| truncate_f64_to_i64((value / RESULT_VERTEX_TOLERANCE).floor()).unwrap_or(0))
}

#[cfg(test)]
mod tests;
