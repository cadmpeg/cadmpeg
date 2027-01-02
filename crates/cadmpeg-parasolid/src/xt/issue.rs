// SPDX-License-Identifier: Apache-2.0
//! Facts the shared XT layer reports.
//!
//! A host maps every [`XtProjectIssue`] and [`XtLoss`] to its
//! own loss code and message. This module also names the census and
//! completion-budget facts a host reports; it constructs no loss note and
//! carries no host vocabulary.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, LoopId};

use super::carrier::intersection::RejectionCounts;
use super::carrier::support_uv::LaneAttemptStop;
use super::driver::XtStats;
use super::node_kind::NodeKind;
use super::topology::{FaceLoopFailure, ShellRefusal};
use super::XtKind;

/// Why stated trim limits failed to bind directly to an edge curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimFailure {
    /// Evaluating the stated trim limits produced points outside the vertex allowance.
    Missed,
    /// The stated trim limits did not bind to the curve domain.
    Unbound,
}

impl std::fmt::Display for TrimFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missed => f.write_str("states trim limits whose ends miss its vertices"),
            Self::Unbound => f.write_str("states trim limits that do not bind to its curve domain"),
        }
    }
}

/// Which reading supplied a replacement range after stated trim limits failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeRangeSource {
    /// The edge vertices selected a range on the curve.
    Vertices,
    /// The curve domain met the edge vertices.
    Domain,
}

impl std::fmt::Display for EdgeRangeSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vertices => f.write_str("takes the range that its vertices give on its curve"),
            Self::Domain => f.write_str("takes the domain of its curve"),
        }
    }
}

/// Why an edge curve did not yield a parameter range from its vertices or domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnresolvedRangeReason {
    /// The curve has no domain or yielded no sampled minimum.
    NoDomain,
    /// At least one vertex lies farther from the curve than the allowance.
    VertexOffCurve,
    /// The curve passes a vertex more than once within the allowance.
    VertexPassedMultipleTimes,
    /// A closed curve seam lies as near to a vertex as the nearest point.
    SeamAmbiguous,
    /// Both vertices resolve to the same parameter (or an unordered parameter).
    EqualParameters,
    /// The vertices do not select an arc on a circle or ellipse.
    ConicVerticesUnresolved,
    /// A periodic B-curve states no trim limits and is not a vertexless ring.
    PeriodicUntrimmed,
}

impl std::fmt::Display for UnresolvedRangeReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDomain => f.write_str("the curve domain yields no sampled minimum"),
            Self::VertexOffCurve => f.write_str("a vertex misses the curve beyond the allowance"),
            Self::VertexPassedMultipleTimes => {
                f.write_str("the curve passes a vertex more than once within the allowance")
            }
            Self::SeamAmbiguous => {
                f.write_str("the curve seam is as near to a vertex as the nearest point")
            }
            Self::EqualParameters => f.write_str("both vertices map to the same parameter"),
            Self::ConicVerticesUnresolved => {
                f.write_str("its vertices do not select an arc on the conic")
            }
            Self::PeriodicUntrimmed => f.write_str("its periodic B-curve is not a ring"),
        }
    }
}

