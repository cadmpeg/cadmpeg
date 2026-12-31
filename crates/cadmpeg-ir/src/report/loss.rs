// SPDX-License-Identifier: Apache-2.0
//! Transfer-loss vocabulary and attributable loss notes.

use crate::ids::Identity;
use std::collections::BTreeSet;
use std::fmt;

use crate::provenance::SourceProvenance;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::report::Severity;

/// Define a codec loss enum and its complete test inventory.
#[doc(hidden)]
#[macro_export]
macro_rules! loss_codes {
    ($(#[$enum_meta:meta])* $vis:vis enum $name:ident {
        $($(#[$variant_meta:meta])* $variant:ident),* $(,)?
    }) => {
        $(#[$enum_meta])*
        $vis enum $name {
            $($(#[$variant_meta])* $variant),*
        }

        impl $name {
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[$(Self::$variant),*];
        }

        #[cfg(test)]
        const _: &[$name] = $name::ALL;
    };
    ($(#[$enum_meta:meta])* $vis:vis enum $name:ident {
        $($(#[$variant_meta:meta])* $variant:ident => $code:literal),* $(,)?
    }) => {
        $crate::loss_codes! {
            $(#[$enum_meta])*
            $vis enum $name { $($(#[$variant_meta])* $variant),* }
        }

        impl $name {
            #[must_use]
            pub(crate) const fn code(self) -> &'static str {
                match self { $(Self::$variant => $code),* }
            }
        }
    };
    ($(#[$enum_meta:meta])* $vis:vis enum $name:ident {
        $($(#[$variant_meta:meta])* $variant:ident => ($code:literal, $severity:ident, $taxonomy:ident)),* $(,)?
    }) => {
        $crate::loss_codes! {
            $(#[$enum_meta])*
            $vis enum $name { $($(#[$variant_meta])* $variant),* }
        }

        impl $name {
            #[must_use]
            pub(crate) const fn code(self) -> &'static str {
                match self { $(Self::$variant => $code),* }
            }

            #[must_use]
            const fn severity(self) -> $crate::report::Severity {
                match self { $(Self::$variant => $crate::report::Severity::$severity),* }
            }

            const fn shared_taxonomy(self) -> $crate::report::loss::LossTaxonomy {
                match self { $(Self::$variant => $crate::report::loss::LossTaxonomy::$taxonomy),* }
            }
        }
    };
}

/// What subsystem a loss pertains to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum LossCategory {
    /// Geometry (surfaces/curves/points) not transferred or approximated.
    Geometry,
    /// Topology (graph structure) not transferred.
    Topology,
    /// Materials/appearances not transferred.
    Material,
    /// Document metadata not transferred.
    Metadata,
    /// Attributes (names, colors, custom attribs) not transferred.
    Attribute,
    /// Features, sketches, parameters, configurations, or design history not transferred.
    DesignIntent,
    /// Product structure, component occurrences, placements, or external dependencies.
    Product,
    /// Manufacturing process records not transferred.
    Process,
    /// Anything else.
    Other,
}

impl fmt::Display for LossCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Geometry => "geometry",
            Self::Topology => "topology",
            Self::Material => "material",
            Self::Metadata => "metadata",
            Self::Attribute => "attribute",
            Self::DesignIntent => "design_intent",
            Self::Product => "product",
            Self::Process => "process",
            Self::Other => "other",
        })
    }
}

/// Shared cross-codec loss taxonomy.
///
/// Category and default severity live here. Codec-local loss enums map into a
/// taxonomy variant for subsystem reporting; strict-mode floors on a
/// [`LossKind`] are pinned at construction so a later local→taxonomy remap in
/// source does not silently change rejection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
#[serde(deny_unknown_fields)]
pub enum LossTaxonomy {
    /// No geometry stream was located in the container, so no B-rep could be
    /// transferred.
    MissingGeometryStream,
    /// The B-rep topology graph was not transferred, though carriers or a
    /// container were decoded.
    TopologyNotTransferred,
    /// The source topology violates a neutral topology invariant; the decoder
    /// reported the defect and retained only valid neutral topology.
    SourceTopologyInvalid,
    /// B-rep geometry was not transferred, though carriers or a container were
    /// decoded.
    GeometryNotTransferred,
    /// Geometric agreement was checked at sampled parameters only.
    GeometryAgreementSampled,
    /// A reference graph decoded but did not close into a consistent
    /// surface/pcurve/edge/vertex binding.
    ReferenceGraphNotClosed,
    /// Face sense, body kind, or a body/region/shell hierarchy was supplied by
    /// a deterministic gauge because the source fields were unresolved.
    TopologyGaugeSubstituted,
    /// A carrier axis, plane, or orientation was inferred from adjacent
    /// carriers rather than read from a source field.
    CarrierAxisInferred,
    /// Informational carrier or record census; no content was lost.
    CarrierSummary,
    /// Materials or appearances were not transferred.
    MaterialNotTransferred,
    /// Document, feature, or part metadata was not transferred.
    MetadataNotTransferred,
    /// Attributes (names, colors, custom attributes) were not transferred.
    AttributesNotTransferred,
    /// Named feature operations and their dependency tables were retained as
    /// native passthrough rather than replayed.
    FeatureHistoryRetained,
    /// Content of an assembly that lies in another file or layer and did not
    /// transfer. On read: a component, member, placement, link, or layer that
    /// a referenced file holds and the decode did not read or resolve (an
    /// external component file, a missing, undecoded, or cyclic archive
    /// member, an unsolved placement or joint occurrence, an unresolved
    /// component link, an uncomposed layer). On write: an output of an encode
    /// set that is not written, a link to another output that is not written,
    /// or a record that no output holds whole because it needs a record of
    /// another output.
    AssemblyComponentsExternal,
    /// Assembly component occurrence placements were not transferred.
    AssemblyPlacementsNotTransferred,
    /// A record was decoded but yielded no typed IR entity.
    RecordNotTyped,
    /// A decode-time diagnostic surfaced as a loss note; detail is in the
    /// message.
    DecodeDiagnostic,
    /// Stored integrity data does not match the bytes it protects.
    IntegrityFailure,
    /// The source uses a recoverable but noncanonical serialization.
    NoncanonicalSourceSyntax,
    /// The source declares a dialect or specification version whose semantics
    /// the decoder has not verified for that declaration.
    SourceDialectUnverified,
    /// The writer emitted a different dialect from the source dialect, so the
    /// source dialect identity was not preserved.
    SourceDialectDisplaced,
    /// Standalone mesh vertices were stored at reduced (f32) precision by the
    /// source archive.
    MeshVertexPrecision,
    /// Some source object records were not transferred to typed IR.
    ObjectRecordsUntransferred,
    /// An object family or class is not supported and was not transferred.
    UnsupportedObjectFamily,
    /// A named source asset (geometry, material, or other) was not transferred.
    AssetNotTransferred,
    /// The IR contained no exportable solids, so the target representation is
    /// empty.
    NoExportableSolids,
    /// Hidden bodies were omitted from the exported output.
    HiddenBodyOmitted,
    /// A body's non-identity transform was not applied; coordinates are written
    /// in body-local space.
    BodyTransformNotApplied,
    /// Signed or self-intersecting analytic surfaces were normalized to the
    /// target's positive-radius convention.
    AnalyticSurfaceNormalized,
    /// Elliptical cones were reduced to circular conical carriers.
    EllipticalConeReduced,
    /// Edges without a typed 3D curve were omitted from their edge loops.
    CurvelessEdgeOmitted,
    /// Faces resting on an unknown surface were omitted from the exported shell.
    UnknownSurfaceFaceOmitted,
    /// Parameter-space pcurves were not written; consumers recompute trims.
    PcurveOmitted,
    /// Subdivision surfaces were omitted because the writer does not encode
    /// control cages.
    SubdOmitted,
    /// Tessellations were omitted because the writer emits exact geometry only.
    TessellationOmitted,
    /// Point clouds were not represented in the target.
    PointCloudOmitted,
    /// Product-manufacturing-information annotations were not represented in the target.
    PmiOmitted,
    /// Source-object associations were not represented in the target.
    SourceAssociationOmitted,
    /// Uninterpreted passthrough records were not represented in the target.
    PassthroughRecordOmitted,
    /// Procedural surface or curve definitions were reduced to their solved
    /// carriers.
    ProceduralReduced,
    /// Parametric design or history records were not represented in the target.
    ParametricRecordOmitted,
    /// Appearance assets were reduced to base colors; schemas, textures, and
    /// shader properties were dropped.
    AppearanceReduced,
    /// Preserved source bytes required for a byte-exact write were unavailable.
    PreservedSourceUnavailable,
    /// Physical materials, mass properties, rigid bodies, colliders, or joint
    /// drives were not transferred.
    PhysicsNotTransferred,
    /// Manufacturing process records (setups, operations, tools, programs,
    /// toolpaths, or process states) were not represented in the target.
    ProcessRecordOmitted,
}

impl LossTaxonomy {
    /// The stable `snake_case` identifier for this taxonomy variant.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MissingGeometryStream => "missing_geometry_stream",
            Self::TopologyNotTransferred => "topology_not_transferred",
            Self::SourceTopologyInvalid => "source_topology_invalid",
            Self::GeometryNotTransferred => "geometry_not_transferred",
            Self::GeometryAgreementSampled => "geometry_agreement_sampled",
            Self::ReferenceGraphNotClosed => "reference_graph_not_closed",
            Self::TopologyGaugeSubstituted => "topology_gauge_substituted",
            Self::CarrierAxisInferred => "carrier_axis_inferred",
            Self::CarrierSummary => "carrier_summary",
            Self::MaterialNotTransferred => "material_not_transferred",
            Self::MetadataNotTransferred => "metadata_not_transferred",
            Self::AttributesNotTransferred => "attributes_not_transferred",
            Self::FeatureHistoryRetained => "feature_history_retained",
            Self::AssemblyComponentsExternal => "assembly_components_external",
            Self::AssemblyPlacementsNotTransferred => "assembly_placements_not_transferred",
            Self::RecordNotTyped => "record_not_typed",
            Self::DecodeDiagnostic => "decode_diagnostic",
            Self::IntegrityFailure => "integrity_failure",
            Self::NoncanonicalSourceSyntax => "noncanonical_source_syntax",
            Self::SourceDialectUnverified => "source_dialect_unverified",
            Self::SourceDialectDisplaced => "source_dialect_displaced",
            Self::MeshVertexPrecision => "mesh_vertex_precision",
            Self::ObjectRecordsUntransferred => "object_records_untransferred",
            Self::UnsupportedObjectFamily => "unsupported_object_family",
            Self::AssetNotTransferred => "asset_not_transferred",
            Self::NoExportableSolids => "no_exportable_solids",
            Self::HiddenBodyOmitted => "hidden_body_omitted",
            Self::BodyTransformNotApplied => "body_transform_not_applied",
            Self::AnalyticSurfaceNormalized => "analytic_surface_normalized",
            Self::EllipticalConeReduced => "elliptical_cone_reduced",
            Self::CurvelessEdgeOmitted => "curveless_edge_omitted",
            Self::UnknownSurfaceFaceOmitted => "unknown_surface_face_omitted",
            Self::PcurveOmitted => "pcurve_omitted",
            Self::SubdOmitted => "subd_omitted",
            Self::TessellationOmitted => "tessellation_omitted",
            Self::PointCloudOmitted => "point_cloud_omitted",
            Self::PmiOmitted => "pmi_omitted",
            Self::SourceAssociationOmitted => "source_association_omitted",
            Self::PassthroughRecordOmitted => "passthrough_record_omitted",
            Self::ProceduralReduced => "procedural_reduced",
            Self::ParametricRecordOmitted => "parametric_record_omitted",
            Self::AppearanceReduced => "appearance_reduced",
            Self::PreservedSourceUnavailable => "preserved_source_unavailable",
            Self::PhysicsNotTransferred => "physics_not_transferred",
            Self::ProcessRecordOmitted => "process_record_omitted",
        }
    }

    /// Returns the subsystem affected by this kind of loss.
    pub const fn category(self) -> LossCategory {
        match self {
            Self::TopologyNotTransferred
            | Self::SourceTopologyInvalid
            | Self::ReferenceGraphNotClosed
            | Self::TopologyGaugeSubstituted
            | Self::NoExportableSolids
            | Self::HiddenBodyOmitted => LossCategory::Topology,
            Self::MaterialNotTransferred | Self::AppearanceReduced => LossCategory::Material,
            Self::MetadataNotTransferred | Self::SourceAssociationOmitted => LossCategory::Metadata,
            Self::AttributesNotTransferred | Self::PmiOmitted => LossCategory::Attribute,
            Self::FeatureHistoryRetained | Self::ParametricRecordOmitted => {
                LossCategory::DesignIntent
            }
            Self::AssemblyComponentsExternal
            | Self::AssemblyPlacementsNotTransferred
            | Self::PhysicsNotTransferred => LossCategory::Product,
            Self::ProcessRecordOmitted => LossCategory::Process,
            Self::RecordNotTyped
            | Self::DecodeDiagnostic
            | Self::IntegrityFailure
            | Self::NoncanonicalSourceSyntax
            | Self::SourceDialectUnverified
            | Self::SourceDialectDisplaced
            | Self::AssetNotTransferred
            | Self::PassthroughRecordOmitted
            | Self::PreservedSourceUnavailable => LossCategory::Other,
            Self::MissingGeometryStream
            | Self::GeometryNotTransferred
            | Self::GeometryAgreementSampled
            | Self::CarrierAxisInferred
            | Self::CarrierSummary
            | Self::MeshVertexPrecision
            | Self::ObjectRecordsUntransferred
            | Self::UnsupportedObjectFamily
            | Self::BodyTransformNotApplied
            | Self::AnalyticSurfaceNormalized
            | Self::EllipticalConeReduced
            | Self::CurvelessEdgeOmitted
            | Self::UnknownSurfaceFaceOmitted
            | Self::PcurveOmitted
            | Self::SubdOmitted
            | Self::TessellationOmitted
            | Self::PointCloudOmitted
            | Self::ProceduralReduced => LossCategory::Geometry,
        }
    }

    /// Returns the default severity for this kind of loss.
    pub const fn default_severity(self) -> Severity {
        match self {
            Self::CarrierSummary | Self::PassthroughRecordOmitted => Severity::Info,
            Self::MissingGeometryStream | Self::NoExportableSolids | Self::IntegrityFailure => {
                Severity::Error
            }
            _ => Severity::Warning,
        }
    }
}

/// The shared codes §3.2 spells without a namespace, whichever codec charges
/// them, each with the strict floor §3.2 states for it.
pub(crate) const BARE_SHARED_CODES: [(&str, Option<Severity>); 7] = [
    ("record.unreadable", Some(Severity::Error)),
    ("record.undecoded", None),
    ("sidecar.stale", None),
    ("geometry.vertex-tolerance-widened", None),
    ("topology.face-boundary-unstated", None),
    ("target.source-dialect-displaced", None),
    ("target.request-displaced", None),
];

/// The strict floor §3.2 states for a bare shared code. Any other code has
/// the floor its owner pins with [`NamespacedLossKind::with_strict_floor`].
#[must_use]
pub(crate) fn code_strict_floor(code: &str) -> Option<Severity> {
    BARE_SHARED_CODES
        .iter()
        .find(|(shared, _)| *shared == code)
        .and_then(|(_, floor)| *floor)
}

impl fmt::Display for LossTaxonomy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub(crate) const SHARED_LOSS_NAMESPACE: &str = "shared";

/// Machine-readable loss code on the decode/export wire.
///
/// A `kind` tag selects the variant. A shared loss is
/// `{ "kind": "shared", "value": { "kind": "pcurve_omitted" } }`; a codec-local
/// one is `{ "kind": "namespaced", "value": { "namespace": "rhino", "code":
/// "brep.trim-pcurve-dropped", "kind": "pcurve_omitted" } }`, carrying
/// `strict_floor` exactly when the code pins one.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, cadmpeg_derive::DeserializeTagged,
)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum LossKind {
    /// Shared loss whose wire code is determined by its taxonomy.
    Shared {
        /// Shared taxonomy, which is also the local code.
        kind: LossTaxonomy,
    },
    /// Codec-local loss with an independently pinned strict-mode floor.
    Namespaced(NamespacedLossKind),
}

/// A loss namespace other than the reserved shared namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LossNamespace<'a>(&'a str);

/// The reserved shared namespace cannot identify a codec-local loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("LossKind.namespace cannot be shared for a namespaced loss")]
pub struct LossNamespaceError;

impl<'a> LossNamespace<'a> {
    /// Checks a codec-local namespace.
    pub const fn new(namespace: &'a str) -> Result<Self, LossNamespaceError> {
        if matches!(namespace.as_bytes(), b"shared") {
            Err(LossNamespaceError)
        } else {
            Ok(Self(namespace))
        }
    }

    /// Returns the namespace text.
    pub fn as_str(&self) -> &str {
        self.0
    }
}

/// Build a loss namespace from a literal checked during constant evaluation.
///
/// ```compile_fail
/// let _ = cadmpeg_ir::loss_namespace!("shared");
/// ```
#[macro_export]
macro_rules! loss_namespace {
    ($value:literal $(,)?) => {{
        const STATIC_LOSS_NAMESPACE: $crate::report::loss::LossNamespace<'static> =
            match $crate::report::loss::LossNamespace::new($value) {
                Ok(namespace) => namespace,
                Err(_) => panic!("loss namespace literal is reserved"),
            };
        STATIC_LOSS_NAMESPACE
    }};
}

/// An owned loss namespace other than the reserved shared namespace.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "String", into = "String")]
struct LossNamespaceName(String);

impl LossNamespaceName {
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LossNamespaceName {
    type Error = LossNamespaceError;

    fn try_from(namespace: String) -> Result<Self, Self::Error> {
        LossNamespace::new(namespace.as_str())?;
        Ok(Self(namespace))
    }
}

impl From<LossNamespaceName> for String {
    fn from(namespace: LossNamespaceName) -> Self {
        namespace.0
    }
}

/// Codec-local loss identity and classification.
///
/// Fields are private so the reserved `shared` namespace can be constructed
/// only as [`LossKind::Shared`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NamespacedLossKind {
    /// Codec namespace that owns the code.
    namespace: LossNamespaceName,
    /// Local `family.detail` code within the namespace.
    code: String,
    /// Shared taxonomy used for category and default severity.
    #[serde(rename = "kind")]
    taxonomy: LossTaxonomy,
    /// Strict-mode severity floor pinned by this code; absent when it has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_strict_floor"
    )]
    strict_floor: Option<Severity>,
}

impl LossKind {
    /// Shared-namespace code whose local id equals the taxonomy `snake_case` name.
    pub fn shared(taxonomy: LossTaxonomy) -> Self {
        Self::Shared { kind: taxonomy }
    }

    /// Constructs a codec-local loss with its strictness floor.
    pub fn namespaced(
        namespace: LossNamespace<'_>,
        code: impl Into<String>,
        taxonomy: LossTaxonomy,
    ) -> Self {
        NamespacedLossKind::new(namespace, code, taxonomy).into()
    }

    /// Codec or `shared` namespace.
    pub fn namespace(&self) -> &str {
        match self {
            Self::Shared { .. } => SHARED_LOSS_NAMESPACE,
            Self::Namespaced(kind) => kind.namespace.as_str(),
        }
    }

    /// Local code within the namespace.
    pub fn local_code(&self) -> &str {
        match self {
            Self::Shared { kind } => kind.as_str(),
            Self::Namespaced(kind) => &kind.code,
        }
    }

    /// Shared taxonomy used for category and default severity.
    pub const fn taxonomy(&self) -> LossTaxonomy {
        match self {
            Self::Shared { kind } => *kind,
            Self::Namespaced(kind) => kind.taxonomy,
        }
    }

    /// Returns the subsystem affected by this kind of loss.
    pub const fn category(&self) -> LossCategory {
        self.taxonomy().category()
    }

    /// Returns the default severity from the taxonomy.
    pub const fn default_severity(&self) -> Severity {
        self.taxonomy().default_severity()
    }

    /// Returns the strict floor the code pins (§3.2). A shared taxonomy
    /// code pins none.
    pub const fn strict_floor(&self) -> Option<Severity> {
        match self {
            Self::Shared { .. } => None,
            Self::Namespaced(kind) => kind.strict_floor,
        }
    }
}

impl NamespacedLossKind {
    /// Constructs a codec-local loss with its strictness floor.
    pub fn new(
        namespace: LossNamespace<'_>,
        code: impl Into<String>,
        taxonomy: LossTaxonomy,
    ) -> Self {
        let code = code.into();
        Self {
            namespace: LossNamespaceName(namespace.as_str().to_owned()),
            strict_floor: code_strict_floor(&code),
            code,
            taxonomy,
        }
    }

    /// Constructs a codec-local kind from strings admitted by the caller.
    ///
    /// A decoder can reserve and charge both strings before this move.
    pub fn new_owned(
        namespace: String,
        code: String,
        taxonomy: LossTaxonomy,
    ) -> Result<Self, LossNamespaceError> {
        Ok(Self {
            namespace: LossNamespaceName::try_from(namespace)?,
            strict_floor: code_strict_floor(&code),
            code,
            taxonomy,
        })
    }

    /// Pins the strict floor that §3.2 or the codec's format specification
    /// states for the code.
    #[must_use]
    pub fn with_strict_floor(mut self, floor: Option<Severity>) -> Self {
        self.strict_floor = floor;
        self
    }
}

impl From<NamespacedLossKind> for LossKind {
    fn from(kind: NamespacedLossKind) -> Self {
        Self::Namespaced(kind)
    }
}

impl From<LossTaxonomy> for LossKind {
    fn from(taxonomy: LossTaxonomy) -> Self {
        Self::shared(taxonomy)
    }
}

impl fmt::Display for LossKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.namespace(), self.local_code())
    }
}

/// The ids of a give-up that its loss carries, from which the decode
/// wrapper names the records dropped with each give-up (§3.3). The report's
/// wire form leaves them out: its text states them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GiveUpIds {
    Charge {
        named: Identity,
        head: ChargeHead,
        tail: Tail,
    },
    Needs {
        record: Identity,
        needs: Identity,
    },
}

/// The structured fields that render the head of a [`GiveUpIds::Charge`] loss
/// message without searching or replacing text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ChargeHead {
    Record {
        stream: Option<String>,
        offset: u64,
        length: Option<u64>,
        error: String,
    },
    Part {
        kind: &'static str,
        name: Option<String>,
        stream: String,
        offset: u64,
        length: u64,
        error: String,
    },
    Custom {
        nested: Option<(&'static str, String)>,
        text: String,
    },
}

impl ChargeHead {
    pub(crate) fn render(&self, named: &Identity) -> String {
        match self {
            Self::Record {
                stream,
                offset,
                length,
                error,
            } => {
                let span = stream
                    .as_deref()
                    .map(|stream| {
                        let length = length
                            .map(|length| format!(" length={length}"))
                            .unwrap_or_default();
                        format!(" stream={stream:?} offset={offset}{length}")
                    })
                    .unwrap_or_default();
                format!("record {named}{span} given up: {error}")
            }
            Self::Part {
                kind,
                name,
                stream,
                offset,
                length,
                error,
            } => {
                let name = name
                    .as_deref()
                    .map(|name| format!(" {name:?}"))
                    .unwrap_or_default();
                format!(
                    "part {kind}{name} stream={stream:?} offset={offset} length={length} record={named}: {error}"
                )
            }
            Self::Custom {
                nested: Some((kind, stream)),
                text,
            } => format!("part {kind} stream={stream:?} record={named}: {text}"),
            Self::Custom { nested: None, text } => text.clone(),
        }
    }

    pub(crate) fn set_stream(&mut self, new: String, offset: u64) {
        match self {
            Self::Record {
                stream,
                offset: head_offset,
                ..
            } => {
                if stream.is_none() {
                    *head_offset = offset;
                }
                *stream = Some(new);
            }
            Self::Part { stream, .. }
            | Self::Custom {
                nested: Some((_, stream)),
                ..
            } => *stream = new,
            Self::Custom { nested: None, .. } => {}
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Tail {
    pub(crate) dropped: Vec<String>,
    pub(crate) marked: Option<Vec<String>>,
    pub(crate) stated: Vec<String>,
    pub(crate) lost: Vec<String>,
}

/// One attributable instance of incomplete or approximate transfer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LossNote {
    /// Stable machine-readable loss kind.
    pub code: LossKind,
    /// How serious the loss is.
    pub severity: Severity,
    /// Human-readable explanation.
    pub message: String,
    /// Where in the source the loss occurred, when attributable.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_provenance"
    )]
    pub provenance: Option<SourceProvenance>,
    /// The number of source instances the note reports together.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count"
    )]
    pub count: Option<u64>,
    /// The id of the document entity the loss is about, when one is known.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity"
    )]
    pub entity: Option<String>,
    /// The ids of the give-up this note charges or notes, which the decode
    /// wrapper reads (CADIR §3.3). The wire form leaves them out.
    #[serde(skip)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    pub(crate) give_up: Option<Box<crate::report::loss::GiveUpIds>>,
    /// What the note is about beside [`Self::entity`], in the words of the
    /// codec that charges it, so that [`withdraw`] finds it. The wire form
    /// leaves it out.
    #[serde(skip)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    subjects: Vec<Box<str>>,
    /// The field names this note reports, when a later step narrows them
    /// without parsing [`Self::message`]. The wire form leaves them out.
    #[serde(skip)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    fields: Option<Box<[Box<str>]>>,
    /// The number that [`Self::message`] states, when a later step lowers it.
    /// The wire form leaves it out; [`Self::count`] is the number it carries.
    #[serde(skip)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    tally: Option<usize>,
}

