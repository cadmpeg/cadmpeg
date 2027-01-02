// SPDX-License-Identifier: Apache-2.0
//! Source tessellation retained alongside exact boundary representation.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::assets::AssetId;
use crate::design::refs::StateRef;
use crate::ids::{BodyId, FaceId, PmiId, ProductDefinitionId, TessellationId};
use crate::math::{Point3, Vector3};
use crate::provenance::SourceObjectAssociation;
use crate::scalar::FinitePoint2;
use crate::scalar::NonNegativeReal;
use crate::scalar::{FinitePoint3, FiniteVector3};
use crate::topology::Color;
use cadmpeg_core::text::NonBlankString;

/// Admission error in a tessellation mesh or channel carrier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TessellationError {
    /// A mesh or channel value the carrier cannot admit. The carrier states
    /// this case; an outside caller states only [`Self::EditRefused`].
    #[non_exhaustive]
    Admission(String),
    /// An edit closure refused the value it was given, stating its own reason.
    EditRefused(String),
}

impl std::fmt::Display for TessellationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Admission(message) | Self::EditRefused(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for TessellationError {}

fn tessellation_error(message: impl Into<String>) -> TessellationError {
    TessellationError::Admission(message.into())
}

/// One mesh vertex carrying its shading normal.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ShadedVertex<P = Point3, N = Vector3> {
    /// Vertex position in document units.
    pub position: P,
    /// Shading normal at this vertex.
    pub normal: N,
}

/// One triangle carrying a shading normal at each of its corners.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ShadedTriangle<N = Vector3> {
    /// Zero-based vertex indices, with source winding preserved.
    pub corners: [u32; 3],
    /// Shading normal at each corner, in corner order.
    pub normals: [N; 3],
}

/// One triangle strip: the vertices it spans, at least three of them.
///
/// A strip of one or two vertices spans no triangle, so it is not a strip at
/// all; the mint refuses it and [`Self::triangle_count`] subtracts without a
/// clamp on a length the type proved is at least three.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{V}Strip"))]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
pub struct Strip<V>(Vec<V>);

impl<V> Strip<V> {
    /// A strip over `vertices`, absent below three.
    #[must_use]
    pub fn new(vertices: Vec<V>) -> Option<Self> {
        (vertices.len() >= 3).then_some(Self(vertices))
    }

    /// The strip's vertices in strip order.
    #[must_use]
    pub fn vertices(&self) -> &[V] {
        &self.0
    }

    /// The strip's vertices in strip order, for editing in place.
    pub fn vertices_mut(&mut self) -> &mut [V] {
        &mut self.0
    }

    /// The triangles this strip expands to: two fewer than its vertices.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.0.len() - 2
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Strip<V> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        cadmpeg_core::absent_key::deserialize_validated(
            deserializer,
            Self::new,
            "tessellation strip spans no triangle",
        )
    }
}

/// One or more triangle strips.
///
/// The vector is private and never empty, so "the mesh is a flat triangle
/// list" has no second spelling inside a strip mesh. The mint also proves the
/// strips span no more vertices than a `u32` index can name, so expanding them
/// into triangles is total.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "{V}Strips"))]
#[serde(transparent)]
#[derive(cadmpeg_derive::Identities)]
pub struct Strips<V>(Vec<Strip<V>>);

impl<V> Strips<V> {
    /// The strips in mesh order, absent when there are none and absent when
    /// they span more vertices than a `u32` index can name.
    #[must_use]
    pub fn new(strips: Vec<Strip<V>>) -> Option<Self> {
        if strips.is_empty() {
            return None;
        }
        let span = strips.iter().try_fold(0u64, |total, strip| {
            total.checked_add(cadmpeg_core::decode::u64_from_index(strip.vertices().len()))
        })?;
        u32::try_from(span).is_ok().then_some(Self(strips))
    }

    /// The strips in mesh order.
    #[must_use]
    pub fn as_slice(&self) -> &[Strip<V>] {
        &self.0
    }

    /// Every strip vertex in mesh order, for editing in place.
    ///
    /// The narrow write route: a caller reaches the vertices and never a
    /// strip, so the vertex span the mint proved a `u32` index can name
    /// stays the span the strips hold.
    pub fn vertices_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.iter_mut().flat_map(Strip::vertices_mut)
    }

    fn try_map<W, E>(self, mut map: impl FnMut(V) -> Result<W, E>) -> Result<Strips<W>, E> {
        self.0
            .into_iter()
            .map(|strip| {
                strip
                    .0
                    .into_iter()
                    .map(&mut map)
                    .collect::<Result<Vec<_>, E>>()
                    .map(Strip)
            })
            .collect::<Result<Vec<_>, E>>()
            .map(Strips)
    }
}

impl<V> Strips<V> {
    /// Total number of vertices across all strips.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.0.iter().map(|strip| strip.vertices().len()).sum()
    }

    /// Total number of triangles across all strips.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.0.iter().map(Strip::triangle_count).sum()
    }

    /// Cut a flat vertex lane into the strips `spans` names.
    ///
    /// A source that states its strip spans beside one vertex array pairs the
    /// two here, once, at the decode boundary: the result is absent when a
    /// span the lane cannot fill, a span below three, or a vertex the spans do
    /// not consume.
    #[must_use]
    pub fn from_spans(vertices: Vec<V>, spans: &[u32]) -> Option<Self> {
        let mut remaining = vertices.into_iter();
        let mut strips = Vec::new();
        for span in spans {
            let span = usize::try_from(*span).ok()?;
            let run: Vec<V> = remaining.by_ref().take(span).collect();
            if run.len() != span {
                return None;
            }
            strips.push(Strip::new(run)?);
        }
        if remaining.next().is_some() {
            return None;
        }
        Self::new(strips)
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Strips<V> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        cadmpeg_core::absent_key::deserialize_validated(
            deserializer,
            Self::new,
            "tessellation strip set is empty",
        )
    }
}

/// The mesh's vertices, triangles and shading normals.
///
/// The shading form is the wire's tag, so a mesh states per-vertex or
/// per-corner normals and never both, and never a normal run that does not
/// cover the mesh. A strip owns the vertices it spans, so a strip mesh states
/// neither a triangle list nor a vertex total: both are derived.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum TessellationMesh<P = Point3, N = Vector3> {
    /// Independent triangle list carrying no shading normals.
    List {
        /// Vertex positions in document units.
        vertices: Vec<P>,
        /// Zero-based vertex indices, with source winding preserved.
        triangles: Vec<[u32; 3]>,
    },
    /// Independent triangle list with one shading normal per vertex.
    ShadedList {
        /// Vertex rows, each carrying its shading normal.
        vertices: Vec<ShadedVertex<P, N>>,
        /// Zero-based vertex indices, with source winding preserved.
        triangles: Vec<[u32; 3]>,
    },
    /// Independent triangle list with one shading normal per triangle corner.
    CornerShadedList {
        /// Vertex positions in document units.
        vertices: Vec<P>,
        /// Triangle rows, each carrying its three corner normals.
        triangles: Vec<ShadedTriangle<N>>,
    },
    /// Triangle strips carrying no shading normals.
    Strips {
        /// Strips in mesh order; each spans the vertices it owns.
        strips: Strips<P>,
    },
    /// Triangle strips with one shading normal per vertex.
    ShadedStrips {
        /// Strips in mesh order; each spans the vertex rows it owns.
        strips: Strips<ShadedVertex<P, N>>,
    },
}

/// The two corners that every second triangle of a strip swaps, so that all
/// triangles keep the winding of the first one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripSwap {
    /// The first two: a turned triangle keeps its newest corner last.
    Leading,
    /// The last two: a turned triangle keeps its oldest corner first.
    Trailing,
}

