// SPDX-License-Identifier: Apache-2.0
//! Export reports, write-path fidelity, entity census, and feature lowering.

use std::collections::BTreeMap;
use std::fmt;

use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::design::feature::{Feature, FeatureOperation, OperationFamily};
use crate::design::ids::{FeatureId, ParameterId};
use crate::document::CensusKey;
use crate::report::loss::LossNote;

/// Entity census and fidelity details from a successful export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ExportReport {
    /// The canonical CADIR document or the native dialect that the export wrote.
    identity: ExportIdentity,
    /// Entity counts and the semantic basis on which they were measured.
    pub census: EntityCensus,
    /// Which write path produced the exported bytes, and how that path resolved
    /// source fidelity.
    write_path: WritePath,
    /// Why a writer with a patch or replay path synthesized a file of a
    /// same-format source (§3.4, Paths).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_synthesis_cause"
    )]
    pub(crate) synthesis_cause: Option<SynthesisCause>,
    /// Omitted, normalized, or reduced content.
    pub losses: Vec<LossNote>,
    /// Informational details about the export path.
    pub notes: Vec<String>,
    /// Per-feature lowering outcomes. Omitted when the writer reports none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lowering"
    )]
    pub(crate) lowering: Option<LoweringReport>,
}

cadmpeg_core::named_optional_field!(
    deserialize_synthesis_cause,
    SynthesisCause,
    "synthesis_cause"
);
cadmpeg_core::named_optional_field!(deserialize_lowering, LoweringReport, "lowering");
cadmpeg_core::named_optional_field!(deserialize_source_name, NonBlankString, "source_name");

/// Why a writer with a patch or replay path synthesized a file of a
/// same-format source (§3.4, Paths).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SynthesisCause {
    /// The writer declined the patch and replay paths for the file.
    PatchDeclined {
        /// Why the source could not carry the document.
        reason: String,
    },
}

impl fmt::Display for SynthesisCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PatchDeclined { reason } => write!(f, "patch declined: {reason}"),
        }
    }
}

/// What an export report describes: the canonical CADIR document, or one
/// native dialect.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ExportIdentity {
    /// The dialect-free canonical CADIR document.
    Cadir {},
    /// A current native export, identified by its resolved target.
    Native {
        /// Resolved native dialect written.
        target: DialectId,
    },
}

/// Which of an encoder's write paths produced the exported bytes.
///
/// An encoder that retains its source bytes has two ways to answer "write this
/// document": copy the retained bytes out, or run the writer. The two are
/// indistinguishable from the output alone whenever the writer happens to
/// reproduce the input, so a round-trip test that only compares bytes cannot say
/// which one it exercised — and a test over an unedited document takes the copy
/// path, proving nothing about the writer. This value is set at the branch the
/// encoder actually took, never derived from the output afterwards, so the
/// distinction is a fact the caller can assert on.
///
/// Each arm carries the fidelity resolutions that path admits, so a path and a
/// resolution it can never produce have no spelling.
///
/// The variants are ordered by how much of the output the encoder authored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum WritePath {
    /// Retained source bytes were copied to the output unchanged. No writer code
    /// ran, so the output says nothing about the writer.
    VerbatimReplay {
        /// How the replay resolved decode-time source fidelity.
        fidelity: ReplayFidelity,
    },
    /// The writer ran and consumed retained source content, rewriting part of a
    /// container it did not author in full.
    Patched {
        /// How the patch resolved decode-time source fidelity.
        fidelity: FidelityResolution,
    },
    /// The writer ran over neutral IR content alone, authoring every output byte.
    Synthesized {
        /// How the synthesized write resolved decode-time source fidelity.
        fidelity: SynthesisFidelity,
    },
}

impl fmt::Display for WritePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::VerbatimReplay { .. } => "verbatim_replay",
            Self::Patched { .. } => "patched",
            Self::Synthesized { .. } => "synthesized",
        })
    }
}

