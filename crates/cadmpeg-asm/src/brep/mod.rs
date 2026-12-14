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
pub mod emit;
pub mod geometry;
pub mod given_up;
pub mod key_maps;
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
    charge_annotation_records, emit_annotation_records, emit_unknown_annotation_records,
    AnnotationRecord,
};
use self::attributes::attribute_owner;
use self::emit::{
    count_other_records, emit_attributes, emit_carrier_records, emit_coedges, emit_containers,
    emit_edges, emit_faces, emit_loops, emit_passthrough_unknowns, emit_pcurves, emit_points,
    emit_vertices, CoedgeDecodeInputs, ContainerInputs, CurveSenseRefs,
};
use self::geometry::{
    attach_point_edge_carriers, clamp_edge_ranges_to_carrier_domains, classify_body_kinds,
    collapsed_edges,
};
use self::records::{
    BodyNativeKey, EdgeContinuity, EdgeOwnership, FaceNativeKey, FaceSidedness,
    MeshSurfaceSentinel, TolerantCoedgeParameters, TolerantEdgeTail, TolerantVertexTail,
    TransformHints, VertexOwnership, WireTopology,
};
use self::topology::{
    classify_edge_curve_senses, collect_wire_topology, decode_analytic_carriers,
    keep_faces_and_carriers, walk_reachable_topology, TopologyContext,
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
    bodies: Vec<Body>,
    regions: Vec<Region>,
    shells: Vec<Shell>,
    faces: Vec<Face>,
    loops: Vec<Loop>,
    coedges: Vec<Coedge>,
    edges: Vec<Edge>,
    vertices: Vec<Vertex>,
    points: Vec<Point>,
    surfaces: Vec<Surface>,
    curves: Vec<Curve>,
    pcurves: Vec<Pcurve>,
    procedural_surfaces: Vec<(SurfaceId, ProceduralSurface)>,
    procedural_curves: Vec<(CurveId, ProceduralCurve)>,
    edge_continuities: Vec<EdgeContinuity>,
    edge_ownerships: Vec<EdgeOwnership>,
    vertex_ownerships: Vec<VertexOwnership>,
    face_sidedness: Vec<FaceSidedness>,
    face_native_keys: Vec<FaceNativeKey>,
    tolerant_coedge_parameters: Vec<TolerantCoedgeParameters>,
    tolerant_edge_tails: Vec<TolerantEdgeTail>,
    tolerant_vertex_tails: Vec<TolerantVertexTail>,
    mesh_surface_sentinels: Vec<MeshSurfaceSentinel>,
    transform_hints: Vec<TransformHints>,
    body_native_keys: Vec<BodyNativeKey>,
    wire_topologies: Vec<WireTopology>,
    attributes: Vec<SourceAttribute>,
    unknowns: Vec<UnknownRecord>,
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
    *counts.entry(kind.to_owned()).or_insert(0) += 1;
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
    let header = asm_header::parse(bytes).map(|header| header.metadata);
    decode_with_header(
        ctx,
        records,
        bytes,
        header.as_ref(),
        stream,
        format,
        purpose,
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
    decode_graph(
        scratch,
        records,
        (header, &token_table),
        stream,
        format,
        Purpose::Inspect(Some(bytes)),
        None,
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
    let (header, token_table) = tables;
    let mut out = AsmBrep {
        order: matches!(purpose, Purpose::Unit(_)).then(Box::default),
        ..AsmBrep::default()
    };

    // Index records by RecordTable index (== position for a framed slice).
    let mut by_index: FastMap<i64, &Record> = FastMap::with_capacity_and_hasher(
        records.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );

    for record in records.iter().map(AsRef::as_ref) {
        by_index.insert(
            i64::try_from(record.index).map_err(|_| {
                cadmpeg_core::CodecError::malformed("ASM record index exceeds the i64 range")
            })?,
            record,
        );
    }
    match shared {
        Some(shared) => {
            nurbs::toks::admit_subtype_references_with(
                ctx,
                records,
                token_table,
                &mut shared.reach(),
            )?;
        }
        None => nurbs::toks::admit_subtype_references(ctx, records, token_table)?,
    }
    let save_format_major = header.and_then(crate::kernel_header::KernelHeader::save_format_major);
    let saved_entity_limit = header
        .and_then(|header| header.entity_count)
        .and_then(|count| i64::try_from(count).ok());

    let (mut carriers, inward_normal_surfaces) = decode_analytic_carriers(records)?;
    let mut reach = Reachable {
        neutral: matches!(purpose, Purpose::Neutral(_)),
        ..Default::default()
    };

    let keep = !matches!(purpose, Purpose::State(_) | Purpose::Unit(_));
    let (topology, shell_bytes, source_bytes, withheld_bytes) = match purpose {
        Purpose::Model(bytes)
        | Purpose::Neutral(bytes)
        | Purpose::State(bytes)
        | Purpose::Unit(bytes) => (DecodePurpose::Model, Some(bytes), Some(bytes), Some(bytes)),
        Purpose::Inspect(bytes) => (DecodePurpose::Model, bytes, bytes, None),
        Purpose::History(bytes) => (DecodePurpose::History, Some(bytes), None, None),
    };
    let topology_context = TopologyContext {
        ctx,
        by_index: &by_index,
        token_table,
        shared,
        purpose: topology,
        format,
    };
    keep_faces_and_carriers(
        topology_context,
        &mut out,
        records,
        &mut carriers,
        &mut reach,
    )?;
    walk_reachable_topology(topology_context, &mut out, &mut carriers, &mut reach)?;
    let wire = collect_wire_topology(
        topology_context,
        &mut out,
        records,
        saved_entity_limit,
        &mut carriers,
        &mut reach,
    )?;

    let (reversed_curve_refs, forward_curve_refs) = classify_edge_curve_senses(records, &reach);

    emit_carrier_records(
        &mut out,
        records,
        &mut carriers,
        &reach,
        CurveSenseRefs {
            reversed_curve_refs: &reversed_curve_refs,
            forward_curve_refs: &forward_curve_refs,
        },
        format,
    )?;
    emit_pcurves(&mut out, records, &mut carriers, &reach, format)?;
    emit_points(&mut out, records, &reach, format)?;
    emit_vertices(&mut out, records, &by_index, &reach, format)?;
    emit_edges(
        &mut out,
        records,
        &by_index,
        &reach,
        CurveSenseRefs {
            reversed_curve_refs: &reversed_curve_refs,
            forward_curve_refs: &forward_curve_refs,
        },
        format,
    )?;
    emit_coedges(
        &mut out,
        records,
        CoedgeDecodeInputs {
            token_table,
            save_format_major,
        },
        &carriers,
        &reach,
        format,
    )?;
    emit_loops(&mut out, records, &by_index, &reach, format)?;
    emit_faces(
        ctx,
        &mut out,
        records,
        &by_index,
        &reach,
        &inward_normal_surfaces,
        format,
    )?;
    emit_containers(
        ctx,
        &mut out,
        &ContainerInputs {
            records,
            shell_bytes,
            by_index: &by_index,
            reach: &reach,
            wire: &wire,
            stream,
            format,
        },
    )?;
    let emitted_attributes = emit_attributes(&mut out, records, &by_index, &reach, format)?;
    if let Some(bytes) = source_bytes {
        emit_passthrough_unknowns(ctx, &mut out, records, bytes, &reach, format)?;
    }
    if topology == DecodePurpose::Model {
        given_up::list_withheld(
            ctx,
            &mut out,
            records,
            withheld_bytes.map(|bytes| (bytes, keep)),
            &by_index,
            &reach,
            format,
        )?;
        if keep {
            count_other_records(&mut out, records, &reach, &emitted_attributes)?;
        }
        if source_bytes.is_some() {
            if matches!(purpose, Purpose::Inspect(_)) {
                emit_unknown_annotation_records(
                    ctx, &mut out, records, &by_index, &carriers, stream, format,
                )?;
            } else if keep {
                let emit = if reach.neutral {
                    emit_annotation_records::<true>
                } else {
                    emit_annotation_records::<false>
                };
                emit(ctx, &mut out, records, &by_index, &carriers, stream, format)?;
            } else {
                charge_annotation_records(
                    ctx, &mut out, records, &by_index, &carriers, stream, format,
                )?;
            }
        }

        attach_point_edge_carriers(&mut out, records, format);
        let collapsed = collapsed_edges(records, &by_index, &reach.edges, format)?;
        classify_body_kinds(&mut out, &collapsed);
    } else {
        attach_point_edge_carriers(&mut out, records, format);
    }
    clamp_edge_ranges_to_carrier_domains(&mut out)?;
    if matches!(purpose, Purpose::Neutral(_)) {
        out.face_sidedness.clear();
    }
    out.mark(units::Pass::End, 0);

    Ok(out)
}

fn inherited_attribute_target<S: std::hash::BuildHasher>(
    mut owner: i64,
    by_index: &HashMap<i64, &Record, impl std::hash::BuildHasher>,
    targets: &HashMap<i64, AttributeTarget, S>,
) -> Option<AttributeTarget> {
    for _ in 0..=by_index.len() {
        if let Some(target) = targets.get(&owner) {
            return Some(target.clone());
        }
        let attribute = by_index.get(&owner)?;
        if !attribute.name.ends_with("-attrib") {
            return None;
        }
        owner = attribute_owner(attribute)?;
    }
    None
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
        let table = crate::nurbs::toks::SubtypeTable::from_definitions(vec![(definition, 0)]);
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
            crate::ids::IdFormat::from_literal("f3d"),
            &table
        )
        .is_err());
        assert!(super::decode_with_purpose(
            &ctx,
            &records,
            &[],
            "history",
            crate::ids::IdFormat::from_literal("f3d"),
            super::DecodePurpose::History
        )
        .is_ok());
    }
}
