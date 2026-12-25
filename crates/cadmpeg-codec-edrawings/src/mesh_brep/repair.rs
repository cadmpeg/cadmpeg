// SPDX-License-Identifier: Apache-2.0
//! T-junction repair.
//!
//! Faces tessellated on their own meet along a curved edge with different
//! sample points: a vertex of one face lies on the edge of its neighbour
//! instead of at a vertex. Every such edge is open after welding. The repair
//! splits each unpaired edge at the unpaired-edge vertices that lie on it and
//! fans the triangle from its opposite corner, which keeps the winding.

use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_usize};

use super::geom::{cell_of, corner, dot, norm, sub, to_usize, Cell, Slot, SpatialGrid, V3};
use super::{adjacency, weld};
use super::{
    MeshBrepError, MAX_REPAIR_PROBES, MAX_REPAIR_ROUNDS, REPAIR_PROBES_PER_TRIANGLE,
    REPAIR_SAMPLE_CELL_FACTOR,
};

/// A vertex found on an unpaired edge, ordered along that edge.
struct OnEdge {
    along: f64,
    vertex: u32,
}

/// Triangles after an edit and the number of edits made.
pub(super) struct Repaired {
    pub(super) tris: Vec<[u32; 3]>,
    pub(super) groups: Vec<u32>,
    pub(super) splits: usize,
}

fn lerp(a: V3, b: V3, t: f64) -> V3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Split the unpaired edges of `tris` at the vertices of `positions` that lie
/// within `tolerance` of them, strictly between the end points.
///
/// Each round splits one edge per triangle; rounds repeat until no edge splits
/// or [`MAX_REPAIR_ROUNDS`] passed. A round that would exceed the probe budget
/// ends the repair early: the remaining open edges stay open.
#[cfg(test)]
pub(super) fn split_t_junctions(
    positions: &[V3],
    tris: &[[u32; 3]],
    tolerance: f64,
) -> Result<Repaired, MeshBrepError> {
    let mut current = tris.to_vec();
    let mut groups = Vec::new();
    let splits = split_with_adjacency(
        positions,
        &mut current,
        &mut groups,
        tolerance,
        &mut adjacency::build(tris)?,
    )?;
    Ok(Repaired {
        tris: current,
        groups,
        splits,
    })
}

/// Split unpaired edges of `tris` in place, keeping optional `groups` aligned,
/// returning the total split count.
pub(super) fn split_with_adjacency(
    positions: &[V3],
    tris: &mut Vec<[u32; 3]>,
    groups: &mut Vec<u32>,
    tolerance: f64,
    adj: &mut adjacency::Adjacency,
) -> Result<usize, MeshBrepError> {
    let mut splits = 0_usize;
    for _ in 0..MAX_REPAIR_ROUNDS {
        let Some(next) = round(positions, tris, groups, tolerance, &adj.open_he)? else {
            break;
        };
        *tris = next.tris;
        *groups = next.groups;
        *adj = adjacency::build(tris)?;
        splits += next.splits;
    }
    Ok(splits)
}