/// The triangles of one strip over its corners.
pub fn strip_indices<T: Copy>(
    corners: impl IntoIterator<Item = T>,
    swap: StripSwap,
) -> impl Iterator<Item = [T; 3]> {
    let mut corners = corners.into_iter();
    let mut edge = corners.next().zip(corners.next());
    let mut turned = false;
    corners.filter_map(move |next| {
        let (first, second) = edge?;
        edge = Some((second, next));
        let triangle = match (turned, swap) {
            (false, _) => [first, second, next],
            (true, StripSwap::Leading) => [second, first, next],
            (true, StripSwap::Trailing) => [first, next, second],
        };
        turned = !turned;
        Some(triangle)
    })
}

/// The triangles of one fan: each side of the rim with the first corner.
pub fn fan_indices<T: Copy>(corners: impl IntoIterator<Item = T>) -> impl Iterator<Item = [T; 3]> {
    let mut corners = corners.into_iter();
    let mut spoke = corners.next().zip(corners.next());
    corners.filter_map(move |next| {
        let (hub, previous) = spoke?;
        spoke = Some((hub, next));
        Some([hub, previous, next])
    })
}

/// The rows of a vertex table that a cut mesh names, each with its number in
/// the cut table. It holds the used rows only, so its cost does not grow with
/// the table.
#[derive(Debug, Clone, Default)]
pub struct UsedVertices {
    table_rows: usize,
    numbers: BTreeMap<usize, u32>,
    rows: Vec<usize>,
}

impl UsedVertices {
    /// A table of `table_rows` rows with no used row. [`Self::number`] numbers
    /// the rows in the order of first use.
    #[must_use]
    pub fn new(table_rows: usize) -> Self {
        Self {
            table_rows,
            ..Self::default()
        }
    }

    /// The rows that `corners` name, numbered in table order. `None` when a
    /// corner is outside the table.
    #[must_use]
    pub fn in_table_order(
        table_rows: usize,
        corners: impl IntoIterator<Item = usize>,
    ) -> Option<Self> {
        let mut named = BTreeSet::new();
        for corner in corners {
            if corner >= table_rows {
                return None;
            }
            named.insert(corner);
        }
        let mut used = Self::new(table_rows);
        for row in named {
            used.number(row)?;
        }
        Some(used)
    }

    /// Start again with a table of `table_rows` rows.
    pub fn reset(&mut self, table_rows: usize) {
        self.table_rows = table_rows;
        self.numbers.clear();
        self.rows.clear();
    }

    /// The number of `row`; the first use gives it the next one. `None` when
    /// the row is outside the table or no `u32` can number it.
    pub fn number(&mut self, row: usize) -> Option<u32> {
        if row >= self.table_rows {
            return None;
        }
        match self.numbers.entry(row) {
            Entry::Occupied(known) => Some(*known.get()),
            Entry::Vacant(first) => {
                let number = u32::try_from(self.rows.len()).ok()?;
                self.rows.push(row);
                Some(*first.insert(number))
            }
        }
    }

    /// The number of `row`, if the row is used.
    #[must_use]
    pub fn get(&self, row: usize) -> Option<u32> {
        self.numbers.get(&row).copied()
    }

    /// The corners of one triangle in the cut table.
    pub fn triangle(&mut self, [a, b, c]: [usize; 3]) -> Option<[u32; 3]> {
        Some([self.number(a)?, self.number(b)?, self.number(c)?])
    }

    /// The table row of each number, in number order.
    #[must_use]
    pub fn rows(&self) -> &[usize] {
        &self.rows
    }
}

fn strip_triangles<V>(strips: &Strips<V>) -> Vec<[u32; 3]> {
    let mut triangles = Vec::new();
    let mut index = 0_u32;
    for strip in strips.as_slice() {
        let corners = strip.vertices().iter().map(|_| {
            let corner = index;
            index += 1;
            corner
        });
        triangles.extend(strip_indices(corners, StripSwap::Trailing));
    }
    triangles
}

/// A source's tessellation lanes do not pair.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TessellationLaneError {
    /// A stated per-vertex normal lane does not cover the vertex lane.
    #[error("{vertices} vertex/vertices against {normals} vertex normal(s)")]
    VertexNormalLane {
        /// Vertices the source stated.
        vertices: usize,
        /// Normals the source stated.
        normals: usize,
    },
    /// A stated per-corner normal lane does not cover the triangle corners.
    #[error("{corners} triangle corner(s) against {normals} corner normal(s)")]
    CornerNormalLane {
        /// Triangle corners the source stated: three per triangle.
        corners: usize,
        /// Normals the source stated.
        normals: usize,
    },
    /// The triangle count has no corner count: three times it overflows.
    #[error("{triangles} triangle(s) name more corners than an index can count")]
    CornerCountOverflow {
        /// Triangles the source stated.
        triangles: usize,
    },
    /// The stated strip spans do not cut the vertex lane into strips.
    ///
    /// A span below three spans no triangle, a span the lane cannot fill, a
    /// vertex the spans do not consume, an empty span list, and a strip set
    /// spanning more vertices than a `u32` index can name are all refused here.
    #[error("{spans} strip span(s) do not cut the vertex lane")]
    Strips {
        /// Spans the source stated.
        spans: usize,
    },
}

impl From<TessellationLaneError> for cadmpeg_core::CodecError {
    fn from(error: TessellationLaneError) -> Self {
        Self::Malformed(error.to_string())
    }
}

impl TessellationMesh {
    /// Pair a source's flat strip lanes into mesh rows.
    ///
    /// A display stream that states strip spans, vertex positions and vertex
    /// normals as separate lanes pairs them here. An unshaded mesh is stated by
    /// absence — `None` — not by an empty lane: a stated lane covers the
    /// vertices exactly, and `Some(vec![])` against a non-empty vertex lane is
    /// a length mismatch.
    ///
    /// # Errors
    ///
    /// Refuses a normal lane whose length differs from the vertex lane, naming
    /// both counts, and a strip set the spans cannot cut.
    pub fn from_strip_lanes(
        positions: Vec<Point3>,
        normals: Option<Vec<Vector3>>,
        spans: &[u32],
    ) -> Result<Self, TessellationLaneError> {
        let Some(normals) = normals else {
            let strips = Strips::from_spans(positions, spans)
                .ok_or(TessellationLaneError::Strips { spans: spans.len() })?;
            return Ok(Self::Strips { strips });
        };
        if normals.len() != positions.len() {
            return Err(TessellationLaneError::VertexNormalLane {
                vertices: positions.len(),
                normals: normals.len(),
            });
        }
        let rows = positions
            .into_iter()
            .zip(normals)
            .map(|(position, normal)| ShadedVertex { position, normal })
            .collect();
        let strips = Strips::from_spans(rows, spans)
            .ok_or(TessellationLaneError::Strips { spans: spans.len() })?;
        Ok(Self::ShadedStrips { strips })
    }
}

impl<P, N> TessellationMesh<P, N> {
    /// Pair a source's flat triangle-list lanes into mesh rows.
    ///
    /// An unshaded mesh is stated by absence — `None` — not by an empty lane.
    ///
    /// # Errors
    ///
    /// Refuses a normal lane whose length differs from the vertex lane, naming
    /// both counts.
    pub fn from_list_lanes(
        positions: Vec<P>,
        triangles: Vec<[u32; 3]>,
        normals: Option<Vec<N>>,
    ) -> Result<Self, TessellationLaneError> {
        let Some(normals) = normals else {
            return Ok(Self::List {
                vertices: positions,
                triangles,
            });
        };
        if normals.len() != positions.len() {
            return Err(TessellationLaneError::VertexNormalLane {
                vertices: positions.len(),
                normals: normals.len(),
            });
        }
        Ok(Self::ShadedList {
            vertices: positions
                .into_iter()
                .zip(normals)
                .map(|(position, normal)| ShadedVertex { position, normal })
                .collect(),
            triangles,
        })
    }
}

