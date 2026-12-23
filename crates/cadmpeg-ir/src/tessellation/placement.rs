// SPDX-License-Identifier: Apache-2.0
//! Place a mesh by a transform.

use super::{
    ChannelAddressing, ColorAddressing, ShadedTriangle, Tessellation, TessellationMesh,
    TextureCoordinateAddressing,
};
use crate::math::Vector3;
use crate::scalar::PositiveReal;
use crate::transform::Transform;
use crate::units::{FinitePoint3, FiniteVector3, UnitVector3};

/// The coordinates in which the source's triangle order gives the outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindingFrame {
    /// The mesh's own coordinates. A placement that reverses orientation turns
    /// each triangle, so the triangles and the normals keep the same side.
    Mesh,
    /// The placed coordinates. The placement keeps the triangle order.
    Placed,
}

/// The part of a mesh that a transform cannot place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MeshPlacementError {
    /// A vertex leaves the finite range.
    #[error("a placed mesh vertex is not finite")]
    Vertex,
    /// The transform is singular, so it gives a normal no direction.
    #[error("a singular placement gives a mesh normal no direction")]
    Normal,
    /// The scaled chordal deflection leaves the finite range.
    #[error("the placed chordal deflection is not finite")]
    Deflection,
}

impl Tessellation {
    /// The tessellation in the coordinates that `placement` maps its own to.
    ///
    /// The mesh is placed as [`TessellationMesh::placed`] states. The chordal
    /// deflection takes the greatest stretch of the map. A turned triangle
    /// turns the corner data of its channels, texture coordinates and colours.
    /// The other owned data does not depend on the coordinates.
    pub fn placed(
        self,
        placement: Transform,
        winding: WindingFrame,
    ) -> Result<Self, MeshPlacementError> {
        let chordal_deflection = self
            .chordal_deflection
            .map(
                |deflection| match PositiveReal::new(placement.largest_stretch()) {
                    Some(stretch) => deflection.scaled(stretch),
                    None => None,
                },
            )
            .map(|scaled| scaled.ok_or(MeshPlacementError::Deflection))
            .transpose()?;
        let mut placed = Self {
            mesh: self.mesh.placed(placement, winding)?,
            chordal_deflection,
            ..self
        };
        if turns_triangles(placement, winding) {
            for channel in &mut placed.channels {
                if let ChannelAddressing::Corner { indices } = &mut channel.addressing {
                    turn_corners(indices);
                }
            }
            for set in &mut placed.texture_coordinates {
                if set.addressing == TextureCoordinateAddressing::Corner {
                    turn_corners(&mut set.values);
                }
            }
            if let Some(colors) = &mut placed.colors {
                if colors.addressing == ColorAddressing::Corner {
                    turn_corners(&mut colors.values);
                }
            }
        }
        Ok(placed)
    }
}

impl TessellationMesh<FinitePoint3, FiniteVector3> {
    /// The mesh in the coordinates that `placement` maps its own to.
    ///
    /// Each vertex takes the map and each normal its inverse transpose, of
    /// unit length. A normal of zero length states no direction and stays
    /// zero. Where `winding` and the map turn the triangles, a strip mesh
    /// becomes a triangle list with the same vertices and triangle ordinals.
    pub fn placed(
        self,
        placement: Transform,
        winding: WindingFrame,
    ) -> Result<Self, MeshPlacementError> {
        let mut normal_map = None;
        let placed = self
            .try_map_points(|point| {
                placement
                    .apply_point(point.get())
                    .ok_or(MeshPlacementError::Vertex)
            })?
            .try_map_normals(|normal| {
                normal_map
                    .get_or_insert_with(|| NormalMap::of(placement))
                    .apply(normal)
            })?;
        Ok(if turns_triangles(placement, winding) {
            placed.turned_over()
        } else {
            placed
        })
    }

    /// The mesh with the opposite corner order in each triangle.
    fn turned_over(self) -> Self {
        let turned = |triangles: Vec<[u32; 3]>| {
            triangles
                .into_iter()
                .map(|[first, second, third]| [first, third, second])
                .collect()
        };
        match self {
            Self::List {
                vertices,
                triangles,
            } => Self::List {
                vertices,
                triangles: turned(triangles),
            },
            Self::ShadedList {
                vertices,
                triangles,
            } => Self::ShadedList {
                vertices,
                triangles: turned(triangles),
            },
            Self::CornerShadedList {
                vertices,
                triangles,
            } => Self::CornerShadedList {
                vertices,
                triangles: triangles
                    .into_iter()
                    .map(|triangle| {
                        let [first, second, third] = triangle.corners;
                        let [at_first, at_second, at_third] = triangle.normals;
                        ShadedTriangle {
                            corners: [first, third, second],
                            normals: [at_first, at_third, at_second],
                        }
                    })
                    .collect(),
            },
            Self::Strips { .. } => Self::List {
                triangles: turned(self.triangles()),
                vertices: self.vertices(),
            },
            Self::ShadedStrips { ref strips } => Self::ShadedList {
                triangles: turned(self.triangles()),
                vertices: strips
                    .as_slice()
                    .iter()
                    .flat_map(|strip| strip.vertices().iter().copied())
                    .collect(),
            },
        }
    }
}

/// Whether placing by `placement` turns each triangle.
fn turns_triangles(placement: Transform, winding: WindingFrame) -> bool {
    winding == WindingFrame::Mesh && placement.orientation().is_some_and(|sign| sign < 0.0)
}

/// Exchange the values of the last two corners of each triangle.
fn turn_corners<T>(values: &mut [T]) {
    for corners in values.chunks_exact_mut(3) {
        corners.swap(1, 2);
    }
}

/// The map of normals under a transform.
struct NormalMap {
    placement: Transform,
    /// The columns of a positive multiple of the inverse transpose of the
    /// linear part; zero where the map is singular.
    columns: [Vector3; 3],
}

impl NormalMap {
    fn of(placement: Transform) -> Self {
        let [x, y, z] = placement.linear_columns().map(FiniteVector3::get);
        let cofactors = [y.cross(z), z.cross(x), x.cross(y)];
        let largest = cofactors
            .iter()
            .fold(0.0, |largest, column| column.norm().max(largest));
        // The inverse transpose is the cofactor matrix over the determinant.
        let scale = placement.orientation().unwrap_or(0.0) / largest;
        Self {
            placement,
            columns: cofactors.map(|column| column.scale(scale)),
        }
    }

    fn apply(&self, normal: FiniteVector3) -> Result<FiniteVector3, MeshPlacementError> {
        let raw = normal.get();
        let [x, y, z] = self.columns;
        let image = x.scale(raw.x) + y.scale(raw.y) + z.scale(raw.z);
        if let Some(unit) = UnitVector3::normalized(image) {
            return Ok(unit.into());
        }
        if raw == Vector3::new(0.0, 0.0, 0.0) {
            return Ok(normal);
        }
        // The cofactors of a very large or very small map leave the range of
        // f64; the exact map does not.
        self.placement
            .apply_normal(raw)
            .map(FiniteVector3::from)
            .ok_or(MeshPlacementError::Normal)
    }
}

#[cfg(test)]
mod tests;
