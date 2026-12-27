// SPDX-License-Identifier: Apache-2.0
//! Model records by id for one semantic write.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{pcurve::Pcurve, Curve, Surface};
use cadmpeg_ir::ids::{Identity, SurfaceId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Shell, Vertex};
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
    pub(super) bodies: BTreeMap<&'ir str, &'ir Body>,
    pub(super) shells: BTreeMap<&'ir str, &'ir Shell>,
    pub(super) faces: BTreeMap<&'ir str, &'ir Face>,
    pub(super) loops: BTreeMap<&'ir str, &'ir Loop>,
    pub(super) coedges: BTreeMap<&'ir str, &'ir Coedge>,
    pub(super) edges: BTreeMap<&'ir str, &'ir Edge>,
    pub(super) vertices: BTreeMap<&'ir str, &'ir Vertex>,
    pub(super) points: BTreeMap<&'ir str, &'ir Point>,
    pub(super) curves: BTreeMap<&'ir str, &'ir Curve>,
    pub(super) surfaces: BTreeMap<&'ir str, &'ir Surface>,
    pub(super) pcurves: BTreeMap<&'ir str, &'ir Pcurve>,
    /// The support of the first face that uses each parameter curve.
    pub(super) pcurve_supports: BTreeMap<&'ir str, &'ir SurfaceId>,
    /// The Global field 19 of the model, once it is computed.
    pub(super) resolution: OnceLock<f64>,
}

impl<'ir> TopologyIndex<'ir> {
    pub(super) fn new(ir: &'ir CadIr) -> Self {
        let geometry = &ir.geometry;
        let mut index = Self {
            ir,
            model: ModelIndex::new_model_only(ir),
            bodies: first_by_id(&geometry.bodies),
            shells: first_by_id(&geometry.shells),
            faces: first_by_id(&geometry.faces),
            loops: first_by_id(&geometry.loops),
            coedges: first_by_id(&geometry.coedges),
            edges: first_by_id(&geometry.edges),
            vertices: first_by_id(&geometry.vertices),
            points: first_by_id(&geometry.points),
            curves: first_by_id(&geometry.curves),
            surfaces: first_by_id(&geometry.surfaces),
            pcurves: first_by_id(&geometry.pcurves),
            pcurve_supports: BTreeMap::new(),
            resolution: OnceLock::new(),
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
        let loop_ = self.loops.get(coedge.owner_loop.as_str())?;
        self.faces.get(loop_.face.as_str()).copied()
    }

    pub(super) fn face_pcurves(&self, face: &'ir Face) -> impl Iterator<Item = &'ir Pcurve> + '_ {
        face.loops
            .stated()
            .filter_map(|id| self.loops.get(id.as_str()).copied())
            .flat_map(|loop_| self.loop_pcurves(loop_))
    }

    /// The parameter curves that the coedges and the vertex uses of `loop_`
    /// name, once for each use.
    pub(super) fn loop_pcurves(&self, loop_: &'ir Loop) -> impl Iterator<Item = &'ir Pcurve> + '_ {
        loop_
            .coedges()
            .iter()
            .filter_map(|id| self.coedges.get(id.as_str()).copied())
            .flat_map(|coedge| &coedge.pcurves)
            .chain(loop_.vertex_pcurves())
            .filter_map(|use_| self.pcurves.get(use_.pcurve.as_str()).copied())
    }
}

impl ModelRecords for TopologyIndex<'_> {
    fn ir(&self) -> &CadIr {
        self.ir
    }

    fn vertex(&self, id: &str) -> Option<&Vertex> {
        self.vertices.get(id).copied()
    }

    fn point(&self, id: &str) -> Option<&Point> {
        self.points.get(id).copied()
    }
}

/// The record `id` among `records`, which `user` references.
pub(super) fn required<'ir, T>(
    records: &BTreeMap<&'ir str, &'ir T>,
    kind: &str,
    id: impl AsRef<Identity>,
    user: impl std::fmt::Display,
) -> Result<&'ir T, CodecError> {
    let id = id.as_ref().as_str();
    records.get(id).copied().ok_or_else(|| {
        CodecError::malformed(format_args!("IGES {user} references missing {kind} {id}"))
    })
}

/// The records in the order of their ids.
pub(super) fn by_id<T: EntitySchema>(records: &[T]) -> Vec<&T> {
    let mut sorted = records.iter().collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.identity().cmp(right.identity()));
    sorted
}

pub(super) fn first_by_id<T: EntitySchema>(records: &[T]) -> BTreeMap<&str, &T> {
    let mut first = BTreeMap::new();
    for record in records {
        first.entry(record.identity()).or_insert(record);
    }
    first
}