impl<P: Copy, N: Copy> TessellationMesh<P, N> {
    /// Vertex positions in mesh order.
    #[must_use]
    pub fn vertices(&self) -> Vec<P> {
        match self {
            Self::List { vertices, .. } | Self::CornerShadedList { vertices, .. } => {
                vertices.clone()
            }
            Self::ShadedList { vertices, .. } => {
                vertices.iter().map(|vertex| vertex.position).collect()
            }
            Self::Strips { strips } => strips
                .as_slice()
                .iter()
                .flat_map(|strip| strip.vertices().iter().copied())
                .collect(),
            Self::ShadedStrips { strips } => strips
                .as_slice()
                .iter()
                .flat_map(|strip| strip.vertices().iter().map(|vertex| vertex.position))
                .collect(),
        }
    }

    /// Visits each vertex position in mesh order without allocating.
    pub fn visit_vertices(&self, mut visit: impl FnMut(P)) {
        match self {
            Self::List { vertices, .. } | Self::CornerShadedList { vertices, .. } => {
                for vertex in vertices {
                    visit(*vertex);
                }
            }
            Self::ShadedList { vertices, .. } => {
                for vertex in vertices {
                    visit(vertex.position);
                }
            }
            Self::Strips { strips } => {
                for strip in strips.as_slice() {
                    for vertex in strip.vertices() {
                        visit(*vertex);
                    }
                }
            }
            Self::ShadedStrips { strips } => {
                for strip in strips.as_slice() {
                    for vertex in strip.vertices() {
                        visit(vertex.position);
                    }
                }
            }
        }
    }

    /// Number of vertices in the mesh.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        match self {
            Self::List { vertices, .. } | Self::CornerShadedList { vertices, .. } => vertices.len(),
            Self::ShadedList { vertices, .. } => vertices.len(),
            Self::Strips { strips } => strips.vertex_count(),
            Self::ShadedStrips { strips } => strips.vertex_count(),
        }
    }

    /// Zero-based triangle corner indices, with source winding preserved.
    ///
    /// A strip mesh derives its triangles from the strips it owns.
    #[must_use]
    pub fn triangles(&self) -> Vec<[u32; 3]> {
        match self {
            Self::List { triangles, .. } | Self::ShadedList { triangles, .. } => triangles.clone(),
            Self::CornerShadedList { triangles, .. } => {
                triangles.iter().map(|triangle| triangle.corners).collect()
            }
            Self::Strips { strips } => strip_triangles(strips),
            Self::ShadedStrips { strips } => strip_triangles(strips),
        }
    }

    /// Number of triangles in the mesh.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        match self {
            Self::List { triangles, .. } | Self::ShadedList { triangles, .. } => triangles.len(),
            Self::CornerShadedList { triangles, .. } => triangles.len(),
            Self::Strips { strips } => strips.triangle_count(),
            Self::ShadedStrips { strips } => strips.triangle_count(),
        }
    }

    fn lists_triangles(&self) -> bool {
        !matches!(self, Self::Strips { .. } | Self::ShadedStrips { .. })
    }

    fn has_normals(&self) -> bool {
        !matches!(self, Self::List { .. } | Self::Strips { .. })
    }

    /// Per-vertex shading normals; empty when the mesh carries none.
    #[must_use]
    pub fn vertex_normals(&self) -> Vec<N> {
        match self {
            Self::List { .. } | Self::CornerShadedList { .. } | Self::Strips { .. } => Vec::new(),
            Self::ShadedList { vertices, .. } => {
                vertices.iter().map(|vertex| vertex.normal).collect()
            }
            Self::ShadedStrips { strips } => strips
                .as_slice()
                .iter()
                .flat_map(|strip| strip.vertices().iter().map(|vertex| vertex.normal))
                .collect(),
        }
    }

    /// Per-corner shading normals in flattened triangle order; empty when the
    /// mesh carries none.
    #[must_use]
    pub fn corner_normals(&self) -> Vec<N> {
        match self {
            Self::List { .. }
            | Self::ShadedList { .. }
            | Self::Strips { .. }
            | Self::ShadedStrips { .. } => Vec::new(),
            Self::CornerShadedList { triangles, .. } => triangles
                .iter()
                .flat_map(|triangle| triangle.normals)
                .collect(),
        }
    }

    /// Strip spans in mesh order; empty when the mesh is a triangle list.
    #[must_use]
    pub fn strip_lengths(&self) -> Vec<u32> {
        let spans = |lengths: Vec<usize>| {
            lengths
                .into_iter()
                .filter_map(|length| u32::try_from(length).ok())
                .collect()
        };
        match self {
            Self::List { .. } | Self::ShadedList { .. } | Self::CornerShadedList { .. } => {
                Vec::new()
            }
            Self::Strips { strips } => spans(
                strips
                    .as_slice()
                    .iter()
                    .map(|strip| strip.vertices().len())
                    .collect(),
            ),
            Self::ShadedStrips { strips } => spans(
                strips
                    .as_slice()
                    .iter()
                    .map(|strip| strip.vertices().len())
                    .collect(),
            ),
        }
    }
}

impl<P, N> TessellationMesh<P, N> {
    /// Pair flat triangle corners and their optional normal lane into rows.
    ///
    /// The lane's values keep their admitted type. Absence means unshaded;
    /// a present lane has exactly three normals per triangle.
    pub fn from_corner_lanes(
        positions: Vec<P>,
        triangles: Vec<[u32; 3]>,
        corner_normals: Option<Vec<N>>,
    ) -> Result<Self, TessellationLaneError> {
        let Some(corner_normals) = corner_normals else {
            return Ok(Self::List {
                vertices: positions,
                triangles,
            });
        };
        let Some(corner_count) = triangles.len().checked_mul(3) else {
            return Err(TessellationLaneError::CornerCountOverflow {
                triangles: triangles.len(),
            });
        };
        if corner_normals.len() != corner_count {
            return Err(TessellationLaneError::CornerNormalLane {
                corners: corner_count,
                normals: corner_normals.len(),
            });
        }
        let mut normals = corner_normals.into_iter();
        let rows = triangles
            .into_iter()
            .map(|corners| {
                let triple: Vec<N> = normals.by_ref().take(3).collect();
                let normals = <[N; 3]>::try_from(triple).map_err(|short: Vec<_>| {
                    TessellationLaneError::CornerNormalLane {
                        corners: corner_count,
                        normals: short.len(),
                    }
                })?;
                Ok(ShadedTriangle { corners, normals })
            })
            .collect::<Result<Vec<_>, TessellationLaneError>>()?;
        Ok(Self::CornerShadedList {
            vertices: positions,
            triangles: rows,
        })
    }

