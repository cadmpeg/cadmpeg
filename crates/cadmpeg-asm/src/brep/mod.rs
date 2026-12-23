// SPDX-License-Identifier: Apache-2.0
//! Build B-rep topology and geometry from a framed SAB record table.
//!
//! [`decode_with_purpose`] follows the topology chain from bodies through
//! vertices and points. It creates analytic carriers for planes, cylinders,
//! cones, spheres, tori, lines, circles, and ellipses. [`crate::nurbs`]
//! supplies cached NURBS surfaces, 3D curves, and pcurves for spline and
//! procedural records.
//!
//! Faces retain their loops and trims when a referenced surface has no decoded
//! shape; a decoded construction produces a [`SurfaceGeometry::Procedural`]
//! carrier, while an undecoded record produces `SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown)`
//! linked to the corresponding [`UnknownRecord`]. Edges retain vertices and
//! parameter ranges when their 3D curve carrier is unavailable. [`Stats`]
//! records these transfer losses for the decode report.
//!
//! ASM model-space lengths become millimetres. Unit vectors, ratios, angles,
//! knots, weights, and UV parameters keep their native scale.

pub mod annotations;
pub mod attributes;
pub mod carriers;
mod dense;
pub mod emit;
pub mod geometry;
pub mod given_up;
pub mod key_maps;
mod line_pcurves;
mod predecode;
pub mod records;
mod sheet_components;
pub mod stats;
mod subsets;
use stats::Stats;
mod topology;
pub mod transfer;
pub mod units;

use crate::asm_header;
use crate::ids::IdFormat;
use crate::nurbs;
use crate::nurbs::proc_curve::ProceduralCurveConstruction;
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::sab::Record;
use cadmpeg_core::decode::ScratchContext;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::geometry::{
    pcurve::{Pcurve, PcurveGeometry},
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, RegionId, SurfaceId};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::unknown::UnknownRecord;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// A hash map of the decode's own tables, under the fast deterministic
/// hasher of [`cadmpeg_ir::index`].
pub(crate) type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
/// A hash set of the decode's own tables; see [`FastMap`].
pub(crate) type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

