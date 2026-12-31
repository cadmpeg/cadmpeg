// SPDX-License-Identifier: Apache-2.0
//! Model records by id for one semantic write.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::ids::{Identity, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Vertex};
use cadmpeg_ir::units::binding_allowance;
use cadmpeg_ir::CadIr;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub(super) trait ModelRecords {
    /// The model that holds the records.
    fn ir(&self) -> &CadIr;
    /// The vertex with `id`.
    fn vertex(&self, id: &str) -> Option<&Vertex>;
    /// The point with `id`.
    fn point(&self, id: &str) -> Option<&Point>;
}

impl ModelRecords for CadIr {
    fn ir(&self) -> &CadIr {
        self
    }

    fn vertex(&self, id: &str) -> Option<&Vertex> {
        self.geometry
            .vertices
            .iter()
            .find(|vertex| vertex.id.as_str() == id)
    }

    fn point(&self, id: &str) -> Option<&Point> {
        self.geometry
            .points
            .iter()
            .find(|point| point.id.as_str() == id)
    }
}

/// The distance within which `edge`, on `face` where one is given, meets its
/// vertices and its parameter curves. The fit tolerance of a parameter curve
/// adds to it where that curve is measured.
pub(super) fn edge_allowance(records: &impl ModelRecords, face: Option<&Face>, edge: &Edge) -> f64 {
    let vertices = edge
        .vertices()
        .filter_map(|id| records.vertex(id.as_str())?.tolerance)
        .map(PositiveLength::get)
        .reduce(f64::max);
    allowance(
        records.ir(),
        face,
        [edge.tolerance.map(PositiveLength::get), vertices],
    )
}

/// As [`edge_allowance`], for the use `coedge` of `edge` on its own face.
pub(super) fn use_allowance(index: &TopologyIndex<'_>, coedge: &Coedge, edge: &Edge) -> f64 {
    edge_allowance(index, index.coedge_face(coedge), edge)
}

/// As [`edge_allowance`], for a use of `vertex` alone.
pub(super) fn vertex_allowance(index: &TopologyIndex<'_>, face: &Face, vertex: &Vertex) -> f64 {
    allowance(
        index.ir,
        Some(face),
        [vertex.tolerance.map(PositiveLength::get), None],
    )
}

fn allowance(ir: &CadIr, face: Option<&Face>, [first, second]: [Option<f64>; 2]) -> f64 {
    let face = face
        .and_then(|face| face.tolerance)
        .map(PositiveLength::get);
    binding_allowance(ir.tolerances.linear, &[face, first, second])
}

pub(super) struct TopologyIndex<'ir> {
    pub(super) ir: &'ir CadIr,
    pub(super) model: ModelIndex<'ir>,
    pub(super) records: TopologyRecords<'ir>,
    /// The support of the first face that uses each parameter curve.
    pub(super) pcurve_supports: BTreeMap<&'ir str, &'ir SurfaceId>,
    /// The Global field 19 of the model, once it is computed.
    pub(super) resolution: OnceLock<f64>,
    curve_lookup: OnceLock<super::CurveLookup<'ir>>,
}

impl<'ir> TopologyIndex<'ir> {
    /// The curve lookup of the model, built once on first use.
    pub(super) fn curve_lookup(&self) -> &super::CurveLookup<'ir> {
        self.curve_lookup
            .get_or_init(|| super::CurveLookup::new(self.ir))
    }

    pub(super) fn new(ir: &'ir CadIr) -> Self {
        let geometry = &ir.geometry;
        let mut index = Self {
            ir,
            model: ModelIndex::new_model_only(ir),
            records: TopologyRecords::new(geometry),
            pcurve_supports: BTreeMap::new(),
            resolution: OnceLock::new(),
            curve_lookup: OnceLock::new(),
        };
        let mut supports = BTreeMap::new();
        for face in &geometry.faces {
            for pcurve in index.face_pcurves(face) {
                supports.entry(pcurve.id.as_str()).or_insert(&face.surface);
            }
        }
        index.pcurve_supports = supports;
        index
    }

    pub(super) fn coedge_face(&self, coedge: &Coedge) -> Option<&'ir Face> {
        let loop_ = self.records.loops(coedge.owner_loop.as_str())?;
        self.records.faces(loop_.face.as_str())
    }

    pub(super) fn face_pcurves(&self, face: &'ir Face) -> impl Iterator<Item = &'ir Pcurve> + '_ {
        face.loops
            .stated()
            .filter_map(|id| self.records.loops(id.as_str()))
            .flat_map(|loop_| self.loop_pcurves(loop_))
    }

    /// The parameter curves that the coedges and the vertex uses of `loop_`
    /// name, once for each use.
    pub(super) fn loop_pcurves(&self, loop_: &'ir Loop) -> impl Iterator<Item = &'ir Pcurve> + '_ {
        loop_
            .coedges()
            .iter()
            .filter_map(|id| self.records.coedges(id.as_str()))
            .flat_map(|coedge| &coedge.pcurves)
            .chain(loop_.vertex_pcurves())
            .filter_map(|use_| self.records.pcurves(use_.pcurve.as_str()))
    }
}

impl ModelRecords for TopologyIndex<'_> {
    fn ir(&self) -> &CadIr {
        self.ir
    }

    fn vertex(&self, id: &str) -> Option<&Vertex> {
        self.records.vertices(id)
    }

    fn point(&self, id: &str) -> Option<&Point> {
        self.records.points(id)
    }
}

/// The record `id` that `record` looks up and `user` references.
pub(super) fn required<'ir, T>(
    record: impl FnOnce(&str) -> Option<&'ir T>,
    kind: &str,
    id: impl AsRef<Identity>,
    user: impl std::fmt::Display,
) -> Result<&'ir T, CodecError> {
    let id = id.as_ref().as_str();
    record(id).ok_or_else(|| {
        CodecError::malformed(format_args!("IGES {user} references missing {kind} {id}"))
    })
}

/// The records in the order of their ids.
pub(super) fn in_id_order<T: EntitySchema>(records: &[T]) -> Vec<&T> {
    let mut sorted = records.iter().collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.identity().cmp(right.identity()));
    sorted
}