/// One record or carrier the shared decode left untyped.
///
/// A host maps each fact to its own loss code and message. The fact carries the
/// stream ordinal, byte offset, and record values its report message states.
#[derive(Debug, Clone)]
pub enum XtLoss {
    /// A complete primary EDGE has no typed projection.
    PrimaryEdgeUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the EDGE record in the inflated stream.
        offset: usize,
    },
    /// A complete primary node of a supported non-EDGE kind has no typed
    /// projection.
    PrimaryNodeUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Record kind the primary framing found.
        kind: NodeKind,
        /// Byte offset of the record in the inflated stream.
        offset: usize,
    },
    /// The primary framing stopped before the stream end.
    PrimaryFramingStopped {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// First byte of the unread suffix.
        offset: usize,
    },
    /// A framed stream declared nonzero user-field trailer words that are not
    /// transferred.
    PrimaryUserFieldsUnread {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Declared 4-byte user-field words skipped after each node.
        words: u32,
    },
    /// A framed primary node family that states model content has no
    /// consumer.
    PrimaryFamilyUnread {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Schema node type the primary framing found.
        kind: u16,
        /// Number of that node type in the stream.
        count: u32,
    },
    /// A direct schema token names a numeric base with no established field
    /// lists.
    SchemaBaseUnestablished {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Numeric base schema from the schema token's last component.
        base: u32,
        /// First byte of the stream body the record layouts read from.
        offset: usize,
    },
    /// A direct schema token names a schema with no established field lists,
    /// and its node sequence frames to its terminator with the field lists of
    /// the established schema `lists`.
    SchemaFieldListsAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Schema number from the schema token's last component.
        schema: u32,
        /// Schema number of the field-list set the stream frames with.
        lists: crate::records::AssumedFieldLists,
    },
    /// A blend surface states subtype `E`, and no support of it is the
    /// zero-radius canal of an edge.
    CarrierBlendSubtypeAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the `BLEND_SURF` record in the inflated stream.
        offset: usize,
        /// Serialized subtype byte.
        subtype: u8,
    },
    /// A swept surface whose stated scale is not the least curvature radius of
    /// its section transfers as the sweep at unit parameter speed.
    CarrierSweptScaleAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the `SWEPT_SURF` record in the inflated stream.
        offset: usize,
    },
    /// A swept or spun surface whose section or profile curve does not resolve.
    CarrierSurfaceProfileUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the surface record in the inflated stream.
        offset: usize,
        /// Record type name (`SWEPT_SURF` or `SPUN_SURF`).
        kind: &'static str,
    },
    /// A surface or curve record whose support or basis reference is null.
    CarrierReferenceNull {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the record in the inflated stream.
        offset: usize,
        /// Record type name.
        kind: &'static str,
    },
    /// A spun surface transfers as the full revolution about its profile.
    CarrierSpunFrameAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the `SPUN_SURF` record in the inflated stream.
        offset: usize,
        /// Whether the record states a full revolution.
        full_revolution: bool,
    },
    /// A MESH record received its PSM mesh from the `MESH FILE` sequence that
    /// follows its stream, through the entry its receive index names.
    CarrierMeshReceiveAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the MESH record in the inflated stream.
        offset: usize,
    },
    /// A MESH record states no usable mesh surface.
    CarrierMeshNotTransferred {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the MESH record in the inflated stream.
        offset: usize,
        /// Why the record has no surface.
        cause: &'static str,
    },
    /// POLYLINE records of one stream transfer with the parameter
    /// `base_parm + i` at position `i`.
    CarrierPolylineParameterAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Number of transferred POLYLINE records.
        count: usize,
    },
    /// An intersection chart that ends at a terminator branch point extends by
    /// the chord to the terminator singularity.
    IntersectionTerminatorChordAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the type-38 record in the inflated stream.
        offset: usize,
    },
    /// An open intersection chart end whose LIMIT is absent and that no
    /// unique EDGE endpoint pair witnesses keeps the chart endpoint as the
    /// exact end, by the host reading [`crate::xt::carrier::intersection::AbsentLimit::ChartEnd`].
    IntersectionLimitAbsent {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the type-38 record in the inflated stream.
        offset: usize,
    },
    /// The stored FIN and curve senses run an edge through the seam of its
    /// closed intersection chart; the chart starts at another of its points.
    IntersectionSeamArcAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the type-38 record in the inflated stream.
        offset: usize,
    },
    /// An intersection chart Hvec array holds rows after its `chart_count`
    /// rows; the chart reads the first `chart_count` rows.
    IntersectionChartCountAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the type-38 record in the inflated stream.
        offset: usize,
    },
    /// A POLYLINE record states no usable polyline curve.
    CarrierPolylineNotTransferred {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Byte offset of the POLYLINE record in the inflated stream.
        offset: usize,
        /// Why the record has no curve.
        cause: &'static str,
    },
    /// Wire bodies, wireframe edges, or free vertices of one stream with no
    /// resolvable endpoint, position, or transferable shell.
    WireTopologyNotTransferred {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Wire bodies with no transferable shell.
        bodies: usize,
        /// Wireframe edges with no resolvable endpoint or point.
        edges: usize,
        /// Free vertices with no resolvable point.
        vertices: usize,
    },
    /// Coedge-local curve references of one stream with no resolvable
    /// carrier or with a degenerate interval.
    CoedgeCurveUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Reference count.
        count: usize,
    },
    /// Surface curves of one stream whose parameter-space curve reference is
    /// null.
    SurfaceCurveUnserialized {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Surface curve count.
        count: usize,
    },
    /// Surface curves of one stream whose serialized parameters have no
    /// conversion to the parameters of their support surface.
    SurfaceCurveParametersUnconverted {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Dropped parameter-space curve count.
        count: usize,
    },
    /// Completed intersection lanes on a rolling-ball blend that place a
    /// chart sample outside every edge of their curve on the section
    /// boundary of the opposite support at the nearest spine parameter.
    IntersectionOffEdgeBoundaryAssumed {
        /// Number of lanes read by assumption.
        count: usize,
    },
    /// Intersection curves whose completed lanes miss their ends by more than
    /// the stated fit tolerance.
    IntersectionCacheToleranceRaised {
        /// Number of curves.
        count: usize,
    },
    /// Completed intersection lanes whose end check stopped at its work
    /// slice take their effective fit tolerance as the cache tolerance.
    IntersectionCacheToleranceUnverified {
        /// Number of lanes read by assumption.
        count: usize,
    },
    /// Rolling-ball blends of one stream whose contacts never both evaluate
    /// take the `s = 0` rail on their first serialized support.
    CarrierBlendSectionOrderAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Number of blend surfaces read by assumption.
        count: usize,
    },
    /// FIN pcurves of one stream whose support surface does not evaluate at
    /// the pcurve ends attach by the FIN reference alone.
    FinPcurveIncidenceAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Attached use count.
        count: usize,
    },
    /// FIN pcurves of one stream whose ends evaluate and miss the vertices of
    /// their curved edge do not attach to their coedges.
    FinPcurveRejected {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Rejected use count.
        count: usize,
    },
    /// An edge whose stated trim limits failed to bind directly took a
    /// replacement range from its vertices or from its curve domain.
    EdgeIntervalReanchored {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Neutral edge identity.
        edge: EdgeId,
        /// Why the stated trim limits failed.
        trim: TrimFailure,
        /// Source of the replacement range.
        source: EdgeRangeSource,
    },
    /// An edge kept trim limits that evaluate to the points of an
    /// intersection chart closest to vertices off that chart.
    EdgeIntervalOffChart {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Neutral edge identity.
        edge: EdgeId,
        /// Largest distance from a vertex to its edge end, in millimetres.
        gap: f64,
    },
    /// An edge with a decoded curve stated trim limits that no reading bound;
    /// the edge keeps its curve without a parameter range.
    EdgeIntervalDropped {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Neutral edge identity.
        edge: EdgeId,
        /// Why the stated trim limits failed.
        trim: TrimFailure,
        /// Why vertex inversion also produced no range, when it ran.
        fallback: Option<UnresolvedRangeReason>,
    },
    /// An edge stated trim limits, but has no decoded curve carrier.
    EdgeIntervalCurveAbsent {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Neutral edge identity.
        edge: EdgeId,
    },
    /// An edge without trim limits kept its curve without a parameter range
    /// because its vertices or curve domain did not select one range.
    EdgeIntervalUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Neutral edge identity.
        edge: EdgeId,
        /// Why no range was selected.
        reason: UnresolvedRangeReason,
    },
    /// Edges of one stream without a vertex whose trimmed curve states two
    /// points that are not the one point where the edge closes: they are two
    /// points, or the curve starts elsewhere.
    RingEdgeStartConflict {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Edge count.
        count: usize,
        /// Largest distance between two of the points, in millimetres.
        gap: f64,
    },
    /// FINs of one stream whose trimmed curve states an interval that their
    /// pcurve does not cover, or one without a length.
    PcurveIntervalDropped {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// FIN count.
        count: usize,
    },
    /// Degree-1 pcurves of one stream whose trim intervals leave the knot
    /// domain extend linearly to cover those intervals.
    PcurveDomainExtended {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Extended pcurve count.
        count: usize,
    },
    /// Intersection charts of one stream that state points alone, whose
    /// supports give no tangent at one of the points, and that a trimmed curve
    /// or a blend spine reads. They keep the accumulated chords as parameters.
    /// A chart whose search the work limit of the decode ended counts too.
    ChartParametersAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Chart count.
        count: usize,
        /// How many of them the work limit left without a complete search.
        unsearched: usize,
    },
    /// Trimmed curves of one stream whose stored parameters leave the knot
    /// domain of their degree-1 intersection chart take the chart between
    /// those parameters, with the stored points as end poles.
    ChartTrimBounded {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Bounded trimmed-curve count.
        count: usize,
    },
    /// A FIN states a local curve whose coedge has no neutral form.
    CoedgeCurveOwnerAbsent {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the FIN record.
        fin_xmt: u32,
    },
    /// A FIN states a local curve whose trim interval is degenerate.
    CoedgeCurveIntervalDegenerate {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the FIN record.
        fin_xmt: u32,
    },
    /// A graph INTERSECTION record whose references state no construction.
    IntersectionRecordUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the INTERSECTION record.
        xmt: u32,
        /// Byte offset of the record in the inflated stream.
        offset: usize,
    },
    /// Distinct intersection construction records carry one identity.
    IntersectionIdentityDuplicated {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// The identity the records share.
        xmt: u32,
        /// Byte offset of each record that carries the identity.
        offsets: Vec<usize>,
    },
    /// Topology projection leaves a record out because a record it names is
    /// not emitted or its fields have no reading.
    TopologyRecordUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// What the record states that projection cannot read, naming the
        /// record by kind and identity.
        what: String,
    },
    /// A held BODY stores a `res_linear` that states no linear precision.
    BodyResolutionInvalid {
        /// The held body.
        body: BodyId,
        /// The stored value, in metres.
        res_linear: f64,
    },
    /// No `res_linear` is read for a held BODY.
    BodyResolutionUnread {
        /// The held body.
        body: BodyId,
    },
    /// Topology projection withholds a SHELL with no admitted face, or a
    /// BODY with no emitted shell.
    TopologyShellWithheld {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// The withheld record by kind and identity, and why it is withheld.
        what: String,
    },
}