use self::annotations::{
    charge_annotation_records_dense, emit_annotation_records_dense,
    emit_unknown_annotation_records_dense, AnnotationDenseInputs, AnnotationRecord,
};
use self::attributes::attribute_owner;
use self::emit::{
    count_other_records_dense, emit_attributes_dense, emit_carrier_records_dense,
    emit_coedges_dense, emit_containers_dense, emit_edges_dense, emit_faces_dense,
    emit_loops_dense, emit_passthrough_unknowns_dense, emit_pcurves_dense, emit_points_dense,
    emit_vertices_dense, CoedgeDecodeInputs, ContainerDenseMeta,
};
use self::geometry::{
    attach_point_edge_carriers_dense, clamp_edge_ranges_to_carrier_domains, classify_body_kinds,
    collapsed_edges_dense,
};
use self::records::{
    BodyNativeKey, EdgeContinuity, EdgeOwnership, FaceNativeKey, FaceSidedness,
    MeshSurfaceSentinel, TolerantCoedgeParameters, TolerantEdgeTail, TolerantVertexTail,
    TransformHints, VertexOwnership, WireTopology,
};
use self::topology::{
    classify_edge_curve_senses_dense, collect_wire_topology_dense, decode_analytic_carriers_dense,
    keep_faces_and_carriers_dense, subshell_ancestor_shells_dense, walk_reachable_topology_dense,
    TopologyContext,
};
/// The decoded ASM B-rep graph plus loss accounting. Every field is a fact
/// of the ASM stream, independent of the format that references the stream.
#[derive(Default, Serialize)]
pub struct AsmBrep {
    /// Bodies.
    pub bodies: Vec<Body>,
    /// Regions.
    pub regions: Vec<Region>,
    /// Shells.
    pub shells: Vec<Shell>,
    /// Faces.
    pub faces: Vec<Face>,
    /// Loops.
    pub loops: Vec<Loop>,
    /// Coedges.
    pub coedges: Vec<Coedge>,
    /// Edges.
    pub edges: Vec<Edge>,
    /// Vertices.
    pub vertices: Vec<Vertex>,
    /// Points.
    pub points: Vec<Point>,
    /// Analytic surface carriers.
    pub surfaces: Vec<Surface>,
    /// Analytic curve carriers.
    pub curves: Vec<Curve>,
    /// Parameter-space curve carriers.
    pub pcurves: Vec<Pcurve>,
    /// Native procedural definitions for solved surface carriers.
    pub procedural_surfaces: Vec<(SurfaceId, ProceduralSurface)>,
    /// Native procedural definitions for solved curve caches.
    pub procedural_curves: Vec<(CurveId, ProceduralCurve)>,
    /// Kernel continuity classifications stored on solved edges.
    pub edge_continuities: Vec<EdgeContinuity>,
    /// Native owner-coedge selectors stored on solved edges.
    pub edge_ownerships: Vec<EdgeOwnership>,
    /// Native owner-edge and endpoint-slot fields stored on solved vertices.
    pub vertex_ownerships: Vec<VertexOwnership>,
    /// Native sidedness fields stored on solved faces.
    pub face_sidedness: Vec<FaceSidedness>,
    /// Native Design-join key field for every emitted face, including null keys.
    pub face_native_keys: Vec<FaceNativeKey>,
    /// Native parameter intervals stored on tolerant coedges.
    pub tolerant_coedge_parameters: Vec<TolerantCoedgeParameters>,
    /// Native trailing fields stored on tolerant edges.
    pub tolerant_edge_tails: Vec<TolerantEdgeTail>,
    /// Native trailing fields stored on tolerant vertices.
    pub tolerant_vertex_tails: Vec<TolerantVertexTail>,
    /// Zero-payload mesh-surface records used by emitted faces.
    pub mesh_surface_sentinels: Vec<MeshSurfaceSentinel>,
    /// Native rotation/reflection/shear classifications stored on transforms.
    pub transform_hints: Vec<TransformHints>,
    /// Native Design-join key field for every emitted body, including null keys.
    pub body_native_keys: Vec<BodyNativeKey>,
    /// Native wire records projected onto solved shells.
    pub wire_topologies: Vec<WireTopology>,
    /// Linked source-native attributes.
    pub attributes: Vec<SourceAttribute>,
    /// Undecoded carrier records preserved verbatim.
    pub unknowns: Vec<UnknownRecord>,
    /// Loss accounting for the report.
    pub stats: Stats,
    /// Source locations for emitted B-rep and synthetic child records.
    #[serde(skip)]
    pub annotation_records: Vec<AnnotationRecord>,
    /// Faces whose record states no loop on a plane, cylinder, or cone. The
    /// IR states each partial; the embedding codec charges
    /// `topology.face-boundary-unstated` for each.
    #[serde(skip)]
    pub unbounded_faces: Vec<UnboundedFace>,
    /// Source order of the region and face chains, which the neutral
    /// arenas derive from parent pointers instead of storing.
    #[serde(skip)]
    pub chain_order: ChainOrder,
    /// Topology records the model decode read and left out; the embedding
    /// codec gives each up as a part (CADIR §3.3).
    #[serde(skip)]
    pub withheld: Vec<given_up::WithheldRecord>,
    /// Procedural `intcurve` / `spline` edges whose 3D curve could not be
    /// recovered; the embedding codec names each affected edge in
    /// `geometry.procedural-curve-undecoded`.
    #[serde(skip)]
    pub undecoded_procedural_curve_edges: Vec<UndecodedProceduralCurveEdge>,
    /// Cacheless procedural `intcurve` edges whose 3D curve was recovered by
    /// fitting a B-spline approximation rather than an exact analytic curve.
    #[serde(skip)]
    pub approximated_procedural_curve_edges: Vec<ApproximatedProceduralCurveEdge>,
    /// The pass and record that emitted each row, where a decode by unit
    /// records them ([`units`]).
    #[serde(skip)]
    pub order: Option<Box<units::RowOrder>>,
}

/// Calls `$callback!` with the name of each row arena of [`AsmBrep`].
macro_rules! asm_arenas {
    ($callback:ident) => {
        $callback! {
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves,
            edge_continuities,
            edge_ownerships,
            vertex_ownerships,
            face_sidedness,
            face_native_keys,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            mesh_surface_sentinels,
            transform_hints,
            body_native_keys,
            wire_topologies,
            attributes,
            unknowns,
            annotation_records,
            unbounded_faces,
            withheld,
            undecoded_procedural_curve_edges,
            approximated_procedural_curve_edges
        }
    };
}
pub(crate) use asm_arenas;

/// A face record that states no loop on a surface whose domain is unbounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnboundedFace {
    /// The emitted face, stated partial with no loop.
    pub face: FaceId,
    /// Source record index of the face.
    pub record_index: u32,
    /// The surface kind: `plane`, `cylinder`, or `cone`.
    pub surface_kind: &'static str,
}

/// An edge whose procedural 3D curve record had no decodable inline cache and
/// could not be recovered from exact or surface-intersection geometry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndecodedProceduralCurveEdge {
    /// The emitted edge left without an attributed curve carrier.
    pub edge: EdgeId,
    /// Source record index of the edge.
    pub record_index: u32,
    /// Native head name of the unrecovered curve record (for example `intcurve`).
    pub kind: String,
}

/// A cacheless procedural curve edge whose 3D curve was recovered by fitting
/// an approximate cubic B-spline to surface intersection samples.
#[derive(Debug, Clone, PartialEq)]
pub struct ApproximatedProceduralCurveEdge {
    /// The emitted edge carrying the fitted B-spline curve.
    pub edge: EdgeId,
    /// Source record index of the edge.
    pub record_index: u32,
    /// Maximum model-space point/surface residual across verified samples (mm).
    pub max_residual: f64,
}

/// The children of each body and shell record in their source chain order,
/// keyed by the owner's record index within one ASM stream.
#[derive(Default)]
pub struct ChainOrder {
    /// The regions of each body record.
    pub body_regions: FastMap<i64, Vec<RegionId>>,
    /// The faces of each shell record, including those of its subshells.
    pub shell_faces: FastMap<i64, Vec<FaceId>>,
}