impl LossNote {
    /// Creates a loss note with the kind's default severity and no provenance.
    pub fn new(code: impl Into<LossKind>, message: impl Into<String>) -> Self {
        let code = code.into();
        Self {
            severity: code.default_severity(),
            code,
            message: message.into(),
            provenance: None,
            count: None,
            entity: None,
            give_up: None,
            subjects: Vec::new(),
            fields: None,
            tally: None,
        }
    }

    /// Overrides this note's severity.
    #[must_use]
    pub fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// Attaches source provenance to this note.
    #[must_use]
    pub fn with_provenance(mut self, provenance: SourceProvenance) -> Self {
        self.provenance = Some(provenance);
        self
    }

    /// Records that this note reports `count` source instances together.
    #[must_use]
    pub const fn with_count(mut self, count: u64) -> Self {
        self.count = Some(count);
        self
    }

    /// Names the document entity this note is about by its id. The note is
    /// [about](Self::is_about) that entity.
    #[must_use]
    pub fn with_entity(mut self, entity: impl Into<String>) -> Self {
        self.entity = Some(entity.into());
        self
    }

    /// Names one more thing this note is about beside its
    /// [entity](Self::with_entity), for a later [`withdraw`]. A reader of the
    /// report does not get it.
    #[must_use]
    pub fn about(mut self, subject: impl fmt::Display) -> Self {
        self.subjects.push(subject.to_string().into());
        self
    }