/// One repair round; `None` when nothing splits.
fn round(
    positions: &[V3],
    tris: &[[u32; 3]],
    groups: &[u32],
    tolerance: f64,
    open: &[u32],
) -> Result<Option<Repaired>, MeshBrepError> {
    if open.is_empty() {
        return Ok(None);
    }
    let ends = |he: u32| -> Result<(u32, u32), MeshBrepError> {
        let he_u = to_usize(he)?;
        let tri = tris.slot(he_u / 3)?;
        Ok((corner(tri, he_u % 3)?, corner(tri, (he_u % 3 + 1) % 3)?))
    };
    let mut vertices: Vec<u32> = Vec::with_capacity(open.len() * 2);
    let mut lengths: Vec<f64> = Vec::with_capacity(open.len());
    for &he in open {
        let (start, end) = ends(he)?;
        vertices.push(start);
        vertices.push(end);
        lengths.push(norm(sub(
            *positions.slot(to_usize(start)?)?,
            *positions.slot(to_usize(end)?)?,
        )));
    }
    vertices.sort_unstable();
    vertices.dedup();
    lengths.sort_unstable_by(f64::total_cmp);
    let median = lengths.get(lengths.len() / 2).copied().unwrap_or(0.0);
    let cell_size = median.max(REPAIR_SAMPLE_CELL_FACTOR * tolerance);
    let inverse = 1.0 / cell_size;
    let mut grid = SpatialGrid::with_capacity(vertices.len());
    for &v in &vertices {
        grid.insert(cell_of(*positions.slot(to_usize(v)?)?, inverse)?, v)?;
    }

    let Some(mut budget) = tris
        .len()
        .checked_mul(REPAIR_PROBES_PER_TRIANGLE)
        .and_then(|probes| probes.checked_add(MAX_REPAIR_PROBES))
    else {
        return Ok(None);
    };
    let mut splits: Vec<(u32, Vec<OnEdge>)> = Vec::new();
    let mut cells: Vec<Cell> = Vec::new();
    let mut gathered: Vec<u32> = Vec::new();
    for &he in open {
        let (start, end) = ends(he)?;
        let (pu, pv) = (
            *positions.slot(to_usize(start)?)?,
            *positions.slot(to_usize(end)?)?,
        );
        let direction = sub(pv, pu);
        let length = norm(direction);
        if length <= 0.0 {
            continue;
        }
        // Sample spacing of half a cell: every point within half a cell of a
        // sample lies in one of the 27 cells around it.
        let Some(steps) = truncate_f64_to_usize((2.0 * length / cell_size).ceil()) else {
            return Ok(None);
        };
        let steps = steps.max(1);
        let steps_f = f64_from_index(steps).ok_or(MeshBrepError::Internal("step count"))?;
        let he_u = to_usize(he)?;
        let third = corner(tris.slot(he_u / 3)?, (he_u % 3 + 2) % 3)?;
        // A long edge touches more cells than there are candidate vertices:
        // test every vertex instead.
        let Some(sample_cost) = steps
            .checked_add(1)
            .and_then(|samples| samples.checked_mul(27))
        else {
            return Ok(None);
        };
        let candidates: &[u32] = if sample_cost >= vertices.len() {
            if vertices.len() > budget {
                return Ok(None);
            }
            budget -= vertices.len();
            &vertices
        } else {
            if sample_cost > budget {
                return Ok(None);
            }
            budget -= sample_cost;
            cells.clear();
            for k in 0..=steps {
                let k_f = f64_from_index(k).ok_or(MeshBrepError::Internal("step index"))?;
                let home = cell_of(lerp(pu, pv, k_f / steps_f), inverse)?;
                for dx in -1_i64..=1 {
                    for dy in -1_i64..=1 {
                        for dz in -1_i64..=1 {
                            let (Some(cx), Some(cy), Some(cz)) = (
                                home[0].checked_add(dx),
                                home[1].checked_add(dy),
                                home[2].checked_add(dz),
                            ) else {
                                continue;
                            };
                            cells.push([cx, cy, cz]);
                        }
                    }
                }
            }
            cells.sort_unstable();
            cells.dedup();
            gathered.clear();
            for &cell in &cells {
                for vertex in grid.iter_cell(cell) {
                    if budget == 0 {
                        return Ok(None);
                    }
                    budget -= 1;
                    gathered.push(vertex);
                }
            }
            &gathered
        };
        let mut found: Vec<OnEdge> = Vec::new();
        for &w in candidates {
            if w == start || w == end || w == third {
                continue;
            }
            let pw = *positions.slot(to_usize(w)?)?;
            let offset = sub(pw, pu);
            let along = dot(offset, direction) / length;
            if along <= 0.0 || along >= length {
                continue;
            }
            let foot = lerp(pu, pv, along / length);
            if norm(sub(pw, foot)) <= tolerance {
                found.push(OnEdge { along, vertex: w });
            }
        }
        found.sort_unstable_by(|a, b| a.along.total_cmp(&b.along).then(a.vertex.cmp(&b.vertex)));
        found.dedup_by_key(|f| f.vertex);
        if !found.is_empty() {
            splits.push((he, found));
        }
    }
    if splits.is_empty() {
        return Ok(None);
    }
    splits.sort_unstable_by_key(|(he, _)| *he);

    let mut next: Vec<[u32; 3]> = Vec::with_capacity(tris.len() + splits.len());
    let mut next_groups: Vec<u32> = if groups.is_empty() {
        Vec::new()
    } else {
        Vec::with_capacity(tris.len() + splits.len())
    };
    let mut split_count = 0_usize;
    let mut cursor = 0_usize;
    for (t, tri) in tris.iter().enumerate() {
        let group = (!groups.is_empty()).then(|| groups.slot(t)).transpose()?;
        let first_he = t * 3;
        while splits
            .get(cursor)
            .is_some_and(|&(he, _)| usize::try_from(he).is_ok_and(|h| h < first_he))
        {
            cursor += 1;
        }
        let hit = splits.get(cursor).and_then(|(he, points)| {
            let he_u = usize::try_from(*he).ok()?;
            (he_u / 3 == t).then_some((he_u % 3, points))
        });
        let Some((k, points)) = hit else {
            next.push(*tri);
            if let Some(&g) = group {
                next_groups.push(g);
            }
            continue;
        };
        let apex = corner(tri, (k + 2) % 3)?;
        let mut previous = corner(tri, k)?;
        for point in points {
            next.push([previous, point.vertex, apex]);
            if let Some(&g) = group {
                next_groups.push(g);
            }
            previous = point.vertex;
        }
        next.push([previous, corner(tri, (k + 1) % 3)?, apex]);
        if let Some(&g) = group {
            next_groups.push(g);
        }
        split_count += points.len();
    }
    Ok(Some(Repaired {
        tris: next,
        groups: next_groups,
        splits: split_count,
    }))
}