    fn try_map_points<Q, E>(
        self,
        mut point: impl FnMut(P) -> Result<Q, E>,
    ) -> Result<TessellationMesh<Q, N>, E> {
        Ok(match self {
            Self::List {
                vertices,
                triangles,
            } => TessellationMesh::List {
                vertices: vertices.into_iter().map(point).collect::<Result<_, E>>()?,
                triangles,
            },
            Self::ShadedList {
                vertices,
                triangles,
            } => TessellationMesh::ShadedList {
                vertices: vertices
                    .into_iter()
                    .map(|vertex| {
                        Ok(ShadedVertex {
                            position: point(vertex.position)?,
                            normal: vertex.normal,
                        })
                    })
                    .collect::<Result<_, E>>()?,
                triangles,
            },
            Self::CornerShadedList {
                vertices,
                triangles,
            } => TessellationMesh::CornerShadedList {
                vertices: vertices.into_iter().map(point).collect::<Result<_, E>>()?,
                triangles,
            },
            Self::Strips { strips } => TessellationMesh::Strips {
                strips: strips.try_map(point)?,
            },
            Self::ShadedStrips { strips } => TessellationMesh::ShadedStrips {
                strips: strips.try_map(|vertex| {
                    Ok(ShadedVertex {
                        position: point(vertex.position)?,
                        normal: vertex.normal,
                    })
                })?,
            },
        })
    }

    fn try_map_normals<M, E>(
        self,
        mut normal: impl FnMut(N) -> Result<M, E>,
    ) -> Result<TessellationMesh<P, M>, E> {
        Ok(match self {
            Self::List {
                vertices,
                triangles,
            } => TessellationMesh::List {
                vertices,
                triangles,
            },
            Self::ShadedList {
                vertices,
                triangles,
            } => TessellationMesh::ShadedList {
                vertices: vertices
                    .into_iter()
                    .map(|vertex| {
                        Ok(ShadedVertex {
                            position: vertex.position,
                            normal: normal(vertex.normal)?,
                        })
                    })
                    .collect::<Result<_, E>>()?,
                triangles,
            },
            Self::CornerShadedList {
                vertices,
                triangles,
            } => TessellationMesh::CornerShadedList {
                vertices,
                triangles: triangles
                    .into_iter()
                    .map(|triangle| {
                        let [first, second, third] = triangle.normals;
                        Ok(ShadedTriangle {
                            corners: triangle.corners,
                            normals: [normal(first)?, normal(second)?, normal(third)?],
                        })
                    })
                    .collect::<Result<_, E>>()?,
            },
            Self::Strips { strips } => TessellationMesh::Strips { strips },
            Self::ShadedStrips { strips } => TessellationMesh::ShadedStrips {
                strips: strips.try_map(|vertex| {
                    Ok(ShadedVertex {
                        position: vertex.position,
                        normal: normal(vertex.normal)?,
                    })
                })?,
            },
        })
    }
}

impl TessellationMesh<FinitePoint3, FiniteVector3> {
    /// The mesh with raw positions and normals, for a reader that edits or
    /// writes them.
    #[must_use]
    pub fn into_raw(self) -> TessellationMesh {
        let Ok(positions) =
            self.try_map_points(|point| Ok::<_, std::convert::Infallible>(point.get()));
        let Ok(raw) =
            positions.try_map_normals(|normal| Ok::<_, std::convert::Infallible>(normal.get()));
        raw
    }
}

fn admit_vertex(point: Point3) -> Result<FinitePoint3, TessellationError> {
    FinitePoint3::new(point)
        .ok_or_else(|| tessellation_error("vertices contain a non-finite coordinate"))
}

fn admit_normal(normal: Vector3) -> Result<FiniteVector3, TessellationError> {
    FiniteVector3::new(normal)
        .ok_or_else(|| tessellation_error("normals contain a non-finite coordinate"))
}

/// Index table that addresses a tessellation channel payload.
///
/// The domain is the wire's tag, so the selector table exists only on the two
/// domains that address one: vertex-order addressing has no `indices` key to
/// leave empty and none to refuse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ChannelAddressing {
    /// Vertex-order addressing with no explicit index table.
    Vertex {},
    /// One selector per triangle corner.
    Corner {
        /// One selector per triangle corner.
        indices: Vec<u32>,
    },
    /// One selector per triangle.
    Triangle {
        /// One selector per triangle.
        indices: Vec<u32>,
    },
}

impl ChannelAddressing {
    /// Explicit selectors, empty for vertex-order addressing.
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        match self {
            Self::Vertex {} => &[],
            Self::Corner { indices } | Self::Triangle { indices } => indices,
        }
    }
}

/// One indexed triangle mesh decoded from a source display or facet stream.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct TessellationWire {
    /// Stable source-derived identifier.
    id: TessellationId,
    /// What the mesh is.
    of: Meshed,
    /// The state whose geometry the mesh displays or is.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_state"
    )]
    state: Option<StateRef>,
    /// Source chordal deflection tolerance, when carried.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_chordal_deflection"
    )]
    chordal_deflection: Option<f64>,
    /// Native source-object identity and effective display metadata.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_object"
    )]
    source_object: Option<SourceObjectAssociation>,
    /// The mesh's vertices, triangles and shading normals.
    mesh: TessellationMesh,
    /// Undirected geometric feature edges.
    feature_edges: Vec<[u32; 2]>,
    /// Source face or region groups as an ordered partition of the triangle ordinals.
    triangle_groups: Vec<TessellationTriangleGroup>,
    /// Source texture resources assigned to disjoint sets of triangle ordinals.
    texture_assignments: Vec<TessellationTextureAssignment>,
    /// Named texture-coordinate sets.
    texture_coordinates: Vec<TextureCoordinates>,
    /// Colours the source stores per vertex, corner, or triangle.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_colors"
    )]
    colors: Option<MeshColors>,
    /// Additional per-vertex or per-facet data channels.
    channels: Vec<TessellationChannel>,
}

/// One descriptor from the source tessellation table.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct TessellationChannelWire {
    /// Mesh element addressed by this channel.
    addressing: ChannelAddressing,
    /// Byte size of one element of `data`.
    item_size: u32,
    /// Codec-qualified channel kind, `codec:name`.
    kind: crate::design::names::CodecName,
    /// Source flag word. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_channel_flags"
    )]
    flags: Option<u32>,
    /// Raw channel payload.
    #[serde(with = "crate::bytes")]
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    data: Vec<u8>,
}

/// What a tessellation is: the display of one body, of a definition, or of a
/// PMI annotation, a mesh body of a definition, or a mesh whose role the
/// decoder did not establish.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum Meshed {
    /// A mesh that displays one body, in the coordinates of the definition
    /// that owns the body.
    Body {
        /// The body.
        body: BodyId,
        /// The faces the mesh covers, empty where the source states no face
        /// ownership.
        faces: Vec<FaceId>,
    },
    /// A mesh that displays the geometry of a definition, tied to no one
    /// body, in the definition's coordinates.
    Display {
        /// The definition.
        definition: ProductDefinitionId,
    },
    /// A mesh that is itself geometry of a definition, in the definition's
    /// coordinates.
    Definition {
        /// The definition that owns the mesh.
        definition: ProductDefinitionId,
        /// The source's display name of the mesh body.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_name"
        )]
        name: Option<NonBlankString>,
        /// The mesh body's own display colour.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_color"
        )]
        color: Option<Color>,
        /// Whether the source displays the mesh body.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_visible"
        )]
        visible: Option<bool>,
    },
    /// A mesh drawn for a presentation, in model space. The mesh names its
    /// owner; the presentation lists no mesh.
    Presentation {
        /// The presentation.
        presentation: PmiId,
    },
    /// A mesh whose role the decoder did not establish, in the coordinates of
    /// the source record that holds it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Unresolved,
}

impl Meshed {
    /// A mesh body of `definition` that states no name, colour, or
    /// visibility.
    #[must_use]
    pub const fn definition(definition: ProductDefinitionId) -> Self {
        Self::Definition {
            definition,
            name: None,
            color: None,
            visible: None,
        }
    }

