// SPDX-License-Identifier: Apache-2.0
//! The boundary of a triangle mesh: the triangle sides that no other triangle
//! runs against, joined into directed chains.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, insert_unique};
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::math::Point3;

use crate::math::value_bits;
use crate::mesh_index::{corner_reach, MeshIndex};

type Side = (u32, u32);
type SideMap<V> = HashMap<Side, V, FastBuildHasher>;

/// The points of a mesh, each stated once.
#[derive(Default)]
pub(crate) struct Welded {
    points: Vec<Point3>,
    vertices: HashMap<[u64; 3], u32>,
}

impl Welded {
    pub(crate) fn vertex(&mut self, point: Point3) -> Option<u32> {
        let next = u32::try_from(self.points.len()).ok()?;
        Some(*self.vertices.entry(value_bits(point)).or_insert_with(|| {
            self.points.push(point);
            next
        }))
    }

    pub(crate) fn find(&self, point: Point3) -> Option<u32> {
        self.vertices.get(&value_bits(point)).copied()
    }

    pub(crate) fn into_index(self) -> MeshIndex<'static> {
        MeshIndex::new(self.points)
    }
}

/// Each boundary side of `triangles` and the one after it. Where the boundary
/// touches itself at a vertex, the triangles around the vertex state which
/// side follows. A side has none after it where they do not state one.
struct Boundary {
    following: SideMap<Option<Side>>,
    /// Whether two triangles run along one side in the same direction, or a
    /// triangle has a side without a length.
    repeats: bool,
}

impl Boundary {
    fn new(triangles: &[[u32; 3]]) -> Self {
        let mut repeats = false;
        let mut apexes = triangles
            .len()
            .checked_mul(3)
            .map_or_else(SideMap::default, |capacity| {
                SideMap::with_capacity_and_hasher(capacity, FastBuildHasher::default())
            });
        for &[a, b, c] in triangles {
            for (from, to, apex) in [(a, b, c), (b, c, a), (c, a, b)] {
                repeats |= from == to || apexes.insert((from, to), apex).is_some();
            }
        }
        let sides = || {
            let free = |&(from, to): &Side| from != to && !apexes.contains_key(&(to, from));
            apexes.keys().copied().filter(free)
        };
        let mut leaving = HashMap::<u32, Option<u32>, FastBuildHasher>::default();
        for (from, to) in sides() {
            insert_unique(&mut leaving, from, to);
        }
        let after = |(from, at): Side| {
            if let Some(to) = *leaving.get(&at)? {
                return Some((at, to));
            }
            let mut to = *apexes.get(&(from, at))?;
            for _ in 0..triangles.len() {
                if !apexes.contains_key(&(to, at)) {
                    break;
                }
                to = *apexes.get(&(to, at))?;
            }
            (apexes.contains_key(&(at, to)) && !apexes.contains_key(&(to, at))).then_some((at, to))
        };
        let mut before = SideMap::default();
        let mut following = SideMap::default();
        for side in sides() {
            let next = after(side);
            if let Some(next) = next {
                insert_unique(&mut before, next, side);
            }
            following.insert(side, next);
        }
        for next in following.values_mut() {
            *next = next.filter(|next| before.get(next).is_some_and(Option::is_some));
        }
        Self { following, repeats }
    }

    /// The chains of sides, in the order of their least sides.
    fn chains(&self) -> Vec<Chain> {
        let followed: HashSet<Side, FastBuildHasher> =
            self.following.values().copied().flatten().collect();
        let mut starts = self.following.keys().copied().collect::<Vec<_>>();
        starts.sort_unstable_by_key(|side| (followed.contains(side), *side));
        let mut seen = HashSet::<Side, FastBuildHasher>::default();
        let mut chains = Vec::new();
        for start in starts {
            let mut vertices = Vec::new();
            let mut at = Some(start);
            let mut end = start.1;
            while let Some(side) = at.filter(|side| seen.insert(*side)) {
                vertices.push(side.0);
                end = side.1;
                at = self.following.get(&side).copied().flatten();
            }
            if vertices.is_empty() {
                continue;
            }
            let closed = at.is_some();
            if !closed {
                vertices.push(end);
            }
            chains.push(Chain { vertices, closed });
        }
        chains
    }
}

struct Chain {
    vertices: Vec<u32>,
    closed: bool,
}

/// The boundary cycles of `triangles`, each from its least vertex, in order.
/// None for a mesh with a side that two triangles share in one direction, and
/// for one without a boundary.
pub(crate) fn boundary_cycles(triangles: &[[u32; 3]]) -> Option<Vec<Vec<u32>>> {
    let boundary = Boundary::new(triangles);
    if boundary.repeats {
        return None;
    }
    let mut cycles = boundary
        .chains()
        .into_iter()
        .map(
            |Chain {
                 mut vertices,
                 closed,
             }| {
                let least = vertices
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, vertex)| **vertex);
                let least = least.filter(|_| closed)?.0;
                vertices.rotate_left(least);
                Some(vertices)
            },
        )
        .collect::<Option<Vec<_>>>()?;
    cycles.sort_unstable();
    (!cycles.is_empty()).then_some(cycles)
}

/// The boundary of the display mesh of one face.
pub(crate) struct Outline {
    chains: Vec<Chain>,
    /// Where each vertex is in the chains.
    places: HashMap<u32, Vec<(usize, usize)>>,
}