/// A projection decision that omits part of the emitted model.
///
/// The fact carries the source identities its report message states, so a host
/// reproduces the message without reading the node graph again. Each variant
/// maps to one host loss code; the shared layer names none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XtProjectIssue {
    /// A LOOP's FIN ring names no resolvable coedge, so the loop is omitted
    /// and its face is stated partial.
    LoopRingUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the LOOP record.
        loop_xmt: u32,
        /// Face the LOOP belongs to.
        face: FaceId,
        /// Identity minted for the omitted loop.
        loop_id: LoopId,
    },
    /// A LOOP's FIN ring follows its closed backward links because a FIN
    /// forward link names no FIN of the loop whose backward link returns;
    /// the unpaired forward link is not read.
    FinForwardLinkUnpaired {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the LOOP record.
        loop_xmt: u32,
        /// Identity of the FACE record that owns the LOOP.
        face_xmt: u32,
    },
    /// A face's linked loop boundary did not resolve, so the face is stated
    /// partial.
    FaceLoopUnresolved {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the FACE record.
        face_xmt: u32,
        /// Face the projection states partial.
        face: FaceId,
        /// Why the face boundary did not resolve.
        failure: FaceLoopFailure,
    },
    /// A FACE states no loop on a surface that no face covers whole, so the
    /// face is stated partial.
    FaceBoundaryUnstated {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the FACE record.
        face_xmt: u32,
        /// Face the projection states partial.
        face: FaceId,
        /// The kind of surface the face lies on.
        surface: &'static str,
    },
    /// A FACE's sense byte is neither `+` nor `-`, so the face keeps the
    /// forward sense.
    FaceSenseUnstated {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the FACE record.
        face_xmt: u32,
        /// Face that keeps the forward sense.
        face: FaceId,
    },
    /// A BODY that no record carries is withheld: no SHELL of the body is
    /// emitted.
    BodyWithheld {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity the SHELL records name for the body.
        body_xmt: u32,
    },
    /// An emitted BODY stores a value in fields that have no projected role.
    BodyFieldsUnprojected {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the BODY record.
        body_xmt: u32,
        /// The fields that hold a value, in schema order.
        fields: Vec<&'static str>,
    },
    /// An emitted BODY lists child BODY nodes, each the owner of a run of the
    /// REGION chain of the BODY that holds the child's SHELL: each child reads
    /// as the part of the BODY in those REGION nodes, and no child body is
    /// projected.
    BodyChildPartsAssumed {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// Identity of the BODY record.
        body_xmt: u32,
        /// The child BODY identities, in list order.
        parts: Vec<u32>,
    },
    /// A stream holds FACE records, and projection emits no face of it.
    FacesNotEmitted {
        /// Ordinal of the stream in the caller's stream list.
        stream: usize,
        /// The number of FACE records.
        faces: usize,
        /// Why the stream has no SHELL to project, or `None` when it has one
        /// and no FACE of it is admitted.
        refusal: Option<ShellRefusal>,
    },
}

impl XtProjectIssue {
    #[must_use]
    pub(crate) fn partial_face(&self) -> Option<&FaceId> {
        match self {
            Self::LoopRingUnresolved { face, .. }
            | Self::FaceLoopUnresolved { face, .. }
            | Self::FaceBoundaryUnstated { face, .. } => Some(face),
            Self::FinForwardLinkUnpaired { .. }
            | Self::FaceSenseUnstated { .. }
            | Self::BodyWithheld { .. }
            | Self::BodyFieldsUnprojected { .. }
            | Self::BodyChildPartsAssumed { .. }
            | Self::FacesNotEmitted { .. } => None,
        }
    }
}

/// Which phases of bounded intersection pcurve completion stopped at a work
/// bound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PcurveCompletionStatus {
    /// The exact-boundary transfer budget exhausted.
    pub exact_boundary_exhausted: bool,
    /// The opposite-chart transfer budget exhausted.
    pub transfer_exhausted: bool,
    /// The pcurve completion geometry budget exhausted.
    pub geometry_exhausted: bool,
}

/// Which phases of one support-UV completion path stopped at a work bound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SupportUvPhaseStatus {
    /// The sample budget exhausted.
    pub samples_exhausted: bool,
    /// The geometry budget exhausted.
    pub geometry_exhausted: bool,
}

/// Limits of the model-wide geometry budgets, scaled to the selected records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GeometryWorkLimits {
    /// Adaptive geometry certification limit.
    pub adaptive: usize,
    /// Pcurve completion geometry limit.
    pub pcurve_completion: usize,
    pub(crate) pcurve_attachment: usize,
    /// Serialized support-UV geometry limit.
    pub serialized_support_uv: usize,
    /// Direct support-UV completion geometry limit.
    pub support_uv_completion: usize,
    /// Coupled support-UV completion geometry limit.
    pub coupled_support_uv: usize,
}

/// Exhaustion state of every model-wide bounded geometry phase.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompletionBudgetStatus {
    /// Intersection pcurve completion phases.
    pub pcurves: PcurveCompletionStatus,
    /// Serialized support-UV validation.
    pub serialized: SupportUvPhaseStatus,
    /// Direct support-UV completion.
    pub direct: SupportUvPhaseStatus,
    /// Coupled support-UV completion.
    pub coupled: SupportUvPhaseStatus,
    /// The support-UV lane geometry slice budget exhausted.
    pub support_uv_lane_geometry_exhausted: bool,
    /// Opposite-chart transfer sample limit.
    pub transfer_limit: usize,
    /// Support-UV sample limit.
    pub support_uv_limit: usize,
    /// Model-wide geometry work limits.
    pub geometry_limits: GeometryWorkLimits,
}