    /// Returns whether `subject` is one of the [subjects](Self::subjects) of
    /// this note.
    #[must_use]
    pub fn is_about(&self, subject: impl fmt::Display) -> bool {
        let subject = subject.to_string();
        self.subjects().any(|held| held == subject)
    }

    /// What this note is about: its [entity](Self::with_entity), and each thing
    /// named with [`Self::about`].
    pub fn subjects(&self) -> impl Iterator<Item = &str> {
        self.entity
            .as_deref()
            .into_iter()
            .chain(self.subjects.iter().map(AsRef::as_ref))
    }

    /// Replaces each of the [subjects](Self::subjects) of this note, its entity
    /// included, by what `map` gives for it, where the records it names take
    /// other ids.
    pub fn map_subjects(&mut self, map: impl Fn(&str) -> String) {
        if let Some(entity) = &mut self.entity {
            *entity = map(entity);
        }
        for subject in &mut self.subjects {
            *subject = map(subject).into();
        }
    }

    /// States the number that [`Self::message`] gives, so that a later step can
    /// lower it without parsing the text.
    #[must_use]
    pub const fn with_tally(mut self, tally: usize) -> Self {
        self.tally = Some(tally);
        self
    }

    /// Returns the number stated with [`Self::with_tally`].
    #[must_use]
    pub const fn tally(&self) -> Option<usize> {
        self.tally
    }

