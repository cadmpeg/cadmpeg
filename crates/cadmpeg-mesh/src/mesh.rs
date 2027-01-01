// SPDX-License-Identifier: Apache-2.0
//! Indexed triangle meshes and the joining of their vertices.

use std::collections::HashMap;

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

const POLYGON_CLIP_LIMIT: usize = 4096;

/// A named triangle mesh in millimetres.
#[derive(Debug, Clone, Default)]
pub struct Mesh {
    /// The name that the file or the document states.
    pub name: Option<String>,
    /// The vertices.
    pub positions: Vec<Point3>,
    /// The vertex indices of each triangle.
    pub triangles: Vec<[u32; 3]>,
}

fn bits(point: Point3) -> [u64; 3] {
    [point.x, point.y, point.z].map(|value| (value + 0.0).to_bits())
}

fn cell(point: Point3, size: f64) -> [i64; 3] {
    [point.x, point.y, point.z].map(|value| {
        cadmpeg_core::convert::truncate_f64_to_i64((value / size).floor()).unwrap_or(i64::MAX - 1)
    })
}

fn distance(a: Point3, b: Point3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

impl Mesh {
    /// An empty mesh with `name`.
    #[must_use]
    pub fn named(name: Option<String>) -> Self {
        Self {
            name,
            ..Self::default()
        }
    }

    pub(crate) fn corner(&self, vertex: u32) -> Option<Point3> {
        self.positions.get(index_from_u32(vertex)).copied()
    }

    /// Adds a vertex and returns its index.
    ///
    /// # Errors
    ///
    /// Refuses a vertex past the `u32` range.
    pub fn push_vertex(&mut self, point: Point3) -> Result<u32, CodecError> {
        let index = u32::try_from(self.positions.len()).map_err(|_| {
            CodecError::NotImplemented("the mesh exceeds the u32 vertex range".to_owned())
        })?;
        self.positions.push(point);
        Ok(index)
    }

    /// Adds the triangles of a polygon.
    pub fn push_polygon(&mut self, ring: &[u32]) {
        if let [a, b, c] = ring {
            self.triangles.push([*a, *b, *c]);
            return;
        }
        let points: Vec<Point3> = ring.iter().filter_map(|at| self.corner(*at)).collect();
        if points.len() != ring.len() {
            return;
        }
        let mut cut = Vec::new();
        cadmpeg_tessellate::polygon(&points, POLYGON_CLIP_LIMIT, &mut cut);
        self.triangles
            .extend(cut.into_iter().map(|corners| corners.map(|at| ring[at])));
    }

    /// Drops every triangle that names an absent or non-finite vertex, and
    /// returns their number.
    pub(crate) fn drop_invalid(&mut self) -> usize {
        let before = self.triangles.len();
        let finite: Vec<bool> = self
            .positions
            .iter()
            .map(|point| point.x.is_finite() && point.y.is_finite() && point.z.is_finite())
            .collect();
        self.triangles.retain(|corners| {
            corners
                .iter()
                .all(|at| finite.get(index_from_u32(*at)).copied().unwrap_or(false))
        });
        self.compact();
        before - self.triangles.len()
    }

    fn compact(&mut self) {
        let mut renumbered: Vec<Option<u32>> = vec![None; self.positions.len()];
        let mut positions = Vec::new();
        let mut next = 0_u32;
        for corners in &mut self.triangles {
            for at in corners {
                let old = index_from_u32(*at);
                let new = *renumbered[old].get_or_insert_with(|| {
                    let taken = next;
                    next += 1;
                    positions.push(self.positions[old]);
                    taken
                });
                *at = new;
            }
        }
        self.positions = positions;
    }

    fn remap(&mut self, target: &[u32]) {
        for corners in &mut self.triangles {
            *corners = corners.map(|at| target[index_from_u32(at)]);
        }
        self.triangles
            .retain(|[a, b, c]| a != b && b != c && a != c);
        self.compact();
    }

    /// Joins the vertices with equal coordinates and drops the triangles
    /// that lose their area.
    pub(crate) fn weld_equal(&mut self) {
        let mut first: HashMap<[u64; 3], u32> = HashMap::with_capacity(self.positions.len());
        let mut target = Vec::with_capacity(self.positions.len());
        for (at, point) in (0_u32..).zip(&self.positions) {
            target.push(*first.entry(bits(*point)).or_insert(at));
        }
        self.remap(&target);
    }

    /// The number of triangle sides that no opposite side answers.
    pub(crate) fn open_sides(&self) -> Vec<[u32; 2]> {
        let mut uses: HashMap<[u32; 2], i64> = HashMap::with_capacity(self.triangles.len() * 2);
        for [a, b, c] in &self.triangles {
            for [from, to] in [[*a, *b], [*b, *c], [*c, *a]] {
                let (side, step) = if from < to {
                    ([from, to], 1)
                } else {
                    ([to, from], -1)
                };
                *uses.entry(side).or_default() += step;
            }
        }
        let mut open: Vec<[u32; 2]> = uses
            .into_iter()
            .filter(|(_, sum)| *sum != 0)
            .map(|(side, _)| side)
            .collect();
        open.sort_unstable();
        open
    }

    /// Joins the vertices of open sides that lie within `tolerance`.
    pub(crate) fn weld_open(&mut self, tolerance: f64) {
        let mut vertices: Vec<u32> = self.open_sides().into_iter().flatten().collect();
        vertices.sort_unstable();
        vertices.dedup();
        if vertices.is_empty() || !tolerance.is_finite() || tolerance <= 0.0 {
            return;
        }
        let mut target: Vec<u32> = (0_u32..).take(self.positions.len()).collect();
        let mut cells: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        for vertex in vertices {
            let point = self.positions[index_from_u32(vertex)];
            let [x, y, z] = cell(point, tolerance);
            let mut near: Option<(f64, u32)> = None;
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for other in cells.get(&[x + dx, y + dy, z + dz]).into_iter().flatten() {
                            let gap = distance(point, self.positions[index_from_u32(*other)]);
                            if gap <= tolerance && near.is_none_or(|(best, _)| gap < best) {
                                near = Some((gap, *other));
                            }
                        }
                    }
                }
            }
            if let Some((_, other)) = near {
                target[index_from_u32(vertex)] = other;
            } else {
                cells.entry([x, y, z]).or_default().push(vertex);
            }
        }
        self.remap(&target);
    }

    /// The mesh at `placement`, with its sides turned where the placement
    /// mirrors them.
    #[must_use]
    pub fn placed(&self, placement: Transform) -> Option<Self> {
        let positions = self
            .positions
            .iter()
            .map(|point| {
                placement
                    .apply_point(*point)
                    .map(cadmpeg_ir::scalar::FinitePoint3::get)
            })
            .collect::<Option<Vec<_>>>()?;
        let mirrored = placement.orientation().is_some_and(|sign| sign < 0.0);
        let triangles = if mirrored {
            self.triangles
                .iter()
                .map(|[a, b, c]| [*a, *c, *b])
                .collect()
        } else {
            self.triangles.clone()
        };
        Some(Self {
            name: self.name.clone(),
            positions,
            triangles,
        })
    }

    /// Adds the triangles of `other`.
    ///
    /// # Errors
    ///
    /// Refuses a mesh past the `u32` vertex range.
    pub fn append(&mut self, other: &Self) -> Result<(), CodecError> {
        let base = u32::try_from(self.positions.len())
            .ok()
            .filter(|base| {
                u32::try_from(other.positions.len())
                    .is_ok_and(|count| base.checked_add(count).is_some())
            })
            .ok_or_else(|| {
                CodecError::NotImplemented("the mesh exceeds the u32 vertex range".to_owned())
            })?;
        self.positions.extend_from_slice(&other.positions);
        self.triangles.extend(
            other
                .triangles
                .iter()
                .map(|corners| corners.map(|at| at + base)),
        );
        Ok(())
    }

    /// The corners of `triangle`.
    ///
    /// # Panics
    ///
    /// Panics where a corner names no vertex of this mesh.
    #[must_use]
    pub fn corners(&self, triangle: [u32; 3]) -> [Point3; 3] {
        triangle.map(|at| self.positions[index_from_u32(at)])
    }
}

/// The area vector of a triangle, twice its area long.
pub(crate) fn area_vector([from, to, third]: [Point3; 3]) -> [f64; 3] {
    let along = [to.x - from.x, to.y - from.y, to.z - from.z];
    let across = [third.x - from.x, third.y - from.y, third.z - from.z];
    [
        along[1] * across[2] - along[2] * across[1],
        along[2] * across[0] - along[0] * across[2],
        along[0] * across[1] - along[1] * across[0],
    ]
}

/// The unit normal of a triangle, or zero where it has no area.
#[must_use]
pub fn unit_normal(corners: [Point3; 3]) -> [f64; 3] {
    let [x, y, z] = area_vector(corners);
    let norm = (x * x + y * y + z * z).sqrt();
    if norm > 0.0 && norm.is_finite() {
        [x / norm, y / norm, z / norm]
    } else {
        [0.0; 3]
    }
}