impl Outline {
    pub(crate) fn new(triangles: &[[u32; 3]]) -> Self {
        let chains = Boundary::new(triangles).chains();
        let mut places = HashMap::<_, Vec<_>>::new();
        for (chain, stated) in chains.iter().enumerate() {
            for (at, &vertex) in stated.vertices.iter().enumerate() {
                places.entry(vertex).or_default().push((chain, at));
            }
        }
        Self { chains, places }
    }

    /// The outline vertices within the display rounding of `point`, nearest
    /// first. `admit` is asked before each vertex near it is measured.
    pub(crate) fn sites(
        &self,
        points: &MeshIndex<'_>,
        point: Point3,
        mut admit: impl FnMut() -> bool,
    ) -> Vec<u32> {
        let reach = corner_reach(point);
        let mut sites = points
            .around(point, reach)
            .take_while(|_| admit())
            .filter_map(|site| u32::try_from(site).ok())
            .filter(|site| self.places.contains_key(site))
            .map(|site| (points.point(index_from_u32(site)).distance(point), site))
            .filter(|(distance, _)| *distance <= reach)
            .collect::<Vec<_>>();
        sites.sort_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
        sites.into_iter().map(|(_, site)| site).collect()
    }

    /// The vertices after `start`, once for each time that the outline passes
    /// it, up to the end of the chain or to `start` again. They are in the
    /// direction of the triangles for `along`, and against it otherwise.
    pub(crate) fn walks(
        &self,
        start: u32,
        along: bool,
    ) -> impl Iterator<Item = impl Iterator<Item = u32> + '_> + '_ {
        let places = self.places.get(&start).into_iter().flatten();
        places.map(move |&(chain, at)| {
            let Chain { vertices, closed } = &self.chains[chain];
            let count = vertices.len();
            let steps = match (closed, along) {
                (true, _) => count,
                (false, true) => vertices
                    .get(at..)
                    .and_then(|tail| tail.get(1..))
                    .map_or(0_usize, <[_]>::len),
                (false, false) => at,
            };
            (1..=steps).filter_map(move |step| {
                walk_index(count, at, step, along).and_then(|to| vertices.get(to).copied())
            })
        })
    }

    /// Whether the outline has a side between two vertices, in any direction.
    pub(crate) fn joins(&self, a: u32, b: u32) -> bool {
        [true, false].into_iter().any(|along| {
            let mut walks = self.walks(a, along);
            walks.any(|mut walk| walk.next() == Some(b))
        })
    }
}

fn walk_index(count: usize, at: usize, step: usize, along: bool) -> Option<usize> {
    if along {
        let tail = count.checked_sub(at)?;
        if step < tail {
            at.checked_add(step)
        } else {
            step.checked_sub(tail)
        }
    } else if step <= at {
        at.checked_sub(step)
    } else {
        count.checked_sub(step.checked_sub(at)?)
    }
}

#[cfg(test)]
mod tests {
    use super::{boundary_cycles, Outline};

    #[test]
    fn a_side_that_two_triangles_run_along_gives_no_cycles() {
        assert_eq!(boundary_cycles(&[[0, 1, 2], [0, 1, 3]]), None);
        assert_eq!(boundary_cycles(&[[0, 0, 2]]), None);
    }

    #[test]
    fn a_mesh_without_a_boundary_has_no_cycles() {
        let closed = [[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]];
        assert_eq!(boundary_cycles(&closed), None);
        assert_eq!(boundary_cycles(&[]), None);
    }

    #[test]
    fn a_boundary_that_touches_itself_is_two_cycles() {
        assert_eq!(
            boundary_cycles(&[[3, 4, 0], [2, 0, 1]]),
            Some(vec![vec![0, 1, 2], vec![0, 3, 4]])
        );
        assert_eq!(
            boundary_cycles(&[[0, 1, 2], [0, 2, 5], [0, 3, 4]]),
            Some(vec![vec![0, 1, 2, 5], vec![0, 3, 4]])
        );
    }

    fn walks(outline: &Outline, start: u32, along: bool) -> Vec<Vec<u32>> {
        let mut walks = outline
            .walks(start, along)
            .map(Iterator::collect)
            .collect::<Vec<_>>();
        walks.sort();
        walks
    }

    #[test]
    fn an_outline_is_walked_both_ways_from_each_pass_of_a_vertex() {
        let outline = Outline::new(&[[0, 1, 2], [0, 3, 4]]);
        assert_eq!(walks(&outline, 0, true), [[1, 2, 0], [3, 4, 0]]);
        assert_eq!(walks(&outline, 0, false), [[2, 1, 0], [4, 3, 0]]);
        assert_eq!(walks(&outline, 1, true), [[2, 0, 1]]);
        assert!(outline.joins(0, 3) && outline.joins(0, 4) && !outline.joins(1, 3));
    }

    #[test]
    fn a_side_shared_in_one_direction_breaks_the_outline_only_there() {
        let outline = Outline::new(&[[0, 1, 2], [0, 1, 3], [7, 8, 9]]);
        assert_eq!(walks(&outline, 7, true), [[8, 9, 7]]);
        assert!(outline.joins(0, 1));
    }
}