    /// Replaces the number stated with [`Self::with_tally`].
    pub const fn set_tally(&mut self, tally: usize) {
        self.tally = Some(tally);
    }

    /// Attaches the field names this note reports so a later step can narrow
    /// them without parsing [`Self::message`].
    #[must_use]
    pub fn with_fields(mut self, fields: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        self.fields = Some(
            fields
                .into_iter()
                .map(|field| Box::from(field.as_ref()))
                .collect(),
        );
        self
    }

    /// Returns the field names attached with [`Self::with_fields`].
    #[must_use]
    pub fn fields(&self) -> Option<&[Box<str>]> {
        self.fields.as_deref()
    }
}

/// Takes back each note of kind `code` that is [about](LossNote::is_about)
/// `subject`, because a later step settled the loss.
pub fn withdraw(losses: &mut Vec<LossNote>, code: &LossKind, subject: impl fmt::Display) {
    let subject = subject.to_string();
    losses.retain(|loss| loss.code != *code || !loss.subjects().any(|held| held == subject));
}

/// The [subjects](LossNote::subjects) of the notes of kind `code`.
pub fn subjects(losses: &[LossNote], code: &LossKind) -> BTreeSet<String> {
    losses
        .iter()
        .filter(|loss| loss.code == *code)
        .flat_map(LossNote::subjects)
        .map(str::to_owned)
        .collect()
}

/// [Withdraws](withdraw) the notes of kind `code` that are about any of
/// `subjects`, in one pass.
pub fn withdraw_all(losses: &mut Vec<LossNote>, code: &LossKind, subjects: &BTreeSet<String>) {
    if subjects.is_empty() {
        return;
    }
    losses.retain(|loss| {
        loss.code != *code || !loss.subjects().any(|subject| subjects.contains(subject))
    });
}

cadmpeg_core::named_optional_field!(deserialize_strict_floor, Severity, "strict_floor");
cadmpeg_core::named_optional_field!(deserialize_provenance, SourceProvenance, "provenance");
cadmpeg_core::named_optional_field!(deserialize_count, u64, "count");
cadmpeg_core::named_optional_field!(deserialize_entity, String, "entity");

#[doc(hidden)]
pub mod decode;
pub(crate) mod read;

#[cfg(test)]
mod tests;