/// Aggregate carrier counts across the decoded streams, for reporting.
#[derive(Debug, Default)]
pub struct XtCarrierCensus {
    /// Decoded POINT carriers.
    pub points: usize,
    /// Decoded plane surfaces.
    pub planes: usize,
    /// Decoded cylinder surfaces.
    pub cylinders: usize,
    /// Decoded cone surfaces.
    pub cones: usize,
    /// Decoded sphere surfaces.
    pub spheres: usize,
    /// Decoded torus surfaces.
    pub tori: usize,
    /// Decoded NURBS surfaces.
    pub nurbs_surfaces: usize,
    /// Decoded polygonal mesh surfaces.
    pub mesh_surfaces: usize,
    /// Decoded offset surfaces.
    pub offset_surfaces: usize,
    /// Decoded blend surfaces.
    pub blend_surfaces: usize,
    /// Decoded swept surfaces.
    pub swept_surfaces: usize,
    /// Decoded spun surfaces.
    pub spun_surfaces: usize,
    /// Decoded line curves.
    pub lines: usize,
    /// Decoded circle curves.
    pub circles: usize,
    /// Decoded ellipse curves.
    pub ellipses: usize,
    /// Decoded NURBS curves.
    pub nurbs_curves: usize,
    /// Decoded polyline curves.
    pub polyline_curves: usize,
    /// Decoded surface-intersection curves.
    pub intersection_curves: usize,
    /// Surface-intersection constructions that were not emitted.
    pub intersection_rejections: RejectionCounts,
}

impl XtCarrierCensus {
    /// Total decoded surface carriers.
    #[must_use]
    pub fn surfaces(&self) -> usize {
        self.planes
            + self.cylinders
            + self.cones
            + self.spheres
            + self.tori
            + self.nurbs_surfaces
            + self.mesh_surfaces
            + self.offset_surfaces
            + self.blend_surfaces
            + self.swept_surfaces
            + self.spun_surfaces
    }

    /// Total decoded curve carriers.
    #[must_use]
    pub fn curves(&self) -> usize {
        self.lines
            + self.circles
            + self.ellipses
            + self.nurbs_curves
            + self.polyline_curves
            + self.intersection_curves
    }
}

/// Counts of the streams a container classified, by declared stream form.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct XtStreamCensus {
    /// Partition body snapshots.
    pub partition: usize,
    /// Deltas edit overlays.
    pub deltas: usize,
    pub(crate) plain: usize,
    pub(crate) preview: usize,
}

impl XtStreamCensus {
    #[must_use]
    pub(crate) fn from_kinds(kinds: impl IntoIterator<Item = XtKind>) -> Self {
        let mut census = Self::default();
        for kind in kinds {
            match kind {
                XtKind::Partition => census.partition += 1,
                XtKind::Deltas => census.deltas += 1,
                XtKind::Plain | XtKind::Unresolved => census.plain += 1,
                XtKind::Preview => census.preview += 1,
            }
        }
        census
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum LaneSupportClass {
    Blend,
    OffsetOfSpun,
    Offset,
    Spun,
    Swept,
    BSpline,
    Analytic,
    Procedural,
    Absent,
}

impl LaneSupportClass {
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Blend => "blend",
            Self::OffsetOfSpun => "offset of a spun surface",
            Self::Offset => "offset",
            Self::Spun => "spun",
            Self::Swept => "swept",
            Self::BSpline => "B-spline",
            Self::Analytic => "analytic",
            Self::Procedural => "other procedural",
            Self::Absent => "absent",
        }
    }
}

/// Why the geometric completion of one intersection lane ended without a
/// certified pcurve.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LaneGeometryFailure {
    /// The first or last chart sample has no surface parameters within the fit
    /// tolerance: the chart runs past the support's parameter domain or the
    /// blend spine.
    ChartEnd,
    /// An interior chart sample has no surface parameters within the fit
    /// tolerance.
    ChartInterior,
    /// A completion route ran to its end without a lane that reproduces the
    /// chart or the opposite lane within the fit tolerance.
    Route,
    /// No completion route applies to the lane.
    NoRoute,
}

impl LaneGeometryFailure {
    #[must_use]
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::ChartEnd => {
                "a chart end sample has no surface parameters within the fit tolerance"
            }
            Self::ChartInterior => {
                "an interior chart sample has no surface parameters within the fit tolerance"
            }
            Self::Route => "no completion route reproduces the chart within the fit tolerance",
            Self::NoRoute => "no completion route applies",
        }
    }
}

const OPPOSITE_SUPPORT_TRANSFER: &str =
    "transfer of parameter curves from the opposite support surface";

/// Facts of the model-wide geometry phases that stopped at a local work bound.
///
/// The host decides the report text and loss codes; this type names no code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XtCompletionBoundFacts {
    /// Incomplete lanes whose last completion attempt stopped at a work bound.
    pub budget_stopped_lanes: usize,
    pub(crate) geometry_unresolved_lanes: Vec<(LaneSupportClass, LaneGeometryFailure, usize)>,
    /// Phase labels that stopped at a bound, in report order.
    pub bounded_phases: Vec<&'static str>,
    /// Opposite-chart transfer sample limit.
    pub transfer_limit: usize,
    /// Support-UV sample limit.
    pub support_uv_limit: usize,
    /// Model-wide geometry work limits.
    pub geometry_limits: GeometryWorkLimits,
    /// Adaptive geometry certification stopped at its work bound.
    pub adaptive_geometry_exhausted: bool,
}

impl XtCompletionBoundFacts {
    /// Report whether a work bound left intersection pcurve lanes incomplete.
    #[must_use]
    pub fn reports_bounded_completion(&self) -> bool {
        self.budget_stopped_lanes > 0
    }

    /// The text of the phases that stopped at a work limit, when any did.
    #[must_use]
    pub fn bounded_message(&self) -> Option<String> {
        let phases = self
            .adaptive_geometry_exhausted
            .then_some("checks of curves and surfaces against the topology")
            .into_iter()
            .chain(self.bounded_phases.iter().copied())
            .collect::<Vec<_>>();
        if phases.is_empty() {
            return None;
        }
        let lanes = if self.reports_bounded_completion() {
            format!(
                "; {} intersection pcurve lane(s) stopped at a work limit",
                self.budget_stopped_lanes
            )
        } else {
            String::new()
        };
        Some(format!(
            "{} stopped at the work limit before every carrier completed{lanes}",
            phases.join(", ")
        ))
    }

    /// The text of the intersection lanes that geometric completion left
    /// without a certified pcurve, by cause, when it left any.
    #[must_use]
    pub fn unresolved_message(&self) -> Option<String> {
        let causes = self
            .geometry_unresolved_lanes
            .iter()
            .map(|(class, failure, count)| {
                format!(
                    "{count} on {} supports ({})",
                    class.label(),
                    failure.label()
                )
            })
            .collect::<Vec<_>>();
        let lanes: usize = self
            .geometry_unresolved_lanes
            .iter()
            .map(|(_, _, count)| *count)
            .sum();
        (!causes.is_empty()).then(|| {
            format!(
                "{lanes} intersection pcurve lane(s) have no certified parameterization: {}",
                causes.join("; ")
            )
        })
    }
}