/// Flat wire shape of [`AsmBrep`].
///
/// The read names every key of the document object in one struct and refuses
/// any other. The join maps are not on the wire: they are projections of the
/// key records, derived on read through [`key_maps`].
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct AsmBrepWire {
    /// Bodies.
    bodies: Vec<Body>,
    /// Regions.
    regions: Vec<Region>,
    /// Shells.
    shells: Vec<Shell>,
    /// Faces.
    faces: Vec<Face>,
    /// Loops.
    loops: Vec<Loop>,
    /// Coedges.
    coedges: Vec<Coedge>,
    /// Edges.
    edges: Vec<Edge>,
    /// Vertices.
    vertices: Vec<Vertex>,
    /// Points.
    points: Vec<Point>,
    /// Analytic surface carriers.
    surfaces: Vec<Surface>,
    /// Analytic curve carriers.
    curves: Vec<Curve>,
    /// Parameter-space curve carriers.
    pcurves: Vec<Pcurve>,
    /// Native procedural definitions for solved surface carriers.
    procedural_surfaces: Vec<(SurfaceId, ProceduralSurface)>,
    /// Native procedural definitions for solved curve caches.
    procedural_curves: Vec<(CurveId, ProceduralCurve)>,
    /// Kernel continuity classifications stored on solved edges.
    edge_continuities: Vec<EdgeContinuity>,
    /// Native owner-coedge selectors stored on solved edges.
    edge_ownerships: Vec<EdgeOwnership>,
    /// Native owner-edge and endpoint-slot fields stored on solved vertices.
    vertex_ownerships: Vec<VertexOwnership>,
    /// Native sidedness fields stored on solved faces.
    face_sidedness: Vec<FaceSidedness>,
    /// Native Design-join key field for every emitted face, including null keys.
    face_native_keys: Vec<FaceNativeKey>,
    /// Native parameter intervals stored on tolerant coedges.
    tolerant_coedge_parameters: Vec<TolerantCoedgeParameters>,
    /// Native trailing fields stored on tolerant edges.
    tolerant_edge_tails: Vec<TolerantEdgeTail>,
    /// Native trailing fields stored on tolerant vertices.
    tolerant_vertex_tails: Vec<TolerantVertexTail>,
    /// Zero-payload mesh-surface records used by emitted faces.
    mesh_surface_sentinels: Vec<MeshSurfaceSentinel>,
    /// Native rotation/reflection/shear classifications stored on transforms.
    transform_hints: Vec<TransformHints>,
    /// Native Design-join key field for every emitted body, including null keys.
    body_native_keys: Vec<BodyNativeKey>,
    /// Native wire records projected onto solved shells.
    wire_topologies: Vec<WireTopology>,
    /// Linked source-native attributes.
    attributes: Vec<SourceAttribute>,
    /// Undecoded carrier records preserved verbatim.
    unknowns: Vec<UnknownRecord>,
    /// Loss accounting for the report.
    stats: Stats,
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for AsmBrep {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "AsmBrep".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        <AsmBrepWire as schemars::JsonSchema>::json_schema(generator)
    }
}

impl<'de> Deserialize<'de> for AsmBrep {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = AsmBrepWire::deserialize(deserializer)?;
        Ok(Self {
            bodies: wire.bodies,
            regions: wire.regions,
            shells: wire.shells,
            faces: wire.faces,
            loops: wire.loops,
            coedges: wire.coedges,
            edges: wire.edges,
            vertices: wire.vertices,
            points: wire.points,
            surfaces: wire.surfaces,
            curves: wire.curves,
            pcurves: wire.pcurves,
            procedural_surfaces: wire.procedural_surfaces,
            procedural_curves: wire.procedural_curves,
            edge_continuities: wire.edge_continuities,
            edge_ownerships: wire.edge_ownerships,
            vertex_ownerships: wire.vertex_ownerships,
            face_sidedness: wire.face_sidedness,
            face_native_keys: wire.face_native_keys,
            tolerant_coedge_parameters: wire.tolerant_coedge_parameters,
            tolerant_edge_tails: wire.tolerant_edge_tails,
            tolerant_vertex_tails: wire.tolerant_vertex_tails,
            mesh_surface_sentinels: wire.mesh_surface_sentinels,
            transform_hints: wire.transform_hints,
            body_native_keys: wire.body_native_keys,
            wire_topologies: wire.wire_topologies,
            attributes: wire.attributes,
            unknowns: wire.unknowns,
            stats: wire.stats,
            annotation_records: Vec::new(),
            unbounded_faces: Vec::new(),
            chain_order: ChainOrder::default(),
            withheld: Vec::new(),
            undecoded_procedural_curve_edges: Vec::new(),
            approximated_procedural_curve_edges: Vec::new(),
            order: None,
        })
    }
}

impl AsmBrep {
    /// Projects each disconnected sheet face component onto a separate shell.
    pub fn split_disconnected_sheet_shells(&mut self, format: IdFormat) {
        sheet_components::split_sheet_shells(self, format);
    }