    /// The body a `Body` mesh displays.
    #[must_use]
    pub const fn body(&self) -> Option<&BodyId> {
        match self {
            Self::Body { body, .. } => Some(body),
            _ => None,
        }
    }

    /// The faces a `Body` mesh covers; empty for every other arm.
    #[must_use]
    pub fn faces(&self) -> &[FaceId] {
        match self {
            Self::Body { faces, .. } => faces,
            _ => &[],
        }
    }
}

/// One indexed triangle mesh decoded from a source display or facet stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TessellationWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct Tessellation {
    /// Stable source-derived identifier.
    pub id: TessellationId,
    /// What the mesh is.
    pub of: Meshed,
    /// The state whose geometry the mesh displays or is. `None` is the
    /// current geometry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<StateRef>,
    /// Source chordal deflection tolerance, when carried.
    #[serde(skip_serializing_if = "Option::is_none")]
    chordal_deflection: Option<NonNegativeReal>,
    /// Native source-object identity and effective display metadata.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_object: Option<SourceObjectAssociation>,
    mesh: TessellationMesh<FinitePoint3, FiniteVector3>,
    /// Undirected geometric feature edges.
    feature_edges: Vec<[u32; 2]>,
    /// Source face or region groups as an ordered partition of the triangle ordinals.
    triangle_groups: Vec<TessellationTriangleGroup>,
    /// Source texture resources assigned to disjoint sets of triangle ordinals.
    texture_assignments: Vec<TessellationTextureAssignment>,
    /// Named texture-coordinate sets.
    texture_coordinates: Vec<TextureCoordinates>,
    /// Colours the source stores per vertex, corner, or triangle.
    #[serde(skip_serializing_if = "Option::is_none")]
    colors: Option<MeshColors>,
    channels: Vec<TessellationChannel>,
}

entity_schema!(Tessellation, Tessellation);

/// A property that a tessellation states beside its vertices, its triangles and
/// its vertex normals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MeshProperty {
    /// The source chordal deflection.
    ChordalDeflection,
    /// The native source-object association.
    SourceObject,
    /// The partition of the vertices into triangle strips.
    Strips,
    /// Undirected feature edges.
    FeatureEdges,
    /// Shading normals per triangle corner.
    CornerNormals,
    /// Source face or region groups of the triangles.
    TriangleGroups,
    /// Texture assignments to triangles.
    TextureAssignments,
    /// Texture-coordinate sets.
    TextureCoordinates,
    /// Additional per-vertex or per-facet data channels.
    Channels,
    /// Colours per vertex, corner, or triangle.
    Colors,
}

impl MeshProperty {
    /// The property name a report states.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ChordalDeflection => "chordal deflection",
            Self::SourceObject => "source object",
            Self::Strips => "strip partition",
            Self::FeatureEdges => "feature edges",
            Self::CornerNormals => "corner normals",
            Self::TriangleGroups => "triangle groups",
            Self::TextureAssignments => "texture assignments",
            Self::TextureCoordinates => "texture coordinates",
            Self::Channels => "channels",
            Self::Colors => "colors",
        }
    }
}

/// One source-defined group in a tessellation triangle partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TessellationTriangleGroup {
    /// Source group identity, when the source stores one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_id"
    )]
    pub source_id: Option<String>,
    /// The face of the tessellation's body whose triangles the group holds.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face"
    )]
    pub face: Option<FaceId>,
    /// Strictly increasing triangle ordinals belonging to this group.
    pub triangles: Vec<u32>,
}

impl TessellationTriangleGroup {
    /// A group of `triangles` with the source identity `source_id`.
    #[must_use]
    pub const fn new(source_id: Option<String>, triangles: Vec<u32>) -> Self {
        Self {
            source_id,
            face: None,
            triangles,
        }
    }

    /// The group as the triangles of `face`.
    #[must_use]
    pub fn with_face(mut self, face: FaceId) -> Self {
        self.face = Some(face);
        self
    }
}

/// One source texture resource assigned directly to tessellation triangles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TessellationTextureAssignment {
    /// Source texture-resource identity, when the source stores one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_id"
    )]
    pub source_id: Option<String>,
    /// Assigned texture asset.
    pub texture: AssetId,
    /// Strictly increasing triangle ordinals receiving the texture.
    pub triangles: Vec<u32>,
}

/// The mesh element that each value of a texture-coordinate set belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[derive(cadmpeg_derive::Identities)]
pub enum TextureCoordinateAddressing {
    /// One value per vertex, in vertex order.
    Vertex,
    /// One value per triangle corner, in triangle order.
    Corner,
}

/// One named set of `(u, v)` texture coordinates of a tessellation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TextureCoordinates {
    /// Set name, unique in the tessellation, such as a source primvar or
    /// map-channel name.
    pub name: NonBlankString,
    /// The mesh element of each value.
    pub addressing: TextureCoordinateAddressing,
    /// The values: one per vertex or one per triangle corner.
    pub values: Vec<FinitePoint2>,
}

/// The mesh element that each value of a colour set belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[derive(cadmpeg_derive::Identities)]
pub enum ColorAddressing {
    /// One value per vertex, in vertex order.
    Vertex,
    /// One value per triangle corner, in triangle order.
    Corner,
    /// One value per triangle, in triangle order.
    Triangle,
}

/// The colours a source stores per element of a mesh.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct MeshColors {
    /// The mesh element of each value.
    pub addressing: ColorAddressing,
    /// The values: one per element `addressing` names.
    pub values: Vec<Color>,
}

/// One descriptor from the source tessellation table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "TessellationChannelWire")]
#[derive(cadmpeg_derive::Identities)]
pub struct TessellationChannel {
    addressing: ChannelAddressing,
    item_size: u32,
    kind: crate::design::names::CodecName,
    #[serde(skip_serializing_if = "Option::is_none")]
    flags: Option<u32>,
    #[serde(with = "crate::bytes")]
    data: Vec<u8>,
    /// Element count, computed and bounded at construction. The channel is
    /// immutable once built, so this is the count [`Self::data`] holds.
    #[serde(skip)]
    count: u32,
}

fn require_triangle_indices<'a>(
    vertex_count: usize,
    triangles: impl IntoIterator<Item = &'a [u32; 3]>,
) -> Result<(), TessellationError> {
    if triangles
        .into_iter()
        .flatten()
        .any(|index| cadmpeg_core::decode::index_from_u32(*index) >= vertex_count)
    {
        return Err(tessellation_error(
            "contains an out-of-range tessellation index",
        ));
    }
    Ok(())
}

fn require_mesh_indices<P, N>(mesh: &TessellationMesh<P, N>) -> Result<(), TessellationError> {
    match mesh {
        TessellationMesh::List {
            vertices,
            triangles,
        } => require_triangle_indices(vertices.len(), triangles),
        TessellationMesh::ShadedList {
            vertices,
            triangles,
        } => require_triangle_indices(vertices.len(), triangles),
        TessellationMesh::CornerShadedList {
            vertices,
            triangles,
        } => require_triangle_indices(
            vertices.len(),
            triangles.iter().map(|triangle| &triangle.corners),
        ),
        TessellationMesh::Strips { .. } | TessellationMesh::ShadedStrips { .. } => Ok(()),
    }
}

