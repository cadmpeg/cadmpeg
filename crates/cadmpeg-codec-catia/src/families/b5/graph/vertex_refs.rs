//! Vertex tables and admitted edge bindings.

use super::super::vecmath::coordinates;
use super::B5LogicalVertex;
use cadmpeg_ir::units::FinitePoint3;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(in crate::families) enum B5VertexRef {
    /// Raw `05 08 01` vertex-table index.
    Raw(usize),
    /// Native `5d` logical-vertex index.
    Logical(usize),
}

impl B5VertexRef {
    pub(in crate::families::b5) const fn combined_index(self, raw_count: usize) -> usize {
        match self {
            Self::Raw(index) => index,
            Self::Logical(index) => raw_count + index,
        }
    }

    fn point(self, vertices: &B5Vertices) -> [f64; 3] {
        coordinates(match self {
            Self::Raw(index) => vertices.raw[index],
            Self::Logical(index) => vertices.logical[index].point,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::families) struct B5Vertices {
    raw: Vec<FinitePoint3>,
    logical: Vec<B5LogicalVertex>,
    edges: BTreeMap<u32, [B5VertexRef; 2]>,
}

impl B5Vertices {
    pub(in crate::families) fn try_new(
        raw: Vec<FinitePoint3>,
        logical: Vec<B5LogicalVertex>,
        edges: BTreeMap<u32, [B5VertexRef; 2]>,
    ) -> Result<Self, &'static str> {
        raw.len()
            .checked_add(logical.len())
            .ok_or("vertex table count overflow")?;
        if edges
            .values()
            .flatten()
            .any(|vertex| !Self::in_range(*vertex, raw.len(), logical.len()))
        {
            return Err("edge_vertices references a missing vertex row");
        }
        Ok(Self {
            raw,
            logical,
            edges,
        })
    }

    fn in_range(vertex: B5VertexRef, raw_count: usize, logical_count: usize) -> bool {
        match vertex {
            B5VertexRef::Raw(index) => index < raw_count,
            B5VertexRef::Logical(index) => index < logical_count,
        }
    }

    pub(in crate::families) fn raw_points(&self) -> &[FinitePoint3] {
        &self.raw
    }

    pub(in crate::families) fn logical_vertices(&self) -> &[B5LogicalVertex] {
        &self.logical
    }

    pub(in crate::families::b5) fn edges(&self) -> &BTreeMap<u32, [B5VertexRef; 2]> {
        &self.edges
    }

    pub(in crate::families::b5) fn edge_points(&self, edge: u32) -> Option<[[f64; 3]; 2]> {
        Some(self.edges.get(&edge)?.map(|vertex| vertex.point(self)))
    }

    #[cfg(test)]
    pub(in crate::families::b5) fn insert_edge(
        &mut self,
        edge: u32,
        vertices: [B5VertexRef; 2],
    ) -> Result<(), &'static str> {
        if vertices
            .iter()
            .any(|vertex| !Self::in_range(*vertex, self.raw.len(), self.logical.len()))
        {
            return Err("edge_vertices references a missing vertex row");
        }
        self.edges.insert(edge, vertices);
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::families::b5) fn remove_edge(&mut self, edge: u32) {
        self.edges.remove(&edge);
    }

    #[cfg(test)]
    pub(in crate::families::b5) fn push_raw(&mut self, point: FinitePoint3) {
        self.raw.push(point);
    }
}

#[cfg(test)]
mod tests {
    use super::super::B5LogicalVertex;
    use super::{B5VertexRef, B5Vertices};
    use std::collections::BTreeMap;

    #[test]
    fn vertex_binding_admission_keeps_raw_and_logical_bounds_separate() {
        let logical = vec![B5LogicalVertex {
            object_id: 10,
            point: crate::test_support::test_b5::point([1.0, 0.0, 0.0]),
        }];
        assert!(B5Vertices::try_new(
            vec![crate::test_support::test_b5::point([0.0; 3])],
            logical.clone(),
            BTreeMap::from([(1, [B5VertexRef::Raw(1); 2])])
        )
        .is_err());
        assert!(B5Vertices::try_new(
            vec![crate::test_support::test_b5::point([0.0; 3])],
            logical.clone(),
            BTreeMap::from([(1, [B5VertexRef::Logical(1); 2])])
        )
        .is_err());
        let mut vertices = B5Vertices::try_new(
            vec![crate::test_support::test_b5::point([0.0; 3])],
            logical,
            BTreeMap::from([(1, [B5VertexRef::Raw(0), B5VertexRef::Logical(0)])]),
        )
        .expect("vertex references select existing rows");
        let original = vertices.clone();
        assert!(vertices
            .insert_edge(1, [B5VertexRef::Logical(1); 2])
            .is_err());
        assert_eq!(vertices, original);
        assert_eq!(vertices.edge_points(1), Some([[0.0; 3], [1.0, 0.0, 0.0]]));
        assert_eq!(
            vertices.edges()[&1].map(|vertex| vertex.combined_index(vertices.raw_points().len())),
            [0, 1]
        );
    }
}