fn lane_support_class(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: Option<&cadmpeg_ir::ids::SurfaceId>,
) -> LaneSupportClass {
    use cadmpeg_ir::geometry::{
        procedural_surfaces::ProceduralSurfaceDefinition as Definition, SolvedSurfaceGeometry,
    };
    let Some(surface) = surface else {
        return LaneSupportClass::Absent;
    };
    let definition = |surface: &cadmpeg_ir::ids::SurfaceId| {
        index
            .procedural_surface_for_surface(surface.as_str(), cadmpeg_ir::index::StandardIndex)
            .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
    };
    let spun = |definition: Option<&Definition>| {
        matches!(
            definition,
            Some(Definition::AxisRevolution(_) | Definition::Revolution(_))
        )
    };
    match definition(surface) {
        Some(
            Definition::Blend(_)
            | Definition::G2Blend(_)
            | Definition::RevisionG2Blend { .. }
            | Definition::VariableBlend(_)
            | Definition::VertexBlend(_)
            | Definition::RollingBallJet(_),
        ) => LaneSupportClass::Blend,
        Some(Definition::Offset(offset)) if spun(definition(offset.support())) => {
            LaneSupportClass::OffsetOfSpun
        }
        Some(Definition::Offset(_)) => LaneSupportClass::Offset,
        Some(Definition::AxisRevolution(_) | Definition::Revolution(_)) => LaneSupportClass::Spun,
        Some(Definition::LinearSweep(_) | Definition::Extrusion(_) | Definition::Sweep(_)) => {
            LaneSupportClass::Swept
        }
        Some(_) => LaneSupportClass::Procedural,
        None => match index
            .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
            .and_then(|surface| surface.geometry.solved())
        {
            Some(SolvedSurfaceGeometry::Nurbs(_)) => LaneSupportClass::BSpline,
            Some(_) => LaneSupportClass::Analytic,
            None => LaneSupportClass::Procedural,
        },
    }
}

pub(crate) fn intersection_lanes(
    ir: &CadIr,
) -> impl Iterator<
    Item = (
        &cadmpeg_ir::ids::ProceduralCurveId,
        usize,
        &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide,
    ),
> {
    ir.geometry
        .procedural_curves
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => {
                Some((&procedural.id, context))
            }
            _ => None,
        })
        .flat_map(|(id, context)| {
            context
                .sides()
                .iter()
                .enumerate()
                .map(move |(side, support)| (id, side, support))
        })
}

pub(crate) fn open_intersection_lanes(
    ir: &CadIr,
) -> impl Iterator<
    Item = (
        &cadmpeg_ir::ids::ProceduralCurveId,
        usize,
        &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide,
    ),
> {
    intersection_lanes(ir).filter(|(_, _, support)| support.pcurve.is_none())
}

/// Collect the facts of each bounded model-wide geometry phase and of the
/// intersection lanes that stay incomplete.
///
/// The attempt log of `stats` names the lanes that the decode left open. A lane
/// whose last attempt stopped at a work bound, or that no attempt reached
/// while a phase was bounded, counts as bounded; any other open lane counts by
/// its support class and geometric failure. A lane that a later step of the
/// host completes or clears does not count.
#[must_use]
pub fn completion_bound_facts(ir: &CadIr, stats: &XtStats) -> XtCompletionBoundFacts {
    let completion_budget = &stats.completion;
    let stopped = |phase: SupportUvPhaseStatus| phase.samples_exhausted || phase.geometry_exhausted;
    let phases = [
        (
            completion_budget.pcurves.exact_boundary_exhausted,
            "transfer of parameter curves from surface boundaries",
        ),
        (
            completion_budget.pcurves.transfer_exhausted,
            OPPOSITE_SUPPORT_TRANSFER,
        ),
        (
            completion_budget.pcurves.geometry_exhausted,
            "fits of parameter curves to intersection charts",
        ),
        (
            stopped(completion_budget.serialized),
            "checks of stored support UV values",
        ),
        (
            stopped(completion_budget.direct),
            "fits of missing support UV values",
        ),
        (
            stopped(completion_budget.coupled),
            "fits of support UV values through the opposite support surface",
        ),
        (
            completion_budget.support_uv_lane_geometry_exhausted,
            "single fits of support UV values",
        ),
    ];
    let mut bounded_phases = phases
        .into_iter()
        .filter_map(|(stopped, label)| stopped.then_some(label))
        .collect::<Vec<_>>();
    let mut budget_stopped_lanes = 0;
    let mut unresolved = Vec::new();
    for (procedural, side, support) in open_intersection_lanes(ir) {
        match stats.lane_attempts.get(&(procedural.clone(), side)) {
            None => {}
            Some(LaneAttemptStop::Budget) => budget_stopped_lanes += 1,
            Some(LaneAttemptStop::Unreached) if !bounded_phases.is_empty() => {
                budget_stopped_lanes += 1;
            }
            Some(LaneAttemptStop::Unreached) => {
                unresolved.push((support.surface.as_ref(), LaneGeometryFailure::NoRoute));
            }
            Some(LaneAttemptStop::Geometry(failure)) => {
                unresolved.push((support.surface.as_ref(), *failure));
            }
        }
    }
    let mut geometry = if unresolved.is_empty() {
        Vec::new()
    } else {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        unresolved
            .into_iter()
            .map(|(surface, failure)| (lane_support_class(&index, surface), failure))
            .collect::<Vec<_>>()
    };
    geometry.sort_unstable();
    if budget_stopped_lanes > 0 && bounded_phases.is_empty() {
        bounded_phases.push(OPPOSITE_SUPPORT_TRANSFER);
    }
    XtCompletionBoundFacts {
        budget_stopped_lanes,
        geometry_unresolved_lanes: geometry
            .chunk_by(|first, second| first == second)
            .filter_map(|lanes| {
                lanes
                    .first()
                    .map(|(class, failure)| (*class, *failure, lanes.len()))
            })
            .collect(),
        bounded_phases,
        transfer_limit: completion_budget.transfer_limit,
        support_uv_limit: completion_budget.support_uv_limit,
        geometry_limits: completion_budget.geometry_limits,
        adaptive_geometry_exhausted: stats.adaptive_geometry_exhausted,
    }
}

fn node_family_name(kind: u16) -> String {
    crate::records::node_type::name(kind).map_or_else(
        || format!("node type {kind}"),
        |name| format!("{name} ({kind})"),
    )
}

impl XtLoss {
    /// Whether this fact duplicates a host-reported nonzero user-field trailer
    /// warning or early-stop framing loss.
    #[must_use]
    pub const fn is_reported_by_host(
        &self,
        reported_user_fields: bool,
        reported_stop: bool,
    ) -> bool {
        matches!(self, Self::PrimaryUserFieldsUnread { .. } if reported_user_fields)
            || matches!(self, Self::PrimaryFramingStopped { .. } if reported_stop)
    }