    /// Append a disjoint, already-qualified ASM graph. The record indices of
    /// two streams collide, so the result keeps no chain order.
    pub fn append(&mut self, mut other: Self) {
        self.chain_order = ChainOrder::default();
        self.order = None;
        macro_rules! append_vecs {
            ($($field:ident),+ $(,)?) => {
                $((self.$field).append(&mut other.$field);)+
            };
        }
        append_vecs!(
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves,
            edge_continuities,
            edge_ownerships,
            vertex_ownerships,
            face_sidedness,
            face_native_keys,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            mesh_surface_sentinels,
            transform_hints,
            body_native_keys,
            wire_topologies,
            attributes,
            unknowns,
            annotation_records,
            unbounded_faces,
            withheld,
            undecoded_procedural_curve_edges,
            approximated_procedural_curve_edges,
        );
        self.stats.merge(&other.stats);
    }
}

fn count_kind(counts: &mut std::collections::BTreeMap<String, usize>, kind: &str) {
    if let Some(count) = counts.get_mut(kind) {
        *count += 1;
    } else {
        counts.insert(kind.to_owned(), 1);
    }
}

// ---- geometry carrier decode -------------------------------------------------

/// Formats the stable IR id for the entity emitted from record `index`.
pub fn id(format: IdFormat, index: i64) -> Identity {
    format.brep_identity(&cadmpeg_ir::identity_component!("entity"), index)
}