fn require_channel_indices(
    triangle_count: usize,
    channels: &[TessellationChannel],
) -> Result<(), TessellationError> {
    let corner_count = triangle_count
        .checked_mul(3)
        .ok_or_else(|| tessellation_error("tessellation corner count overflows usize"))?;
    for channel in channels {
        let expected = match channel.addressing() {
            ChannelAddressing::Vertex {} => 0,
            ChannelAddressing::Corner { .. } => corner_count,
            ChannelAddressing::Triangle { .. } => triangle_count,
        };
        if channel.indices().len() != expected
            || channel
                .indices()
                .iter()
                .any(|index| *index >= channel.count())
        {
            return Err(tessellation_error(
                "contains invalid tessellation channel indices",
            ));
        }
    }
    Ok(())
}

fn require_feature_edges(
    vertex_count: usize,
    feature_edges: &[[u32; 2]],
) -> Result<(), TessellationError> {
    if feature_edges.iter().any(|edge| {
        edge[0] >= edge[1] || usize::try_from(edge[1]).map_or(true, |index| index >= vertex_count)
    }) || feature_edges.windows(2).any(|edges| edges[0] >= edges[1])
    {
        return Err(tessellation_error(
            "contains an invalid tessellation feature edge",
        ));
    }
    Ok(())
}

fn require_texture_coordinates(
    mesh: &TessellationMesh<FinitePoint3, FiniteVector3>,
    sets: &[TextureCoordinates],
) -> Result<(), TessellationError> {
    let lists_triangles = mesh.lists_triangles();
    let mut names = std::collections::BTreeSet::new();
    for set in sets {
        let expected = match set.addressing {
            TextureCoordinateAddressing::Vertex => Some(mesh.vertex_count()),
            TextureCoordinateAddressing::Corner if lists_triangles => {
                mesh.triangle_count().checked_mul(3)
            }
            TextureCoordinateAddressing::Corner => None,
        };
        if expected != Some(set.values.len()) || !names.insert(set.name.as_str()) {
            return Err(tessellation_error(
                "contains an invalid tessellation texture-coordinate set",
            ));
        }
    }
    Ok(())
}

fn require_colors(
    mesh: &TessellationMesh<FinitePoint3, FiniteVector3>,
    colors: Option<&MeshColors>,
) -> Result<(), TessellationError> {
    let Some(colors) = colors else {
        return Ok(());
    };
    let lists_triangles = mesh.lists_triangles();
    let expected = match colors.addressing {
        ColorAddressing::Vertex => Some(mesh.vertex_count()),
        ColorAddressing::Corner if lists_triangles => mesh.triangle_count().checked_mul(3),
        ColorAddressing::Triangle if lists_triangles => Some(mesh.triangle_count()),
        ColorAddressing::Corner | ColorAddressing::Triangle => None,
    };
    if expected == Some(colors.values.len()) {
        Ok(())
    } else {
        Err(tessellation_error(
            "contains tessellation colours that do not hold one value per element of their addressing",
        ))
    }
}

fn claim_triangles(triangles: &[u32], memberships: &mut [bool]) -> bool {
    triangles
        .windows(2)
        .all(|ordinals| ordinals[0] < ordinals[1])
        && triangles.iter().all(|ordinal| {
            usize::try_from(*ordinal)
                .ok()
                .and_then(|ordinal| memberships.get_mut(ordinal))
                .is_some_and(|visited| {
                    if *visited {
                        return false;
                    }
                    *visited = true;
                    true
                })
        })
}