/// The fidelity resolutions a verbatim replay admits.
///
/// A replay copies retained source bytes, so it either consumed the fidelity it
/// was given or was given none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", tag = "kind")]
#[serde(deny_unknown_fields)]
pub enum ReplayFidelity {
    /// The input had no decode-time fidelity state.
    NotProvided {},
    /// Preserved source content was consumed successfully.
    Replayed {},
}

impl From<ReplayFidelity> for FidelityResolution {
    fn from(fidelity: ReplayFidelity) -> Self {
        match fidelity {
            ReplayFidelity::NotProvided {} => Self::NotProvided {},
            ReplayFidelity::Replayed {} => Self::Replayed {},
        }
    }
}

/// The fidelity resolutions a synthesized write admits.
///
/// Synthesis authors every output byte from neutral IR, so it never replays
/// source content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", tag = "kind")]
#[serde(deny_unknown_fields)]
pub enum SynthesisFidelity {
    /// The input had no decode-time fidelity state.
    NotProvided {},
    /// The encoder does not consume source fidelity.
    NotConsumed {},
    /// Fidelity was available but could not be consumed.
    Degraded {
        /// Explanation of the degradation.
        reason: String,
    },
}

impl From<SynthesisFidelity> for FidelityResolution {
    fn from(fidelity: SynthesisFidelity) -> Self {
        match fidelity {
            SynthesisFidelity::NotProvided {} => Self::NotProvided {},
            SynthesisFidelity::NotConsumed {} => Self::NotConsumed {},
            SynthesisFidelity::Degraded { reason } => Self::Degraded { reason },
        }
    }
}

/// How an encoder resolved optional source fidelity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", tag = "kind")]
#[serde(deny_unknown_fields)]
pub enum FidelityResolution {
    /// The input had no decode-time fidelity state.
    NotProvided {},
    /// Preserved source content was consumed successfully.
    Replayed {},
    /// The encoder does not consume source fidelity.
    NotConsumed {},
    /// Fidelity was available but could not be consumed.
    Degraded {
        /// Explanation of the degradation.
        reason: String,
    },
}

/// The model against which export entity counts were measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum CensusBasis {
    /// Counts describe records emitted in the target format.
    TargetRecords,
    /// Counts describe input IR arenas.
    IrArenas,
}

/// Explicitly based entity counts for one export.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EntityCensus {
    /// Semantic basis of `counts`.
    pub basis: CensusBasis,
    /// Counts keyed by arena or target-record kind.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub counts: BTreeMap<CensusKey, usize>,
}

impl EntityCensus {
    /// Total count across every census row.
    pub fn total(&self) -> usize {
        self.counts.values().sum()
    }
}

impl ExportReport {
    /// Which write path produced the exported bytes, and how that path resolved
    /// source fidelity.
    #[must_use]
    pub fn write_path(&self) -> &WritePath {
        &self.write_path
    }

    /// Why the writer synthesized a file of a same-format source, for a
    /// writer with a patch or replay path.
    #[must_use]
    pub const fn synthesis_cause(&self) -> Option<&SynthesisCause> {
        self.synthesis_cause.as_ref()
    }

    /// Per-feature lowering outcomes, when the writer reported them.
    #[must_use]
    pub const fn lowering(&self) -> Option<&LoweringReport> {
        self.lowering.as_ref()
    }

    /// The native dialect written, or `None` for neutral CADIR.
    #[must_use]
    pub const fn target(&self) -> Option<&DialectId> {
        match &self.identity {
            ExportIdentity::Cadir {} => None,
            ExportIdentity::Native { target } => Some(target),
        }
    }

    /// Returns the native format namespace, or `"cadir"` for neutral CADIR.
    #[must_use]
    pub fn format(&self) -> &str {
        match &self.identity {
            ExportIdentity::Cadir {} => "cadir",
            ExportIdentity::Native { target } => target.namespace(),
        }
    }

