// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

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

/// One indexed display triangulation with aligned optional node attributes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextTriangulation {
    /// Chordal deflection.
    pub(crate) deflection: NonNegativeReal,
    nodes: Vec<FinitePoint3>,
    uv_nodes: Option<PerNode<FinitePoint2>>,
    triangles: Vec<[u32; 3]>,
    normals: Option<PerNode<FiniteVector3>>,
}

impl TextTriangulation {
    /// Admits attributes with exactly one value per node.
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
            if triangle.iter().any(|&index| {
                index == 0 || usize::try_from(index).map_or(true, |index| index > node_count)
            }) {
                return Err("triangles node index is out of bounds".to_owned());
            }
            *triangle = triangle.map(|index| index - 1);
        }
        Ok(triangles)
    }

    /// Returns ordered model-space vertices.
    pub(crate) fn nodes(&self) -> &[FinitePoint3] {
        &self.nodes
    }

    /// Returns zero-based triangle indices.
    pub(crate) fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    #[cfg(test)]
    /// Returns optional UV coordinates in node order.
    pub(super) fn uv_nodes(&self) -> Option<&[FinitePoint2]> {
        self.uv_nodes.as_ref().map(|values| values.0.as_slice())
    }

    /// Returns optional normals in node order.
    pub(crate) fn normals(&self) -> Option<&[FiniteVector3]> {
        self.normals.as_ref().map(|values| values.0.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, FiniteVector3};

    use super::TextTriangulation;

    #[test]
    fn a_triangle_names_the_nodes_by_one_based_index() {
        let read = |triangle| {
            TextTriangulation::try_new(
                FiniteReal::ZERO,
                vec![FinitePoint3::ZERO; 3],
                None,
                vec![triangle],
                None,
            )
        };
        assert_eq!(read([1, 2, 3]).unwrap().triangles(), [[0, 1, 2]]);
        assert!(read([0, 1, 1]).is_err());
        assert!(read([1, 4, 1]).is_err());
    }

    #[test]
    fn a_negative_deflection_is_refused() {
        let error = TextTriangulation::try_new(
            FiniteReal::new(-1.0).unwrap(),
            vec![FinitePoint3::ZERO],
            None,
            Vec::new(),
            None,
        )
        .unwrap_err();
        assert!(error.contains("chordal_deflection must be finite and non-negative"));
    }

    #[test]
    fn an_attribute_table_has_one_value_per_node() {
        let read = |uv_nodes, normals| {
            TextTriangulation::try_new(
                FiniteReal::ZERO,
                vec![FinitePoint3::ZERO],
                Some(uv_nodes),
                Vec::new(),
                Some(normals),
            )
        };
        let uv = FinitePoint2::from_coordinates(FiniteReal::ZERO, FiniteReal::ZERO);
        let normal =
            FiniteVector3::from_components(FiniteReal::ZERO, FiniteReal::ZERO, FiniteReal::ONE);
        assert!(read(vec![uv], vec![normal]).is_ok());
        assert!(read(vec![], vec![normal]).unwrap_err().contains("uv_nodes"));
        assert!(read(vec![uv], vec![]).unwrap_err().contains("normals"));
    }
}