fn require_triangle_claims<'a, T>(
    triangle_count: usize,
    items: &'a [T],
    require_complete: bool,
    error_message: &'static str,
    triangles: impl Fn(&'a T) -> &'a [u32],
    mut check_item: impl FnMut(&'a T) -> bool,
) -> Result<(), TessellationError> {
    if items.is_empty() {
        return Ok(());
    }
    let mut memberships = std::iter::repeat_with(|| false)
        .take(triangle_count)
        .collect::<Vec<_>>();
    let valid = items.iter().all(|item| {
        let claimed = triangles(item);
        !claimed.is_empty() && check_item(item) && claim_triangles(claimed, &mut memberships)
    }) && (!require_complete || memberships.iter().all(|visited| *visited));
    if !valid {
        return Err(tessellation_error(error_message));
    }
    Ok(())
}

fn require_triangle_groups(
    triangle_count: usize,
    triangle_groups: &[TessellationTriangleGroup],
) -> Result<(), TessellationError> {
    let mut source_ids = std::collections::BTreeSet::new();
    let mut faces = std::collections::BTreeSet::new();
    require_triangle_claims(
        triangle_count,
        triangle_groups,
        true,
        "contains an invalid tessellation triangle-group partition",
        |group| &group.triangles,
        |group| {
            group.source_id.as_ref().is_none_or(|source_id| {
                !source_id.is_empty() && source_ids.insert(source_id.as_str())
            }) && group.face.as_ref().is_none_or(|face| faces.insert(face))
        },
    )
}

fn require_texture_assignments(
    triangle_count: usize,
    texture_assignments: &[TessellationTextureAssignment],
) -> Result<(), TessellationError> {
    let mut source_ids = std::collections::BTreeSet::new();
    let mut anonymous_textures = std::collections::BTreeSet::new();
    require_triangle_claims(
        triangle_count,
        texture_assignments,
        false,
        "contains invalid tessellation texture assignments",
        |assignment| &assignment.triangles,
        |assignment| match assignment.source_id.as_deref() {
            Some(source_id) => !source_id.is_empty() && source_ids.insert(source_id),
            None => anonymous_textures.insert(&assignment.texture),
        },
    )
}

fn edit_lane<Raw, Admitted>(
    mut raw: Raw,
    edit: &mut impl FnMut(&mut Raw) -> Result<(), TessellationError>,
    admit: impl FnOnce(Raw) -> Result<Admitted, TessellationError>,
) -> Result<Admitted, TessellationError> {
    edit(&mut raw)?;
    admit(raw)
}

impl Tessellation {
    /// Build a tessellation from its mesh rows and channels.
    pub fn new(
        id: TessellationId,
        mesh: TessellationMesh,
        channels: Vec<TessellationChannel>,
    ) -> Result<Self, TessellationError> {
        let mesh = mesh
            .try_map_points(admit_vertex)?
            .try_map_normals(admit_normal)?;
        Self::from_parts(id, mesh, channels)
    }

    /// Build from admitted positions and normals; check only relationships.
    pub fn from_parts(
        id: TessellationId,
        mesh: TessellationMesh<FinitePoint3, FiniteVector3>,
        channels: Vec<TessellationChannel>,
    ) -> Result<Self, TessellationError> {
        require_mesh_indices(&mesh)?;
        let triangle_count = mesh.triangle_count();
        require_channel_indices(triangle_count, &channels)?;
        Ok(Self {
            id,
            of: Meshed::Unresolved,
            state: None,
            chordal_deflection: None,
            source_object: None,
            mesh,
            feature_edges: Vec::new(),
            triangle_groups: Vec::new(),
            texture_assignments: Vec::new(),
            texture_coordinates: Vec::new(),
            colors: None,
            channels,
        })
    }

    /// Replace the mesh and its channels, keeping the identity, the owners,
    /// the chordal deflection and the source association. The mesh holds
    /// admitted positions and normals, so only the indices, the channels, the
    /// feature edges, the triangle groups and the texture assignments are
    /// checked against it.
    pub fn with_mesh(
        self,
        mesh: TessellationMesh<FinitePoint3, FiniteVector3>,
        channels: Vec<TessellationChannel>,
    ) -> Result<Self, TessellationError> {
        require_mesh_indices(&mesh)?;
        let triangle_count = mesh.triangle_count();
        require_channel_indices(triangle_count, &channels)?;
        require_feature_edges(mesh.vertex_count(), &self.feature_edges)?;
        require_triangle_groups(triangle_count, &self.triangle_groups)?;
        require_texture_assignments(triangle_count, &self.texture_assignments)?;
        require_texture_coordinates(&mesh, &self.texture_coordinates)?;
        require_colors(&mesh, self.colors.as_ref())?;
        Ok(Self {
            mesh,
            channels,
            ..self
        })
    }

    /// The properties that the tessellation states, in the order of
    /// [`MeshProperty`]. A writer matches each one, so that a new property
    /// stops its build until it writes the property or reports it.
    pub fn stated_properties(&self) -> impl Iterator<Item = MeshProperty> {
        let Self {
            id: _,
            of: _,
            state: _,
            chordal_deflection,
            source_object,
            mesh,
            feature_edges,
            triangle_groups,
            texture_assignments,
            texture_coordinates,
            colors,
            channels,
        } = self;
        let (strips, corner_normals) = match mesh {
            TessellationMesh::List { .. } | TessellationMesh::ShadedList { .. } => (false, false),
            TessellationMesh::CornerShadedList { triangles, .. } => (false, !triangles.is_empty()),
            TessellationMesh::Strips { .. } | TessellationMesh::ShadedStrips { .. } => {
                (true, false)
            }
        };
        [
            (
                chordal_deflection.is_some(),
                MeshProperty::ChordalDeflection,
            ),
            (source_object.is_some(), MeshProperty::SourceObject),
            (strips, MeshProperty::Strips),
            (!feature_edges.is_empty(), MeshProperty::FeatureEdges),
            (corner_normals, MeshProperty::CornerNormals),
            (!triangle_groups.is_empty(), MeshProperty::TriangleGroups),
            (
                !texture_assignments.is_empty(),
                MeshProperty::TextureAssignments,
            ),
            (
                !texture_coordinates.is_empty(),
                MeshProperty::TextureCoordinates,
            ),
            (!channels.is_empty(), MeshProperty::Channels),
            (colors.is_some(), MeshProperty::Colors),
        ]
        .into_iter()
        .filter_map(|(stated, property)| stated.then_some(property))
    }

    /// The mesh's vertices, triangles and shading normals.
    #[must_use]
    pub const fn mesh(&self) -> &TessellationMesh<FinitePoint3, FiniteVector3> {
        &self.mesh
    }

    /// Vertex positions in document units.
    #[must_use]
    pub fn vertices(&self) -> Vec<FinitePoint3> {
        self.mesh.vertices()
    }

    /// Visits each vertex position in document units without allocating.
    pub fn visit_vertices(&self, visit: impl FnMut(FinitePoint3)) {
        self.mesh.visit_vertices(visit);
    }

    /// Number of vertices in the mesh.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.mesh.vertex_count()
    }

    /// Atomically edit vertex positions while preserving finite coordinates.
    ///
    /// The closure states its own refusal, which discards the whole edit.
    pub fn edit_vertices(
        &mut self,
        mut edit: impl FnMut(&mut Point3) -> Result<(), TessellationError>,
    ) -> Result<(), TessellationError> {
        self.mesh = self
            .mesh
            .clone()
            .try_map_points(|point| edit_lane(point.get(), &mut edit, admit_vertex))?;
        Ok(())
    }

    /// Zero-based vertex indices, with source winding preserved.
    ///
    /// A strip mesh derives its triangles from the strips it owns.
    #[must_use]
    pub fn triangles(&self) -> Vec<[u32; 3]> {
        self.mesh.triangles()
    }

    /// Number of triangles in the mesh.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.mesh.triangle_count()
    }

    /// Strip spans in mesh order; empty when the mesh is a flat triangle list.
    #[must_use]
    pub fn strip_lengths(&self) -> Vec<u32> {
        self.mesh.strip_lengths()
    }

    /// Per-vertex normals; empty when the source carried none or corner normals.
    #[must_use]
    pub fn vertex_normals(&self) -> Vec<FiniteVector3> {
        self.mesh.vertex_normals()
    }

    /// Atomically edit the stored shading normals while preserving finite coordinates.
    ///
    /// The closure states its own refusal, which discards the whole edit.
    pub fn edit_normals(
        &mut self,
        mut edit: impl FnMut(&mut Vector3) -> Result<(), TessellationError>,
    ) -> Result<(), TessellationError> {
        if !self.mesh.has_normals() {
            return Err(tessellation_error("mesh has no shading normals to edit"));
        }
        self.mesh = self
            .mesh
            .clone()
            .try_map_normals(|normal| edit_lane(normal.get(), &mut edit, admit_normal))?;
        Ok(())
    }

    /// Per-triangle-corner normals; empty when the source carried none or vertex normals.
    #[must_use]
    pub fn per_corner_normals(&self) -> Vec<FiniteVector3> {
        self.mesh.corner_normals()
    }

    /// Additional per-vertex or per-facet data channels.
    #[must_use]
    pub fn channels(&self) -> &[TessellationChannel] {
        &self.channels
    }

    /// Undirected geometric feature edges in source order.
    #[must_use]
    pub fn feature_edges(&self) -> &[[u32; 2]] {
        &self.feature_edges
    }

    /// Source face or region groups in triangle-order partition order.
    #[must_use]
    pub fn triangle_groups(&self) -> &[TessellationTriangleGroup] {
        &self.triangle_groups
    }

    /// Source texture resources assigned to triangle ordinals.
    #[must_use]
    pub fn texture_assignments(&self) -> &[TessellationTextureAssignment] {
        &self.texture_assignments
    }

    /// Set what the mesh is.
    #[must_use]
    pub fn with_of(mut self, of: Meshed) -> Self {
        self.of = of;
        self
    }

    /// Replace what the mesh is in place.
    pub fn set_of(&mut self, of: Meshed) {
        self.of = of;
    }

    /// Source chordal deflection tolerance.
    #[must_use]
    pub const fn chordal_deflection(&self) -> Option<NonNegativeReal> {
        self.chordal_deflection
    }

    /// Set a finite, non-negative source chordal deflection.
    pub fn set_chordal_deflection(
        &mut self,
        chordal_deflection: Option<f64>,
    ) -> Result<(), TessellationError> {
        self.chordal_deflection = chordal_deflection
            .map(|value| {
                NonNegativeReal::new(value).ok_or_else(|| {
                    tessellation_error("chordal_deflection must be finite and non-negative")
                })
            })
            .transpose()?;
        Ok(())
    }

    /// Scale the source chordal deflection in place.
    ///
    /// A positive scale keeps the deflection non-negative, so the scaled
    /// deflection is refused only when it overflows, with the admission's own
    /// error.
    pub fn scale_chordal_deflection(
        &mut self,
        scale: crate::scalar::PositiveReal,
    ) -> Result<(), TessellationError> {
        if let Some(value) = self.chordal_deflection {
            self.chordal_deflection = Some(value.scaled(scale).ok_or_else(|| {
                tessellation_error("chordal_deflection must be finite and non-negative")
            })?);
        }
        Ok(())
    }

    /// Set a finite, non-negative source chordal deflection.
    pub fn with_chordal_deflection(
        mut self,
        chordal_deflection: Option<f64>,
    ) -> Result<Self, TessellationError> {
        self.set_chordal_deflection(chordal_deflection)?;
        Ok(self)
    }

    /// Set a source chordal deflection that was admitted before this call.
    #[must_use]
    pub fn with_admitted_chordal_deflection(
        mut self,
        chordal_deflection: Option<NonNegativeReal>,
    ) -> Self {
        self.chordal_deflection = chordal_deflection;
        self
    }

    /// Set the native source-object identity.
    #[must_use]
    pub fn with_source_object(mut self, source_object: Option<SourceObjectAssociation>) -> Self {
        self.source_object = source_object;
        self
    }

    /// Set the geometric feature edges.
    pub fn with_feature_edges(
        mut self,
        feature_edges: Vec<[u32; 2]>,
    ) -> Result<Self, TessellationError> {
        require_feature_edges(self.mesh.vertex_count(), &feature_edges)?;
        self.feature_edges = feature_edges;
        Ok(self)
    }

    /// Set the triangle-group partition.
    pub fn with_triangle_groups(
        mut self,
        triangle_groups: Vec<TessellationTriangleGroup>,
    ) -> Result<Self, TessellationError> {
        require_triangle_groups(self.mesh.triangle_count(), &triangle_groups)?;
        self.triangle_groups = triangle_groups;
        Ok(self)
    }

    /// Set the texture-coordinate sets.
    pub fn with_texture_coordinates(
        mut self,
        texture_coordinates: Vec<TextureCoordinates>,
    ) -> Result<Self, TessellationError> {
        require_texture_coordinates(&self.mesh, &texture_coordinates)?;
        self.texture_coordinates = texture_coordinates;
        Ok(self)
    }

    /// The texture-coordinate sets.
    #[must_use]
    pub fn texture_coordinates(&self) -> &[TextureCoordinates] {
        &self.texture_coordinates
    }

    /// Set the colours the source stores per vertex, corner, or triangle.
    pub fn with_colors(mut self, colors: Option<MeshColors>) -> Result<Self, TessellationError> {
        require_colors(&self.mesh, colors.as_ref())?;
        self.colors = colors;
        Ok(self)
    }

    /// The colours the source stores per vertex, corner, or triangle.
    #[must_use]
    pub const fn colors(&self) -> Option<&MeshColors> {
        self.colors.as_ref()
    }

    /// Set the texture assignments.
    pub fn with_texture_assignments(
        mut self,
        texture_assignments: Vec<TessellationTextureAssignment>,
    ) -> Result<Self, TessellationError> {
        require_texture_assignments(self.mesh.triangle_count(), &texture_assignments)?;
        self.texture_assignments = texture_assignments;
        Ok(self)
    }
}

