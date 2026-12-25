// SPDX-License-Identifier: Apache-2.0
//! The points, vertices, curve and edge that state one free curve entity.

use super::geometry::{source_object, SourceSequences};
use crate::directory::DirectoryEntry;
use crate::ids::{Stem, Word};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{Curve, CurveGeometry};
use cadmpeg_ir::ids::{EdgeId, VertexId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector};
use cadmpeg_ir::CadIr;

/// Where one curve entity starts and ends on its carrier.
#[derive(Clone, Copy)]
pub(super) struct FreeSpan {
    pub(super) start: FinitePoint3,
    /// `None` when the curve ends at its start vertex.
    pub(super) end: Option<FinitePoint3>,
    pub(super) parameter_range: Option<[f64; 2]>,
    /// The tolerance of the vertices and of the edge.
    pub(super) tolerance: Option<PositiveLength>,
}

/// The records of one free curve entity, with the ids of its Directory entry.
pub(super) struct FreeEdge {
    stem: Stem,
    sequence: u32,
    start: (Point, Vertex),
    end: Option<(Point, Vertex)>,
    pub(super) curve: Curve,
    edge: Edge,
}

impl FreeEdge {
    /// Builds the records of `entry` over `geometry`, charged to `operation`.
    ///
    /// # Errors
    ///
    /// The refusal of the entity charge, and [`CodecError::Malformed`] when
    /// the parameter range is not finite and ordered.
    pub(super) fn stage(
        ctx: &DecodeContext<'_>,
        operation: &'static str,
        entry: &DirectoryEntry,
        geometry: CurveGeometry,
        span: FreeSpan,
    ) -> Result<Self, CodecError> {
        let stem = Stem::directory(entry.sequence);
        let end_records = |word: Word, position: FinitePoint3| {
            let key = stem.tail(word);
            let point = crate::ids::point(&key);
            let vertex = Vertex {
                id: crate::ids::vertex(&key),
                point: point.clone(),
                tolerance: span.tolerance,
            };
            (Point::new(point, position, None), vertex)
        };
        let start = end_records(Word::Start, span.start);
        let end = span.end.map(|position| end_records(Word::End, position));
        let curve = Curve {
            parameter_range: None,
            id: crate::ids::curve(&stem),
            geometry,
            source_object: Some(source_object(entry)?),
        };
        let edge = Edge {
            id: crate::ids::edge(&stem),
            carrier: EdgeCarrier::new(Some(curve.id.clone()), span.parameter_range)
                .map_err(CodecError::malformed)?,
            ends: Some(EdgeEnds::new(
                start.1.id.clone(),
                end.as_ref().unwrap_or(&start).1.id.clone(),
            )),
            tolerance: span.tolerance,
        };
        let ends = 1 + usize::from(end.is_some());
        ctx.charge_entities(u64_from_index(2 * ends + 2), operation)?;
        Ok(Self {
            stem,
            sequence: entry.sequence,
            start,
            end,
            curve,
            edge,
        })
    }

    /// The start and end vertices with their positions.
    pub(super) fn ends(&self) -> [(&VertexId, FinitePoint3); 2] {
        [&self.start, self.end.as_ref().unwrap_or(&self.start)]
            .map(|(point, vertex)| (&vertex.id, point.position()))
    }

    pub(super) fn param_range(&self) -> Option<FiniteVector<2>> {
        self.edge.param_range()
    }

    /// Adds the records to the model, and their Directory entry to
    /// `sequences`.
    pub(super) fn push(self, ir: &mut CadIr, sequences: &mut SourceSequences) -> EdgeId {
        for (point, vertex) in std::iter::once(self.start).chain(self.end) {
            sequences.record_point(&point.id, &self.stem);
            ir.geometry.points.push(point);
            ir.geometry.vertices.push(vertex);
        }
        sequences.record_curve(&self.curve.id, self.sequence);
        ir.geometry.curves.push(self.curve);
        let id = self.edge.id.clone();
        ir.geometry.edges.push(self.edge);
        id
    }
}

#[cfg(test)]
mod tests;