    /// The ordinal, in the caller's stream list, of the stream that the fact
    /// is about. A fact about the model has none.
    #[must_use]
    pub fn stream(&self) -> Option<usize> {
        match self {
            Self::PrimaryEdgeUnresolved { stream, .. }
            | Self::PrimaryNodeUnresolved { stream, .. }
            | Self::PrimaryFramingStopped { stream, .. }
            | Self::PrimaryUserFieldsUnread { stream, .. }
            | Self::PrimaryFamilyUnread { stream, .. }
            | Self::SchemaBaseUnestablished { stream, .. }
            | Self::SchemaFieldListsAssumed { stream, .. }
            | Self::CarrierBlendSubtypeAssumed { stream, .. }
            | Self::CarrierSweptScaleAssumed { stream, .. }
            | Self::CarrierSurfaceProfileUnresolved { stream, .. }
            | Self::CarrierReferenceNull { stream, .. }
            | Self::CarrierSpunFrameAssumed { stream, .. }
            | Self::CarrierMeshReceiveAssumed { stream, .. }
            | Self::CarrierMeshNotTransferred { stream, .. }
            | Self::CarrierPolylineParameterAssumed { stream, .. }
            | Self::IntersectionTerminatorChordAssumed { stream, .. }
            | Self::IntersectionLimitAbsent { stream, .. }
            | Self::IntersectionSeamArcAssumed { stream, .. }
            | Self::IntersectionChartCountAssumed { stream, .. }
            | Self::CarrierPolylineNotTransferred { stream, .. }
            | Self::WireTopologyNotTransferred { stream, .. }
            | Self::CoedgeCurveUnresolved { stream, .. }
            | Self::SurfaceCurveUnserialized { stream, .. }
            | Self::SurfaceCurveParametersUnconverted { stream, .. }
            | Self::CarrierBlendSectionOrderAssumed { stream, .. }
            | Self::FinPcurveIncidenceAssumed { stream, .. }
            | Self::FinPcurveRejected { stream, .. }
            | Self::EdgeIntervalReanchored { stream, .. }
            | Self::EdgeIntervalOffChart { stream, .. }
            | Self::EdgeIntervalDropped { stream, .. }
            | Self::EdgeIntervalCurveAbsent { stream, .. }
            | Self::EdgeIntervalUnresolved { stream, .. }
            | Self::RingEdgeStartConflict { stream, .. }
            | Self::PcurveIntervalDropped { stream, .. }
            | Self::PcurveDomainExtended { stream, .. }
            | Self::ChartParametersAssumed { stream, .. }
            | Self::ChartTrimBounded { stream, .. }
            | Self::CoedgeCurveOwnerAbsent { stream, .. }
            | Self::CoedgeCurveIntervalDegenerate { stream, .. }
            | Self::IntersectionRecordUnresolved { stream, .. }
            | Self::IntersectionIdentityDuplicated { stream, .. }
            | Self::TopologyRecordUnresolved { stream, .. }
            | Self::TopologyShellWithheld { stream, .. } => Some(*stream),
            Self::IntersectionOffEdgeBoundaryAssumed { .. }
            | Self::IntersectionCacheToleranceRaised { .. }
            | Self::IntersectionCacheToleranceUnverified { .. }
            | Self::BodyResolutionInvalid { .. }
            | Self::BodyResolutionUnread { .. } => None,
        }
    }
}