/// Construction and fit metadata separated from the cache geometry.
enum ProceduralCurveSource {
    Cached {
        construction: Box<ProceduralCurveConstruction>,
        cache_fit_tolerance: Option<f64>,
        parsed_domain: Option<[f64; 2]>,
        /// Whether the curve record's sense reversed the cache.
        reversed: bool,
    },
    Cacheless(Box<cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PcurveRecordIndex(i64);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CoedgeRecordIndex(i64);

/// Decoded carrier geometry keyed by `RecordTable` index. The reachability and
/// emit passes read decoded shapes from here and consume them (`remove`) as the
/// owning surface or curve record is emitted.
#[derive(Default)]
struct Carriers {
    /// Source record indices of synthetic procedural support surfaces.
    procedural_support_sources: Vec<(i64, SurfaceId)>,
    /// Source record indices of synthetic procedural surface curves.
    procedural_curve_child_sources: Vec<(i64, CurveId)>,
    surface_geo: FastMap<i64, SurfaceGeometry>,
    procedural_surface_defs: FastMap<i64, DecodedProceduralSurface>,
    curve_geo: FastMap<i64, CurveGeometry>,
    procedural_curve_defs: FastMap<i64, ProceduralCurveSource>,
    pcurve_geo: FastMap<PcurveRecordIndex, PcurveGeometry>,
    pcurve_parameter_ranges: FastMap<CoedgeRecordIndex, [f64; 2]>,
}

/// Record indices reached from kept faces by the shell/loop/coedge walk,
/// grouped by entity kind. Every emit pass filters `records` against these
/// sets so only reachable entities appear in the output.
#[derive(Default)]
pub struct Reachable {
    neutral: bool,
    /// Face slots admitted by the face pass.
    pub faces: FastSet<i64>,
    loops: FastSet<i64>,
    coedges: FastSet<i64>,
    edges: FastSet<i64>,
    vertices: FastSet<i64>,
    points: FastSet<i64>,
    surfaces: FastSet<i64>,
    curves: FastSet<i64>,
    pcurves: FastSet<i64>,
    unknown_surface_records: FastSet<i64>,
    /// Cached spline surfaces whose construction is undecoded, with the fit
    /// tolerance stored after the cache in millimetres.
    cached_unknown_procedural_surfaces: FastMap<i64, Option<f64>>,
    undecoded_carriers: FastSet<i64>,
    approximated_procedural_curves: FastMap<i64, f64>,
}

/// Wire-edge and free-vertex reachability collected per shell during the
/// topology walk, consumed when emitting shell containers.
#[derive(Default)]
pub struct WireShellTopology {
    wire_edges_by_shell: FastMap<i64, Vec<i64>>,
    free_vertices_by_shell: FastMap<i64, Vec<i64>>,
    saved_free_edges: Vec<i64>,
}

/// Which outputs a decode materializes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DecodePurpose {
    /// Transfer complete neutral geometry and retained native records.
    Model,
    /// Transfer neutral model geometry, body keys, attributes and loss accounting.
    Neutral,
    /// Transfer stable topology plus measurements used by history binding.
    History,
}

#[derive(Clone, Copy)]
enum Purpose<'a> {
    Model(&'a [u8]),
    Neutral(&'a [u8]),
    /// A model decode whose caller keeps only the neutral geometry and the
    /// unknown records. It charges what the model decode charges, and builds
    /// no annotations, withheld records or record-kind counts.
    State(&'a [u8]),
    /// A [`Purpose::State`] decode of one unit of a record table, which
    /// records the pass and record that emit each row ([`units`]).
    Unit(&'a [u8]),
    Inspect(Option<&'a [u8]>),
    History(&'a [u8]),
}

/// Decode a framed active slice into the ASM B-rep graph.
///
/// `stream` names the source ZIP entry for provenance. Ids are minted as
/// `<format>:brep:entity#<record-index>`, unique across the `RecordTable`.
/// [`DecodePurpose::History`] retains bounded edge curve caches and exact
/// cacheless helix constructions for historical measurements. Free-form surface
/// shapes remain unmaterialized.
pub fn decode_with_purpose(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    stream: &str,
    format: IdFormat,
    purpose: DecodePurpose,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_with_purpose_workers(ctx, records, bytes, stream, format, purpose, 1)
}

/// [`decode_with_purpose`] with an inner worker budget for parallel NURBS
/// carrier pre-decoding on large standalone graphs.
pub fn decode_with_purpose_workers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    stream: &str,
    format: IdFormat,
    purpose: DecodePurpose,
    workers: usize,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let header = asm_header::parse(bytes).map(|header| header.metadata);
    let token_table = nurbs::toks::SubtypeTable::from_records(records).with_save_format_version(
        header
            .as_ref()
            .and_then(|header| header.save_format_version),
    );
    let purpose = match purpose {
        DecodePurpose::Model => Purpose::Model(bytes),
        DecodePurpose::Neutral => Purpose::Neutral(bytes),
        DecodePurpose::History => Purpose::History(bytes),
    };
    decode_graph_with_workers(
        ctx,
        records,
        (header.as_ref(), &token_table),
        stream,
        format,
        purpose,
        (None, workers),
    )
}

/// Decode a framed slice whose header the caller supplies.
///
/// The text encoding ([`crate::sat`]) carries the same header fields in ASCII
/// header lines rather than the binary layout, so its caller parses them and
/// passes the result here. `bytes` remains the source byte image: unknown
/// records retain their byte extents from it.
pub fn decode_with_header(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    stream: &str,
    format: IdFormat,
    purpose: DecodePurpose,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let token_table = nurbs::toks::SubtypeTable::from_records(records)
        .with_save_format_version(header.and_then(|header| header.save_format_version));
    decode_with_table(
        ctx,
        records,
        bytes,
        (header, &token_table),
        stream,
        format,
        purpose,
    )
}

/// Decode a History subset with the source stream's subtype numbering.
/// The supplied table must carry the stream's save format version.
pub fn decode_history_with_subtypes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    format: IdFormat,
    subtypes: &nurbs::toks::SubtypeTable,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let header = asm_header::parse(bytes).map(|header| header.metadata);
    decode_with_table(
        ctx,
        records,
        bytes,
        (header.as_ref(), subtypes),
        "history",
        format,
        DecodePurpose::History,
    )
}

/// Decode a History subset using a pre-parsed kernel header and subtype table.
pub fn decode_history_with_header_and_subtypes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    format: IdFormat,
    subtypes: &nurbs::toks::SubtypeTable,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_with_table(
        ctx,
        records,
        bytes,
        (header, subtypes),
        "history",
        format,
        DecodePurpose::History,
    )
}

/// Keep stream subtype ordinals when decoding a materialized record table.
pub fn decode_with_table(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    tables: (
        Option<&crate::kernel_header::KernelHeader>,
        &nurbs::toks::SubtypeTable,
    ),
    stream: &str,
    format: IdFormat,
    purpose: DecodePurpose,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let purpose = match purpose {
        DecodePurpose::Model => Purpose::Model(bytes),
        DecodePurpose::Neutral => Purpose::Neutral(bytes),
        DecodePurpose::History => Purpose::History(bytes),
    };
    decode_graph(ctx, records, tables, stream, format, purpose, None)
}

/// Decode a materialized record table of a stream whose decoded carriers
/// `carriers` shares between the stream's record tables, as
/// [`decode_with_table`] decodes it for [`DecodePurpose::Model`], for a
/// caller that keeps only the neutral geometry and the unknown records.
///
/// The decode charges what the model decode charges. The graph holds no
/// annotation records, no withheld records and no counts of other record
/// kinds.
pub fn decode_with_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    carriers: &carriers::StreamCarriers<'_>,
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_graph(
        ctx,
        records,
        (header, carriers.table()),
        stream,
        format,
        Purpose::State(bytes),
        Some(carriers),
    )
}

/// [`decode_with_carriers`] as the model decode builds the graph, with its
/// annotation records, withheld records and counts of other record kinds.
#[cfg(any(test, feature = "test-support"))]
pub fn decode_model_with_carriers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    carriers: &carriers::StreamCarriers<'_>,
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_graph(
        ctx,
        records,
        (header, carriers.table()),
        stream,
        format,
        Purpose::Model(bytes),
        Some(carriers),
    )
}

/// Decode a framed slice into a graph that the caller reads and drops, such
/// as the decode of one history state.
///
/// The decode runs on a [`ScratchContext`], which releases the bytes the graph
/// retains. The caller charges what it keeps. The graph includes shell
/// membership marks. The Model path supplies source records and annotations.
pub fn inspect_with_header(
    scratch: &ScratchContext<'_>,
    records: &[Record],
    header: Option<&crate::kernel_header::KernelHeader>,
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let token_table = nurbs::toks::SubtypeTable::from_records(records)
        .with_save_format_version(header.and_then(|header| header.save_format_version));
    inspect_with_table(scratch, records, (header, &token_table), stream, format)
}

/// [`inspect_with_header`] with the stream subtype ordinals of a materialized
/// record table.
pub fn inspect_with_table(
    scratch: &ScratchContext<'_>,
    records: &[impl AsRef<Record>],
    tables: (
        Option<&crate::kernel_header::KernelHeader>,
        &nurbs::toks::SubtypeTable,
    ),
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_graph(
        scratch,
        records,
        tables,
        stream,
        format,
        Purpose::Inspect(None),
        None,
    )
}

/// Inspect a materialized state with its source bytes. The graph keeps the
/// source locations of its unknown records only, and the decode charges the
/// annotation records of every other entity as the model decode builds them.
pub fn inspect_with_source(
    scratch: &ScratchContext<'_>,
    records: &[Record],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let token_table = nurbs::toks::SubtypeTable::from_records(records)
        .with_save_format_version(header.and_then(|header| header.save_format_version));
    inspect_with_source_table(
        scratch,
        records,
        bytes,
        (header, &token_table),
        stream,
        format,
    )
}

/// [`inspect_with_source`] against a subtype table the caller built.
///
/// A history state materializes one revision of each entity slot. A `{ref N}`
/// in those records indexes definition `N` of the carrier stream, whose
/// definitions continue through records the state does not list.
pub fn inspect_with_source_table(
    scratch: &ScratchContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    tables: (
        Option<&crate::kernel_header::KernelHeader>,
        &nurbs::toks::SubtypeTable,
    ),
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_graph(
        scratch,
        records,
        tables,
        stream,
        format,
        Purpose::Inspect(Some(bytes)),
        None,
    )
}

/// [`inspect_with_source_table`] sharing the decoded carriers of one stream.
///
/// The history states of one carrier are record tables of that stream. A
/// record that several tables hold decodes to the same carrier in each.
/// `carriers` keeps each carrier the last table decoded or took, and the next
/// table takes it where its context accepts that decode. The caller ends the
/// table after the decode, including when the decode fails.
pub fn inspect_with_source_carriers(
    scratch: &ScratchContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    header: Option<&crate::kernel_header::KernelHeader>,
    carriers: &carriers::StreamCarriers<'_>,
    stream: &str,
    format: IdFormat,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_graph(
        scratch,
        records,
        (header, carriers.table()),
        stream,
        format,
        Purpose::Inspect(Some(bytes)),
        Some(carriers),
    )
}

fn decode_graph(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    tables: (
        Option<&crate::kernel_header::KernelHeader>,
        &nurbs::toks::SubtypeTable,
    ),
    stream: &str,
    format: IdFormat,
    purpose: Purpose<'_>,
    shared: Option<&carriers::StreamCarriers<'_>>,
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    decode_graph_with_workers(ctx, records, tables, stream, format, purpose, (shared, 1))
}

fn decode_graph_with_workers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    tables: (
        Option<&crate::kernel_header::KernelHeader>,
        &nurbs::toks::SubtypeTable,
    ),
    stream: &str,
    format: IdFormat,
    purpose: Purpose<'_>,
    (shared, workers): (Option<&carriers::StreamCarriers<'_>>, usize),
) -> Result<AsmBrep, cadmpeg_core::CodecError> {
    let (header, token_table) = tables;
    let is_unit = matches!(purpose, Purpose::Unit(_));
    let mut out = AsmBrep {
        order: is_unit.then(Box::default),
        ..AsmBrep::default()
    };

    let view = dense::RecordTableView::new(Some(ctx), records)?;
    match shared {
        Some(shared) => {
            nurbs::toks::admit_subtype_references_with_flags(
                ctx,
                records,
                &view.flags,
                dense::FLAG_HAS_SUBTYPE_OPEN,
                token_table,
                &mut shared.reach(),
            )?;
        }
        None => {
            let mut local_reach = nurbs::toks::ReferenceReach::new(token_table);
            nurbs::toks::admit_subtype_references_with_flags(
                ctx,
                records,
                &view.flags,
                dense::FLAG_HAS_SUBTYPE_OPEN,
                token_table,
                &mut local_reach,
            )?;
        }
    }
    let save_format_major = header.and_then(crate::kernel_header::KernelHeader::save_format_major);
    let saved_entity_limit = header
        .and_then(|header| header.entity_count)
        .and_then(|count| i64::try_from(count).ok());

    let mut reach_bits = dense::ReachableBits::new(&view, matches!(purpose, Purpose::Neutral(_)));
    let mut carriers = decode_analytic_carriers_dense(records, &view, &mut reach_bits);
    let mut visited = dense::VisitedMarks::new(&view);
    let mut id_cache = dense::IdCache::new(format, &view);

    let keep = !matches!(purpose, Purpose::State(_) | Purpose::Unit(_));
    let (topology, shell_bytes, source_bytes, withheld_bytes) = match purpose {
        Purpose::Model(bytes)
        | Purpose::Neutral(bytes)
        | Purpose::State(bytes)
        | Purpose::Unit(bytes) => (DecodePurpose::Model, Some(bytes), Some(bytes), Some(bytes)),
        Purpose::Inspect(bytes) => (DecodePurpose::Model, bytes, bytes, None),
        Purpose::History(bytes) => (DecodePurpose::History, Some(bytes), None, None),
    };
    let predecoded = (shared.is_none()
        && workers > 1
        && topology == DecodePurpose::Model
        && (view.faces.len() >= 256 || view.edges.len() >= 256))
        .then(|| {
            predecode::predecode_carriers(ctx, records, &view, token_table, &carriers, workers)
        });
    let topology_context = TopologyContext {
        ctx,
        #[cfg(test)]
        by_index: &FastMap::default(),
        #[cfg(not(test))]
        _marker: std::marker::PhantomData,
        token_table,
        shared,
        predecoded: predecoded.as_ref(),
        purpose: topology,
        format,
    };
    keep_faces_and_carriers_dense(
        topology_context,
        &mut out,
        records,
        &view,
        &mut carriers,
        &mut reach_bits,
        &mut id_cache,
    )?;
    walk_reachable_topology_dense(
        topology_context,
        &mut out,
        records,
        &view,
        &mut carriers,
        &mut reach_bits,
    )?;
    let subshell_shells = subshell_ancestor_shells_dense(records, &view);
    let wire = {
        let mut dense = dense::DenseEmit {
            view: &view,
            reach: &mut reach_bits,
            visited: &mut visited,
            id_cache: &mut id_cache,
        };
        collect_wire_topology_dense(
            topology_context,
            &mut out,
            records,
            saved_entity_limit,
            &subshell_shells,
            &mut carriers,
            &mut dense,
        )?
    };

    classify_edge_curve_senses_dense(records, &view, &mut reach_bits);

    out.surfaces.reserve(reach_bits.counts.surfaces);
    out.curves.reserve(reach_bits.counts.curves);
    out.pcurves.reserve(reach_bits.counts.pcurves);
    out.points.reserve(reach_bits.counts.points);
    out.vertices.reserve(reach_bits.counts.vertices);
    out.edges.reserve(reach_bits.counts.edges);
    out.coedges.reserve(reach_bits.counts.coedges);
    out.loops.reserve(reach_bits.counts.loops);
    out.faces.reserve(reach_bits.counts.faces);
    out.shells.reserve(view.shells.len());

    let carrier_out_idx = emit_carrier_records_dense(
        &mut out,
        records,
        &view,
        &mut carriers,
        &mut reach_bits,
        &mut id_cache,
        format,
    )?;
    emit_pcurves_dense(
        &mut out,
        records,
        &view,
        &mut carriers,
        &mut reach_bits,
        &mut id_cache,
    )?;
    emit_points_dense(&mut out, records, &view, &mut reach_bits, &mut id_cache)?;
    emit_vertices_dense(
        &mut out,
        records,
        &view,
        &mut reach_bits,
        &mut id_cache,
        format,
    )?;
    emit_edges_dense(
        &mut out,
        records,
        &view,
        &mut reach_bits,
        &mut id_cache,
        format,
    )?;
    let region_body_pos = {
        let mut dense = dense::DenseEmit {
            view: &view,
            reach: &mut reach_bits,
            visited: &mut visited,
            id_cache: &mut id_cache,
        };
        emit_coedges_dense(
            &mut out,
            records,
            CoedgeDecodeInputs {
                token_table,
                save_format_major,
            },
            &carriers,
            &mut dense,
            format,
        )?;
        emit_loops_dense(&mut out, records, &mut dense);
        emit_faces_dense(
            ctx,
            &mut out,
            records,
            &subshell_shells,
            &carrier_out_idx,
            &mut dense,
            format,
        )?;
        emit_containers_dense(
            ctx,
            &mut out,
            records,
            ContainerDenseMeta {
                shell_bytes,
                subshell_shells: &subshell_shells,
                wire: &wire,
                stream,
                format,
            },
            &mut dense,
        )?
    };
    // A history decode states line placeholders, so it has no pcurve to restate.
    if topology != DecodePurpose::History {
        let mut tolerant_intervals = Vec::new();
        for (pos, raw) in records.iter().enumerate() {
            if view.kinds[pos] != dense::RecordKind::TCoedge {
                continue;
            }
            let canon = view.canon_pos(pos);
            if !reach_bits.has(canon, dense::R_COEDGE) {
                continue;
            }
            if let Some(interval) = geometry::tolerant_coedge_interval(raw.as_ref()) {
                let id =
                    cadmpeg_ir::ids::CoedgeId::from(id_cache.for_pos(canon, view.indices[pos]));
                tolerant_intervals.push((id, interval));
            }
        }
        let resabs = header.and_then(|header| header.linear);
        line_pcurves::restate_line_pcurves(ctx, &mut out, &tolerant_intervals, resabs)?;
    }
    emit_attributes_dense(
        &mut out,
        records,
        &view,
        &region_body_pos,
        &mut reach_bits,
        &mut id_cache,
        format,
    )?;
    if let Some(bytes) = source_bytes {
        emit_passthrough_unknowns_dense(
            ctx,
            &mut out,
            records,
            &view,
            bytes,
            &mut reach_bits,
            format,
        )?;
    }
    if topology == DecodePurpose::Model {
        given_up::list_withheld_dense(
            ctx,
            &mut out,
            records,
            given_up::WithheldDenseInputs {
                source: withheld_bytes.map(|bytes| (bytes, keep)),
                view: &view,
                subshell_shells: &subshell_shells,
                reach: &reach_bits,
                format,
            },
            &mut id_cache,
        )?;
        if keep {
            count_other_records_dense(&mut out, records, &view, &reach_bits);
        }
        if source_bytes.is_some() {
            let ann_inputs = AnnotationDenseInputs {
                view: &view,
                reach: &reach_bits,
                carriers: &carriers,
                carrier_out_idx: &carrier_out_idx,
                stream,
                format,
            };
            if matches!(purpose, Purpose::Inspect(_)) {
                emit_unknown_annotation_records_dense(
                    ctx,
                    &mut out,
                    records,
                    &ann_inputs,
                    &mut id_cache,
                )?;
            } else if keep {
                let emit = if reach_bits.neutral {
                    emit_annotation_records_dense::<true>
                } else {
                    emit_annotation_records_dense::<false>
                };
                emit(ctx, &mut out, records, &ann_inputs, &mut id_cache)?;
            } else {
                charge_annotation_records_dense(
                    ctx,
                    &mut out,
                    records,
                    &ann_inputs,
                    &mut id_cache,
                )?;
            }
        }

        attach_point_edge_carriers_dense(&mut out, records, &view, &mut id_cache, format);
        let collapsed = collapsed_edges_dense(records, &view, &reach_bits, &mut id_cache);
        classify_body_kinds(&mut out, &collapsed);
    } else {
        attach_point_edge_carriers_dense(&mut out, records, &view, &mut id_cache, format);
    }
    clamp_edge_ranges_to_carrier_domains(&mut out)?;
    if matches!(purpose, Purpose::Neutral(_)) {
        out.face_sidedness.clear();
    }
    out.mark(units::Pass::End, 0);

    Ok(out)
}

#[derive(Default)]
struct AttributeChains {
    resolved: FastMap<i64, Option<AttributeTarget>>,
    path: Vec<i64>,
}

impl AttributeChains {
    fn resolve(
        &mut self,
        mut owner: i64,
        mut step: impl FnMut(i64) -> Result<AttributeTarget, Option<i64>>,
    ) -> Option<AttributeTarget> {
        let target = loop {
            if let Some(cached) = self.resolved.get(&owner) {
                break cached.clone();
            }
            // An unfinished visit resolves to no target if the chain cycles.
            self.resolved.insert(owner, None);
            self.path.push(owner);
            match step(owner) {
                Ok(target) => break Some(target),
                Err(Some(next)) => owner = next,
                Err(None) => break None,
            }
        };
        for index in self.path.drain(..) {
            self.resolved.insert(index, target.clone());
        }
        target
    }
}

fn inherited_attribute_target<S: std::hash::BuildHasher>(
    owner: i64,
    by_index: &HashMap<i64, &Record, impl std::hash::BuildHasher>,
    targets: &HashMap<i64, AttributeTarget, S>,
    chains: &mut AttributeChains,
) -> Option<AttributeTarget> {
    chains.resolve(owner, |index| {
        targets.get(&index).cloned().ok_or_else(|| {
            let attribute = by_index.get(&index)?;
            if !attribute.name.ends_with("-attrib") {
                return None;
            }
            attribute_owner(attribute)
        })
    })
}

#[cfg(test)]
mod tests;

mod identity_rewrite;

#[cfg(test)]
mod supplied_subtype_tests {
    #[test]
    fn history_subset_admits_references_against_supplied_table() {
        use crate::sab::{Record, Token};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let definition: std::sync::Arc<[Token]> = vec![
            Token::SubtypeOpen,
            Token::Ident("example".into()),
            Token::SubtypeClose,
        ]
        .into();
        let table =
            crate::nurbs::toks::SubtypeTable::from_definitions(vec![(definition.into(), 0)]);
        let records = [Record {
            index: 1,
            name: "unused".into(),
            offset: 0,
            len: 0,
            tokens: vec![
                Token::SubtypeOpen,
                Token::Ident("ref".into()),
                Token::Long(0),
                Token::SubtypeClose,
            ]
            .into(),
        }];
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert!(super::decode_history_with_subtypes(
            &ctx,
            &records,
            &[],
            crate::asm_format!("f3d"),
            &table
        )
        .is_err());
        assert!(super::decode_with_purpose(
            &ctx,
            &records,
            &[],
            "history",
            crate::asm_format!("f3d"),
            super::DecodePurpose::History
        )
        .is_ok());
    }
}
