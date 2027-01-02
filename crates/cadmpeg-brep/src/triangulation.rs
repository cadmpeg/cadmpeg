// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

#[derive(Debug, Clone, PartialEq)]
struct PerNode<T>(Vec<T>);

impl<T> PerNode<T> {
    fn try_new(values: Vec<T>, count: usize, field: &str) -> Result<Self, String> {
        if values.len() != count {
            return Err(format!("{field} length must equal nodes length"));
        }
        Ok(Self(values))
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed face triangulation mesh with optional UVs and normals.
pub struct TextTriangulation {
    /// Deflection field value.
    pub deflection: NonNegativeReal,
    nodes: Vec<FinitePoint3>,
    uv_nodes: Option<PerNode<FinitePoint2>>,
    triangles: Vec<[u32; 3]>,
    normals: Option<PerNode<FiniteVector3>>,
}

impl TextTriangulation {
    pub(super) fn try_new(
        deflection: FiniteReal,
        nodes: Vec<FinitePoint3>,
        uv_nodes: Option<Vec<FinitePoint2>>,
        triangles: Vec<[u32; 3]>,
        normals: Option<Vec<FiniteVector3>>,
    ) -> Result<Self, String> {
        let triangles = Self::checked_triangles(triangles, nodes.len())?;
        let uv_nodes = uv_nodes
            .map(|values| PerNode::try_new(values, nodes.len(), "uv_nodes"))
            .transpose()?;
        let normals = normals
            .map(|values| PerNode::try_new(values, nodes.len(), "normals"))
            .transpose()?;
        let deflection = NonNegativeReal::from_finite(deflection)
            .ok_or_else(|| "chordal_deflection must be finite and non-negative".to_owned())?;
        Ok(Self {
            deflection,
            nodes,
            uv_nodes,
            triangles,
            normals,
        })
    }

    fn checked_triangles(
        mut triangles: Vec<[u32; 3]>,
        node_count: usize,
    ) -> Result<Vec<[u32; 3]>, String> {
        for triangle in &mut triangles {
            for index in triangle {
                let Some(zero_based) = index.checked_sub(1).filter(|&zero_based| {
                    usize::try_from(zero_based).is_ok_and(|pos| pos < node_count)
                }) else {
                    return Err("triangles node index is out of bounds".to_owned());
                };
                *index = zero_based;
            }
        }
        Ok(triangles)
    }

    /// Returns triangle vertex positions.
    pub fn nodes(&self) -> &[FinitePoint3] {
        &self.nodes
    }

    /// Returns zero-based triangle vertex index triples.
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Returns per-node surface UV coordinates, when stored.
    pub fn uv_nodes(&self) -> Option<&[FinitePoint2]> {
        self.uv_nodes.as_ref().map(|values| values.0.as_slice())
    }

    /// Returns per-node surface normals, when stored.
    pub fn normals(&self) -> Option<&[FiniteVector3]> {
        self.normals.as_ref().map(|values| values.0.as_slice())
    }
}