/// The host-neutral loss text of one fact.
impl std::fmt::Display for XtLoss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PrimaryEdgeUnresolved { offset, .. } => write!(
                f,
                "EDGE at stream byte {offset} has no typed projection; the neutral topology \
                 omits it"
            ),
            Self::PrimaryNodeUnresolved { kind, offset, .. } => write!(
                f,
                "{kind:?} node at stream byte {offset} has no typed projection; the neutral \
                 topology omits it"
            ),
            Self::PrimaryFramingStopped { offset, .. } => write!(
                f,
                "node framing stops at stream byte {offset}; later nodes are not transferred"
            ),
            Self::PrimaryUserFieldsUnread { words, .. } => write!(
                f,
                "{}",
                crate::records::PrimaryReadLosses::user_field_clause(*words)
            ),
            Self::PrimaryFamilyUnread { kind, count, .. } => write!(
                f,
                "the stream frames {count} {} node(s) with no neutral transfer",
                node_family_name(*kind)
            ),
            Self::SchemaBaseUnestablished { base, offset, .. } => write!(
                f,
                "the stream declares schema base {base}; schema field lists are not applied \
                 from stream byte {offset}"
            ),
            Self::SchemaFieldListsAssumed { schema, lists, .. } => write!(
                f,
                "the stream declares direct schema {schema}; its nodes frame with the field \
                 lists of {lists}"
            ),
            Self::CarrierBlendSubtypeAssumed {
                offset, subtype, ..
            } => write!(
                f,
                "BLEND_SURF at stream byte {offset} states subtype {}, and no support of it is \
                 the zero-radius canal of an edge; the surface transfers as a circular \
                 rolling-ball blend",
                subtype.escape_ascii()
            ),
            Self::CarrierSweptScaleAssumed { offset, .. } => write!(
                f,
                "SWEPT_SURF at stream byte {offset} states a scale that is not the least \
                 curvature radius of its section; the surface transfers as the sweep at unit \
                 parameter speed"
            ),
            Self::CarrierSurfaceProfileUnresolved { offset, kind, .. } => write!(
                f,
                "{kind} at stream byte {offset} references a profile curve that does not \
                 resolve; the surface is omitted"
            ),
            Self::CarrierReferenceNull { offset, kind, .. } => write!(
                f,
                "{kind} at stream byte {offset} states a null support or basis reference; \
                 the record is not transferred"
            ),
            Self::CarrierSpunFrameAssumed {
                offset,
                full_revolution,
                ..
            } => write!(
                f,
                "SPUN_SURF at stream byte {offset} transfers as the full revolution {}; the \
                 serialized x_axis and profile limits are not applied",
                if *full_revolution {
                    "about its profile"
                } else {
                    "that contains the serialized profile interval"
                }
            ),
            Self::CarrierMeshReceiveAssumed { offset, .. } => write!(
                f,
                "MESH at stream byte {offset} takes its facets from the MESH FILE stream that \
                 follows its transmit stream, at the list entry its receive index names"
            ),
            Self::CarrierMeshNotTransferred { offset, cause, .. } => write!(
                f,
                "MESH at stream byte {offset} states no usable embedded mesh surface: {cause}"
            ),
            Self::CarrierPolylineParameterAssumed { count, .. } => write!(
                f,
                "{count} POLYLINE record(s) transfer with the parameter base_parm + i at \
                 position i"
            ),
            Self::IntersectionChartCountAssumed { offset, .. } => write!(
                f,
                "intersection at stream byte {offset} reads the first chart_count rows of a \
                 longer chart Hvec array"
            ),
            Self::IntersectionLimitAbsent { offset, .. } => write!(
                f,
                "intersection at stream byte {offset} names a LIMIT record that the stream \
                 does not hold; the chart endpoint, which lies on both supports, stands for \
                 the exact curve end within the chart's chordal_error"
            ),
            Self::IntersectionSeamArcAssumed { offset, .. } => write!(
                f,
                "intersection at stream byte {offset} is a closed chart whose edge runs through \
                 its seam in the direction the stored senses give; the edge takes that arc and \
                 not the other arc between its vertices"
            ),
            Self::IntersectionTerminatorChordAssumed { offset, .. } => write!(
                f,
                "intersection at stream byte {offset} extends its chart from the terminator \
                 branch point to the terminator singularity by a chord"
            ),
            Self::CarrierPolylineNotTransferred { offset, cause, .. } => write!(
                f,
                "POLYLINE at stream byte {offset} states no usable polyline curve: {cause}"
            ),
            Self::WireTopologyNotTransferred {
                bodies,
                edges,
                vertices,
                ..
            } => write!(
                f,
                "the stream holds {bodies} wire bod(ies), {edges} wireframe edge(s), and \
                 {vertices} free vertex(es) with no resolvable endpoint, position, or shell"
            ),
            Self::CoedgeCurveUnresolved { count, .. } => write!(
                f,
                "the stream states {count} coedge-local 3D curve(s) with no resolvable carrier"
            ),
            Self::SurfaceCurveUnserialized { count, .. } => write!(
                f,
                "the stream states {count} surface curve(s) with no serialized parameter-space \
                 carrier"
            ),
            Self::SurfaceCurveParametersUnconverted { count, .. } => write!(
                f,
                "{count} surface curve pcurve(s) state parameters with no conversion to the \
                 parameters of their support surface; the pcurves are not transferred"
            ),
            Self::IntersectionOffEdgeBoundaryAssumed { count } => write!(
                f,
                "{count} intersection pcurve lane(s) on a rolling-ball blend place a chart \
                 sample outside every edge of their curve on the section boundary of the \
                 opposite support at the nearest spine parameter; the sample lies on that \
                 section circle and the boundary point is assumed"
            ),
            Self::IntersectionCacheToleranceRaised { count } => write!(
                f,
                "{count} intersection curve(s) have a completed pcurve that misses a curve end by \
                 more than the stated fit tolerance; each cache takes the measured distance of its \
                 pcurves, at most the tolerance under which they were read"
            ),
            Self::IntersectionCacheToleranceUnverified { count } => write!(
                f,
                "{count} completed intersection lane(s) reach the work limit before their \
                 pcurve ends are checked against the curve ends; each cache takes the \
                 effective fit tolerance of its lanes"
            ),
            Self::CarrierBlendSectionOrderAssumed { count, .. } => write!(
                f,
                "{count} BLEND_SURF construction(s) never evaluate both support contacts; their \
                 s = 0 rail is assumed on the first serialized support"
            ),
            Self::FinPcurveIncidenceAssumed { count, .. } => write!(
                f,
                "{count} FIN pcurve(s) attach whose support surface does not evaluate at the \
                 pcurve ends; the edge-vertex incidence is assumed"
            ),
            Self::FinPcurveRejected { count, .. } => write!(
                f,
                "{count} FIN pcurve(s) evaluate to ends that miss the vertices of their curved \
                 edge; the pcurve uses are not attached"
            ),
            Self::EdgeIntervalReanchored {
                edge, trim, source, ..
            } => write!(f, "edge {edge} {trim}; it {source}"),
            Self::EdgeIntervalOffChart { edge, gap, .. } => write!(
                f,
                "edge {edge} keeps trim limits that evaluate to the intersection chart \
                 points closest to its vertices; the vertices lie on both supports up to \
                 {gap:.6} mm off the chart"
            ),
            Self::EdgeIntervalDropped {
                edge,
                trim,
                fallback: Some(why),
                ..
            } => write!(
                f,
                "edge {edge} {trim} and {why}; it keeps its curve without a parameter range"
            ),
            Self::EdgeIntervalDropped {
                edge,
                trim,
                fallback: None,
                ..
            } => write!(
                f,
                "edge {edge} {trim} and no other reading binds; it keeps its curve without a \
                 parameter range"
            ),
            Self::EdgeIntervalCurveAbsent { edge, .. } => write!(
                f,
                "edge {edge} states trim limits, but has no decoded curve; it has no parameter \
                 range"
            ),
            Self::EdgeIntervalUnresolved { edge, reason, .. } => write!(
                f,
                "edge {edge} states no trim limits and {reason}; it keeps its curve without a \
                 parameter range"
            ),
            Self::RingEdgeStartConflict { count, gap, .. } => write!(
                f,
                "{count} edge(s) without a vertex have a trimmed curve whose two points are not \
                 the one point where the edge closes, by up to {gap:.6} mm; each edge starts \
                 where its curve does"
            ),
            Self::PcurveIntervalDropped { count, .. } => write!(
                f,
                "{count} FIN(s) have a trimmed curve whose interval has no length or is not \
                 covered by their pcurve; each coedge keeps the pcurve without that interval"
            ),
            Self::PcurveDomainExtended { count, .. } => write!(
                f,
                "{count} degree-1 pcurve(s) extend linearly past their knot domain to cover \
                 their trim intervals"
            ),
            Self::ChartParametersAssumed {
                count, unsearched, ..
            } => write!(
                f,
                "{count} intersection chart(s) that state points without parameters keep \
                 accumulated chords in place of the native parameters, because the decoder \
                 has no tangent of their supports at each point; its work limit ended the \
                 search for {unsearched} of them; a trimmed curve or a blend spine on such a \
                 chart can miss its stored place"
            ),
            Self::ChartTrimBounded { count, .. } => write!(
                f,
                "{count} trimmed curve(s) whose stored parameters leave the knot domain of \
                 their intersection chart take the chart between those parameters, with the \
                 stored points as end poles"
            ),
            Self::CoedgeCurveOwnerAbsent { fin_xmt, .. } => write!(
                f,
                "FIN {fin_xmt} states a local 3D curve whose coedge has no neutral form"
            ),
            Self::CoedgeCurveIntervalDegenerate { fin_xmt, .. } => {
                write!(f, "FIN {fin_xmt} states a degenerate local curve interval")
            }
            Self::IntersectionRecordUnresolved { xmt, offset, .. } => write!(
                f,
                "INTERSECTION {xmt} at stream byte {offset} states no construction: a reference \
                 is null, or neither surface reference names a record, or the chart and term \
                 references are neither a chart nor null; the record is withheld"
            ),
            Self::IntersectionIdentityDuplicated { xmt, offsets, .. } => write!(
                f,
                "INTERSECTION {xmt} is stored at stream bytes {offsets:?}; each copy is withheld"
            ),
            Self::TopologyRecordUnresolved { what, .. }
            | Self::TopologyShellWithheld { what, .. } => f.write_str(what),
            Self::BodyResolutionInvalid { body, res_linear } => f.write_str(
                &crate::precision::unusable_resolution_message(body.as_str(), Some(*res_linear)),
            ),
            Self::BodyResolutionUnread { body } => f.write_str(
                &crate::precision::unusable_resolution_message(body.as_str(), None),
            ),
        }
    }
}