impl TessellationChannel {
    /// Build a channel whose payload length is an exact multiple of `item_size`.
    pub fn new(
        addressing: ChannelAddressing,
        item_size: u32,
        kind: crate::design::names::CodecName,
        flags: Option<u32>,
        data: Vec<u8>,
    ) -> Result<Self, TessellationError> {
        let item_size_usize = usize::try_from(item_size)
            .map_err(|_| tessellation_error("tessellation channel item size overflows usize"))?;
        if item_size_usize == 0 {
            if !data.is_empty() {
                return Err(tessellation_error(
                    "contains a malformed tessellation channel",
                ));
            }
        } else if !data.len().is_multiple_of(item_size_usize) {
            return Err(tessellation_error(
                "contains a malformed tessellation channel",
            ));
        }
        let element_count = match std::num::NonZeroUsize::new(item_size_usize) {
            None => 0,
            Some(item_size) => data.len() / item_size,
        };
        let count = u32::try_from(element_count)
            .map_err(|_| tessellation_error("tessellation channel count overflows u32"))?;
        if addressing.indices().iter().any(|index| *index >= count) {
            return Err(tessellation_error(
                "contains invalid tessellation channel indices",
            ));
        }
        Ok(Self {
            addressing,
            item_size,
            kind,
            flags,
            data,
            count,
        })
    }

    /// Mesh element addressed by this channel.
    #[must_use]
    pub fn addressing(&self) -> &ChannelAddressing {
        &self.addressing
    }

    /// Byte size of one element of [`Self::data`].
    #[must_use]
    pub const fn item_size(&self) -> u32 {
        self.item_size
    }

    /// Codec-qualified channel kind.
    #[must_use]
    pub fn kind(&self) -> &str {
        self.kind.as_str()
    }

    /// Source flag word, absent when the source states none.
    #[must_use]
    pub const fn flags(&self) -> Option<u32> {
        self.flags
    }

    /// Number of elements in [`Self::data`].
    ///
    /// The constructor computes this count and refuses a channel whose data
    /// holds more elements than the stated width, so the stored value is the
    /// only one this channel ever has.
    #[must_use]
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// Raw channel payload.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Explicit selectors, empty for vertex-order addressing.
    #[must_use]
    pub fn indices(&self) -> &[u32] {
        self.addressing.indices()
    }
}

#[cfg(test)]
impl From<Tessellation> for TessellationWire {
    fn from(tessellation: Tessellation) -> Self {
        Self {
            id: tessellation.id,
            of: tessellation.of,
            state: tessellation.state,
            chordal_deflection: tessellation.chordal_deflection.map(NonNegativeReal::get),
            source_object: tessellation.source_object,
            mesh: tessellation.mesh.into_raw(),
            feature_edges: tessellation.feature_edges,
            triangle_groups: tessellation.triangle_groups,
            texture_assignments: tessellation.texture_assignments,
            texture_coordinates: tessellation.texture_coordinates,
            colors: tessellation.colors,
            channels: tessellation.channels,
        }
    }
}

impl TryFrom<TessellationWire> for Tessellation {
    type Error = TessellationError;

    fn try_from(wire: TessellationWire) -> Result<Self, Self::Error> {
        let mut mesh = Self {
            of: wire.of,
            state: wire.state,
            source_object: wire.source_object,
            ..Self::new(wire.id, wire.mesh, wire.channels)?
        };
        mesh.set_chordal_deflection(wire.chordal_deflection)?;
        mesh = mesh.with_feature_edges(wire.feature_edges)?;
        mesh = mesh.with_triangle_groups(wire.triangle_groups)?;
        mesh = mesh.with_texture_coordinates(wire.texture_coordinates)?;
        mesh = mesh.with_colors(wire.colors)?;
        mesh.with_texture_assignments(wire.texture_assignments)
    }
}

impl TryFrom<TessellationChannelWire> for TessellationChannel {
    type Error = TessellationError;

    fn try_from(wire: TessellationChannelWire) -> Result<Self, Self::Error> {
        Self::new(
            wire.addressing,
            wire.item_size,
            wire.kind,
            wire.flags,
            wire.data,
        )
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for Tessellation {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Tessellation".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::Tessellation").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        TessellationWire::json_schema(generator)
    }
}

#[cfg(feature = "schema")]
impl JsonSchema for TessellationChannel {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "TessellationChannel".into()
    }

    fn schema_id() -> std::borrow::Cow<'static, str> {
        concat!(module_path!(), "::TessellationChannel").into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        TessellationChannelWire::json_schema(generator)
    }
}

#[cfg(test)]
mod tests;

cadmpeg_core::named_optional_field!(deserialize_name, NonBlankString, "name");
cadmpeg_core::named_optional_field!(deserialize_color, Color, "color");
cadmpeg_core::named_optional_field!(deserialize_visible, bool, "visible");
cadmpeg_core::named_optional_field!(deserialize_state, StateRef, "state");
cadmpeg_core::named_optional_field!(deserialize_chordal_deflection, f64, "chordal_deflection");
cadmpeg_core::named_optional_field!(
    deserialize_source_object,
    SourceObjectAssociation,
    "source_object"
);
cadmpeg_core::named_optional_field!(deserialize_source_id, String, "source_id");
cadmpeg_core::named_optional_field!(deserialize_face, FaceId, "face");
cadmpeg_core::named_optional_field!(deserialize_channel_flags, u32, "flags");
cadmpeg_core::named_optional_field!(deserialize_colors, MeshColors, "colors");

mod placement;
pub use placement::MeshPlacementError;
