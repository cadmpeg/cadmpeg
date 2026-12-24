// SPDX-License-Identifier: Apache-2.0
//! Decoded surface geometry records produced by the model stream walker.

/// A surface shell record with point data, face topology, and optional vertex
/// normals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Shell<'a> {
    pub vertex_count: u32,
    pub points: Points<'a>,
    pub faces: Faces<'a>,
    pub normals: Option<Normals<'a>>,
}

/// Vertex positions carried by a shell or grid record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Points<'a> {
    /// Raw little-endian `f32` XYZ triples in metres.
    Raw(&'a [u8]),
    /// Uniformly quantized coordinates within `bounds` (`min XYZ`, `max XYZ`).
    #[cfg(test)]
    Quantized {
        bits: u8,
        bounds: [f32; 6],
        codes: &'a [u8],
    },
}

/// Face connectivity carried by a shell record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Faces<'a> {
    /// Unsigned face list of strip counts and vertex indices of `width` bits.
    List { width: u8, values: &'a [u8] },
    /// Connectivity-compressed triangle stream.
    #[cfg(test)]
    Connectivity { stream: &'a [u8] },
}

/// Per-vertex normals carried by a shell record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Normals<'a> {
    /// Compression scheme: `0` for raw `f32` triples, `7` for quantized polar
    /// `(theta, phi)` pairs.
    pub scheme: u8,
    /// Bits per sample for quantized schemes.
    pub bits: u8,
    pub values: &'a [u8],
}

/// A rectangular surface grid record (`rows * columns` vertices).
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Grid<'a> {
    pub rows: u32,
    pub columns: u32,
    pub points: Points<'a>,
}
