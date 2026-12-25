//! Vertex tables and admitted edge bindings.

use super::super::vecmath::coordinates;
use super::B5LogicalVertex;
use cadmpeg_ir::units::FinitePoint3;
use std::collections::BTreeMap;

/// An endpoint in the raw or logical vertex table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(in crate::families) enum B5VertexRef {
    /// Raw `05 08 01` vertex-table index.
    Raw(usize),
    /// Native `5d` logical-vertex index.
    Logical(usize),
}

impl B5VertexRef {
    /// Combined ordinal used by emitted point and vertex identities.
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

/// Vertex coordinates and edge references admitted against their table bounds.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::families) struct B5Vertices {
    raw: Vec<FinitePoint3>,
    logical: Vec<B5LogicalVertex>,
    edges: BTreeMap<u32, [B5VertexRef; 2]>,
}

impl B5Vertices {
    /// Admit vertex tables and references that select existing rows.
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

    /// Raw vertex coordinates in source order.
    pub(in crate::families) fn raw_points(&self) -> &[FinitePoint3] {
        &self.raw
    }

    /// Logical vertices in native identity order.
    pub(in crate::families) fn logical_vertices(&self) -> &[B5LogicalVertex] {
        &self.logical
    }

    /// Admitted per-edge endpoint references.
    pub(in crate::families::b5) fn edges(&self) -> &BTreeMap<u32, [B5VertexRef; 2]> {
        &self.edges
    }

    /// Endpoint coordinates for an admitted edge binding.
    pub(in crate::families::b5) fn edge_points(&self, edge: u32) -> Option<[[f64; 3]; 2]> {
        Some(self.edges.get(&edge)?.map(|vertex| vertex.point(self)))
    }
}
