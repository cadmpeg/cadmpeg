// SPDX-License-Identifier: Apache-2.0
//! The points, vertices, curve and edge that state one free curve entity.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::geometry::{source_object, SourceSequences};
use crate::directory::DirectoryEntry;
use crate::ids::{Stem, Word};
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{Curve, CurveGeometry};
use cadmpeg_ir::ids::{EdgeId, VertexId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::CadIr;

#[derive(Clone, Copy)]
pub(super) struct FreeSpan {
    pub(super) start: FinitePoint3,
    pub(super) end: Option<FinitePoint3>,
    pub(super) parameter_range: Option<[f64; 2]>,
    pub(super) tolerance: Option<PositiveLength>,
}

pub(super) struct FreeEdge {
    stem: Stem,
    sequence: u32,
    start: (Point, Vertex),
    end: Option<(Point, Vertex)>,
    pub(super) curve: Curve,
    edge: Edge,
}

impl FreeEdge {
    pub(super) fn stage(
        ctx: &DecodeContext<'_>,
        operation: &'static str,
        entry: &DirectoryEntry,
        geometry: CurveGeometry,
        span: FreeSpan,
    ) -> Result<Self, CodecError> {
        Self::stage_with(ctx, operation, entry, geometry, span, Stem::tail)
    }

    pub(super) fn stage_with(
        ctx: &DecodeContext<'_>,
        operation: &'static str,
        entry: &DirectoryEntry,
        geometry: CurveGeometry,
        span: FreeSpan,
        end_stem: fn(&Stem, Word) -> Stem,
    ) -> Result<Self, CodecError> {
        let stem = Stem::directory(entry.sequence);
        let end_records = |word: Word, position: FinitePoint3| {
            let key = end_stem(&stem, word);
            let point = crate::ids::point(&key);
            let vertex = Vertex {
                tolerance: span.tolerance,
                ..Vertex::new(crate::ids::vertex(&key), point.clone())
            };
            (Point::new(point, position, None), vertex)
        };
        let start = end_records(Word::Start, span.start);
        let end = span.end.map(|position| end_records(Word::End, position));
        let curve = Curve {
            source_object: Some(source_object(entry)?),
            ..Curve::new(crate::ids::curve(&stem), geometry)
        };
        let edge = Edge {
            ends: Some(EdgeEnds::new(
                start.1.id.clone(),
                end.as_ref().unwrap_or(&start).1.id.clone(),
            )),
            tolerance: span.tolerance,
            ..Edge::new(
                crate::ids::edge(&stem),
                EdgeCarrier::new(Some(curve.id.clone()), span.parameter_range)
                    .map_err(CodecError::malformed)?,
            )
        };
        let ends = 1_usize
            .checked_add(usize::from(end.is_some()))
            .ok_or_else(|| CodecError::malformed("IGES free-edge end count overflows"))?;
        let entity_count = ends
            .checked_mul(2)
            .and_then(|count| count.checked_add(2))
            .ok_or_else(|| CodecError::malformed("IGES free-edge entity count overflows"))?;
        ctx.charge_entities(u64_from_index(entity_count), operation)?;
        Ok(Self {
            stem,
            sequence: entry.sequence,
            start,
            end,
            curve,
            edge,
        })
    }

    pub(super) fn ends(&self) -> [(&VertexId, FinitePoint3); 2] {
        [&self.start, self.end.as_ref().unwrap_or(&self.start)]
            .map(|(point, vertex)| (&vertex.id, point.position()))
    }

    pub(super) fn param_range(&self) -> Option<FiniteVector<2>> {
        self.edge.param_range()
    }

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