impl XtProjectIssue {
    /// The ordinal, in the caller's stream list, of the stream that the
    /// decision is about.
    #[must_use]
    pub fn stream(&self) -> usize {
        match self {
            Self::LoopRingUnresolved { stream, .. }
            | Self::FinForwardLinkUnpaired { stream, .. }
            | Self::FaceLoopUnresolved { stream, .. }
            | Self::FaceBoundaryUnstated { stream, .. }
            | Self::FaceSenseUnstated { stream, .. }
            | Self::BodyWithheld { stream, .. }
            | Self::BodyFieldsUnprojected { stream, .. }
            | Self::BodyChildPartsAssumed { stream, .. }
            | Self::FacesNotEmitted { stream, .. } => *stream,
        }
    }
}

/// The host-neutral loss text of one projection decision.
impl std::fmt::Display for XtProjectIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LoopRingUnresolved {
                loop_xmt,
                face,
                loop_id,
                ..
            } => write!(
                f,
                "LOOP {loop_xmt} of face {} names no resolvable FIN ring; loop {} is omitted, \
                 and the face is stated partial",
                face.as_str(),
                loop_id.as_str()
            ),
            Self::FinForwardLinkUnpaired {
                loop_xmt, face_xmt, ..
            } => write!(
                f,
                "LOOP {loop_xmt} of FACE {face_xmt} holds a FIN forward link that names no \
                 reciprocal backward link of the loop; the ring follows its closed backward \
                 links, and the unpaired forward link is not read"
            ),
            Self::FaceLoopUnresolved {
                face_xmt,
                face,
                failure:
                    FaceLoopFailure::LoopChainCut {
                        loop_xmt,
                        previous_xmt,
                    },
                ..
            } => {
                write!(f, "the loop chain of FACE {face_xmt} names LOOP {loop_xmt}")?;
                if let Some(previous_xmt) = previous_xmt {
                    write!(f, " after LOOP {previous_xmt}")?;
                }
                write!(
                    f,
                    "; that LOOP is missing, names no FACE, or another FACE owns it, and face {} \
                     keeps the loops before it",
                    face.as_str()
                )
            }
            Self::FaceLoopUnresolved {
                face_xmt,
                face,
                failure: failure @ FaceLoopFailure::UnresolvedLoopVertex { loop_xmt, .. },
                ..
            } => write!(
                f,
                "LOOP {loop_xmt} of FACE {face_xmt} is omitted: {failure}; face {} is stated \
                 partial",
                face.as_str()
            ),
            Self::FaceLoopUnresolved {
                face_xmt,
                face,
                failure,
                ..
            } => write!(
                f,
                "FACE {face_xmt} has an unresolved boundary: {failure}; face {} is stated \
                 partial",
                face.as_str()
            ),
            Self::FaceBoundaryUnstated {
                face_xmt,
                face,
                surface,
                ..
            } => write!(
                f,
                "FACE {face_xmt} states no loop on a {surface}, which no face covers whole: \
                 face {} is stated partial",
                face.as_str()
            ),
            Self::FaceSenseUnstated { face_xmt, face, .. } => write!(
                f,
                "FACE {face_xmt} stores a sense byte that is neither `+` nor `-`; face {} \
                 keeps the forward sense",
                face.as_str()
            ),
            Self::BodyWithheld { body_xmt, .. } => write!(
                f,
                "BODY {body_xmt} is withheld: no SHELL of the body is emitted"
            ),
            Self::BodyFieldsUnprojected {
                body_xmt, fields, ..
            } => write!(
                f,
                "BODY {body_xmt} stores {} with no projected role; the values are not transferred",
                fields.join(", ")
            ),
            Self::BodyChildPartsAssumed {
                body_xmt, parts, ..
            } => write!(
                f,
                "BODY {body_xmt} lists child BODY {}; each reads as the part of BODY {body_xmt} \
                 in each REGION that names it as owner, and no child body is projected",
                parts
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::FacesNotEmitted { faces, refusal, .. } => {
                write!(f, "no face is emitted for {faces} FACE record(s): ")?;
                match refusal {
                    Some(refusal) => write!(f, "{refusal}"),
                    None => f.write_str("no FACE of a projected SHELL is admitted"),
                }
            }
        }
    }
}

/// What the geometric completion of a decode leaves undone, with its report
/// text. A host maps each kind to its own loss code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XtCompletionLoss {
    /// Geometry phases stopped at a work limit.
    PhasesBounded(String),
    /// Intersection lanes have no certified pcurve.
    LanesUnresolved(String),
    /// Surface-intersection constructions are not transferred.
    IntersectionsRejected(String),
}

impl XtCompletionLoss {
    /// Unwraps the report message of this completion loss.
    #[must_use]
    pub fn into_message(self) -> String {
        match self {
            Self::PhasesBounded(message)
            | Self::LanesUnresolved(message)
            | Self::IntersectionsRejected(message) => message,
        }
    }
}

impl std::fmt::Display for XtCompletionLoss {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PhasesBounded(message)
            | Self::LanesUnresolved(message)
            | Self::IntersectionsRejected(message) => formatter.write_str(message),
        }
    }
}

/// Each loss of the geometric completion of one decode, in report order.
pub fn completion_losses(ir: &CadIr, stats: &XtStats) -> impl Iterator<Item = XtCompletionLoss> {
    let facts = completion_bound_facts(ir, stats);
    let rejected = intersection_rejection_message(stats.counts.intersection_rejections);
    [
        facts.bounded_message().map(XtCompletionLoss::PhasesBounded),
        facts
            .unresolved_message()
            .map(XtCompletionLoss::LanesUnresolved),
        rejected.map(XtCompletionLoss::IntersectionsRejected),
        unconfirmed_pcurves_message(stats).map(XtCompletionLoss::PhasesBounded),
    ]
    .into_iter()
    .flatten()
}

/// The loss text of the pcurves on reordered blends that no measurement places
/// within the bound of their completion, when there are any.
#[must_use]
pub fn unconfirmed_pcurves_message(stats: &XtStats) -> Option<String> {
    let count = stats.unconfirmed_pcurves;
    (count > 0).then(|| {
        format!(
            "{count} pcurve(s) on blends whose supports changed their order have no measured \
             distance from their edge within the bound of their completion; each states its \
             measured distance, or that bound if there is none"
        )
    })
}

/// The loss text of the surface-intersection constructions that did not
/// transfer, by cause, when any did not.
#[must_use]
pub fn intersection_rejection_message(rejected: RejectionCounts) -> Option<String> {
    let parts = [
        ("missing support", rejected.missing_support),
        ("missing chart", rejected.missing_chart),
        ("unresolved start term", rejected.missing_start_term),
        ("unresolved end term", rejected.missing_end_term),
        (
            "endpoint outside the chart tolerance",
            rejected.endpoint_mismatch,
        ),
    ]
    .into_iter()
    .filter(|(_, count)| *count > 0)
    .map(|(reason, count)| format!("{count} with {reason}"))
    .collect::<Vec<_>>();
    (!parts.is_empty()).then(|| {
        format!(
            "{} surface-intersection construction(s) are not transferred: {}",
            rejected.total(),
            parts.join(", ")
        )
    })
}