    /// Constructs a report for the neutral CADIR document, which has no native
    /// dialect target.
    #[must_use]
    pub(crate) fn cadir(
        census: EntityCensus,
        write_path: WritePath,
        losses: Vec<LossNote>,
        notes: Vec<String>,
    ) -> Self {
        Self {
            identity: ExportIdentity::Cadir {},
            census,
            write_path,
            synthesis_cause: None,
            losses,
            notes,
            lowering: None,
        }
    }

    /// Constructs a native-format report with its required dialect target.
    ///
    #[must_use]
    pub(crate) fn native(
        target: DialectId,
        census: EntityCensus,
        write_path: WritePath,
        losses: Vec<LossNote>,
        notes: Vec<String>,
    ) -> Self {
        Self {
            identity: ExportIdentity::Native { target },
            census,
            write_path,
            synthesis_cause: None,
            losses,
            notes,
            lowering: None,
        }
    }
}

/// How a source feature operation is known to a lowering report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum FeatureOperationKind {
    /// A typed operation of this family.
    Typed(OperationFamily),
    /// An unresolved operation of this family.
    Unresolved(OperationFamily),
    /// An operation whose meaning is not established.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Native,
    /// A feature defined by stored geometry.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Stored,
}

impl FeatureOperationKind {
    /// Classifies `operation` for a lowering report.
    ///
    /// A typed operation uses its family. An operation whose family cannot be
    /// read is [`Self::Native`].
    #[must_use]
    pub fn from_operation(operation: &FeatureOperation) -> Self {
        match operation {
            FeatureOperation::Unresolved { family, .. } => Self::Unresolved(*family),
            FeatureOperation::Native { .. } => Self::Native,
            FeatureOperation::Stored { .. } => Self::Stored,
            typed => typed.family().map_or(Self::Native, Self::Typed),
        }
    }
}

/// What a writer did with one source feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LoweringOutcome {
    /// The writer kept the feature editable.
    Editable,
    /// The writer froze the feature.
    Frozen,
    /// The writer left the feature out.
    Omitted,
}

/// One source feature's lowering into the written file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FeatureLowering {
    /// The source feature.
    pub source_feature: FeatureId,
    /// The source feature's name. Omitted when the feature has none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_name"
    )]
    pub source_name: Option<NonBlankString>,
    /// How the source operation is known.
    pub source_operation: FeatureOperationKind,
    /// What the writer did with the feature.
    pub outcome: LoweringOutcome,
    /// Names of the target features this source feature became.
    pub target_features: Vec<NonBlankString>,
}

impl FeatureLowering {
    /// Record the target's decision against the effective source feature.
    #[must_use]
    pub fn for_feature(
        source: &Feature,
        outcome: LoweringOutcome,
        target_features: Vec<NonBlankString>,
    ) -> Self {
        Self {
            source_feature: source.id.clone(),
            source_name: source.name.as_deref().and_then(NonBlankString::new),
            source_operation: FeatureOperationKind::from_operation(&source.definition.operation),
            outcome,
            target_features,
        }
    }
}

/// The features a writer froze, and the dependencies that freeze severed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FreezeBoundary {
    /// The target features the freeze wrote.
    pub boundary_targets: Vec<NonBlankString>,
    /// The feature whose lowering froze the boundary.
    pub trigger_feature: FeatureId,
    /// The features the freeze holds.
    pub frozen_features: Vec<FeatureId>,
    /// Parameters whose link across the boundary the freeze severed.
    pub severed_parameters: Vec<ParameterId>,
    /// Features whose link across the boundary the freeze severed.
    pub severed_features: Vec<FeatureId>,
    /// Features downstream of the boundary that stay editable.
    pub live_downstream_features: Vec<FeatureId>,
}

/// Per-feature lowering outcomes and the freeze boundaries they required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct LoweringReport {
    /// One row per source feature the writer considered.
    pub features: Vec<FeatureLowering>,
    /// Each freeze the writer applied.
    pub freeze_boundaries: Vec<FreezeBoundary>,
}

#[cfg(test)]
mod tests;