/// Merge the end points of unpaired edges that lie within `tolerance` of each
/// other, so that a crack narrower than the weld closes. Triangles that
/// collapse are dropped; optional `groups` stay aligned. Returns the triangles
/// and the number of points merged away, or `None` when nothing merges.
pub(super) fn close_cracks(
    positions: &[V3],
    tris: &[[u32; 3]],
    groups: &[u32],
    tolerance: f64,
    open_he: &[u32],
) -> Result<Option<Repaired>, MeshBrepError> {
    let mut open_verts: Vec<u32> = Vec::with_capacity(open_he.len() * 2);
    for &he in open_he {
        let he_u = to_usize(he)?;
        let tri = tris.slot(he_u / 3)?;
        open_verts.push(corner(tri, he_u % 3)?);
        open_verts.push(corner(tri, (he_u % 3 + 1) % 3)?);
    }
    open_verts.sort_unstable();
    open_verts.dedup();
    let (reps, merged) = weld::weld_subset(positions, &open_verts, tolerance)?;
    if merged == 0 {
        return Ok(None);
    }
    let remap = |v: u32| -> Result<u32, MeshBrepError> {
        match open_verts.binary_search(&v) {
            Ok(slot) => Ok(*reps.slot(slot)?),
            Err(_) => Ok(v),
        }
    };
    let mut out: Vec<[u32; 3]> = Vec::with_capacity(tris.len());
    let mut out_groups: Vec<u32> = if groups.is_empty() {
        Vec::new()
    } else {
        Vec::with_capacity(tris.len())
    };
    for (t, tri) in tris.iter().enumerate() {
        let [a, b, c] = *tri;
        let moved = [remap(a)?, remap(b)?, remap(c)?];
        if moved[0] != moved[1] && moved[1] != moved[2] && moved[0] != moved[2] {
            out.push(moved);
            if !groups.is_empty() {
                out_groups.push(*groups.slot(t)?);
            }
        }
    }
    Ok(Some(Repaired {
        tris: out,
        groups: out_groups,
        splits: merged,
    }))
}
