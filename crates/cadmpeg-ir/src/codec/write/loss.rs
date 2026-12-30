// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary charged by the sealed export wrapper.
//!
//! These codes belong to no codec: the wrapper charges some from a backend's
//! declared arena coverage, and a writer charges the others through the
//! helpers below where it meets the code's condition, so every encoder reports
//! them under one namespace with the spelling and severity of §3.2.

use crate::report::{
    loss::{LossKind, LossNamespace, LossNote, LossTaxonomy, NamespacedLossKind},
    Severity,
};
use crate::schema::EntityKind;
use crate::source_fidelity::{class_list, SourceFidelity};

use super::WritePath;

const NAMESPACE: LossNamespace<'static> = crate::loss_namespace!("export");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExportLossCode {
    ArenaOmitted(EntityKind),
    ProductOmitted,
    /// The output holds a record of this kind as the source file stores it,
    /// without the document's edit (§3.4, Paths item 4).
    EditDropped(EntityKind),
    /// A writer dropped native records of its own namespace (§3.4, W1, W3).
    NativeRecordsOmitted,
    /// The output holds no geometry (§3.5).
    OutputEmpty,
    /// A partial face is not written (§3.4, Content the target cannot hold).
    FacePartial,
    /// A region that is marked or holds a marked shell or a partial face is
    /// not written as a solid (§3.4, Content the target cannot hold).
    SolidPartial,
    /// A feature the target needs a state or names for is not written
    /// (§3.4, Features without their state).
    EvaluationMissing,
    /// A state whose status is `Stale` or `Failed` is written to a target
    /// that has no stale mark (§3.4, Features without their state).
    EvaluationStale,
    /// A parameter's expression is written as its cached value (§5.13).
    ParameterFlattened,
    /// A parameter is written under another name (§5.13).
    ParameterRenamed,
    /// A record's byte positions that no decoder reads have no stated value
    /// (§3.4, Residual bytes).
    RecordResidualUnavailable,
    /// A value is written without a binding the target cannot hold (§3.2).
    ValueUnwritable,
    /// A record of this kind is written with an Error the output's own
    /// validation finds (§3.4, Refusals).
    RecordInvalid(EntityKind),
    /// The output's own validation finds an Error that names no record of a
    /// model arena (§3.4, Refusals).
    RuleInvalid,
    /// A replayed or patched file holds the bytes of an `untyped` retained
    /// record (§3.4, Paths).
    SourceCarried,
    /// A patched file holds the bytes of an `untyped` retained record beside
    /// the edits it wrote (§3.4, Paths).
    SourceUnchecked,
    /// A patched file has no digest, so the writer cannot tell which records
    /// are edited (§3.4, Paths item 4).
    EditUnverified,
    /// A value is written at a coarser resolution than the document states
    /// (§3.2).
    ValueQuantized,
    /// A synthesized or empty file of a same-format source drops the bytes of
    /// an `untyped` retained record (§3.4, Paths).
    SourceDropped,
    /// A link of a patched file names the file the source names, not the
    /// caller's output name (§3.4, Paths item 4).
    LinkUnwritten,
    /// A definition no occurrence places is written placed, in a target that
    /// cannot hold an unplaced definition (§3.4, Encode sets).
    DefinitionPlaced,
    /// A fit's deviations are written as the dimension's own (§5.12).
    FitRestated,
    /// A fit is written without a tolerance (§5.12).
    FitDropped,
    /// A dimension that states a general tolerance is written without that
    /// tolerance (§8.1).
    GeneralToleranceDropped,
    /// A feature is written as an equivalent construction of the target's own
    /// features (§3.4, Lowering a typed operation).
    FeatureLowered,
    /// One edge of a dependency cycle is dropped (§3.4, Dependency cycles).
    DependencyCycleBroken,
    /// The output of a definition of an encode set is not written, while
    /// another output is (§3.4, Encode sets).
    OutputUnwritten,
    /// No output of an encode set holds a record of the document, or the
    /// output that holds it holds it without a record of another output it
    /// names (§3.4, Encode sets).
    RecordUnheld,
}

impl ExportLossCode {
    const fn code(self) -> &'static str {
        match self {
            Self::ArenaOmitted(_) => "arena.omitted",
            Self::ProductOmitted => "product.omitted",
            Self::EditDropped(_) => "edit.dropped",
            Self::NativeRecordsOmitted => "native.records-omitted",
            Self::OutputEmpty => "output.empty",
            Self::FacePartial => "face.partial",
            Self::SolidPartial => "solid.partial",
            Self::EvaluationMissing => "evaluation.missing",
            Self::EvaluationStale => "evaluation.stale",
            Self::ParameterFlattened => "parameter.flattened",
            Self::ParameterRenamed => "parameter.renamed",
            Self::RecordResidualUnavailable => "record.residual-unavailable",
            Self::ValueUnwritable => "value.unwritable",
            Self::RecordInvalid(_) | Self::RuleInvalid => "record.invalid",
            Self::SourceCarried => "source.carried",
            Self::SourceUnchecked => "source.unchecked",
            Self::EditUnverified => "edit.unverified",
            Self::ValueQuantized => "value.quantized",
            Self::SourceDropped => "source.dropped",
            Self::LinkUnwritten => "link.unwritten",
            Self::DefinitionPlaced => "definition.placed",
            Self::FitRestated => "fit.restated",
            Self::FitDropped => "fit.dropped",
            Self::GeneralToleranceDropped => "general_tolerance.dropped",
            Self::FeatureLowered => "feature.lowered",
            Self::DependencyCycleBroken => "dependency.cycle-broken",
            Self::OutputUnwritten => "output.unwritten",
            Self::RecordUnheld => "record.unheld",
        }
    }

    const fn severity(self) -> Severity {
        match self {
            Self::ArenaOmitted(_)
            | Self::ProductOmitted
            | Self::NativeRecordsOmitted
            | Self::OutputEmpty
            | Self::FacePartial
            | Self::SolidPartial
            | Self::EvaluationMissing
            | Self::EvaluationStale
            | Self::ParameterFlattened
            | Self::RecordResidualUnavailable
            | Self::ValueUnwritable
            | Self::SourceUnchecked
            | Self::EditUnverified
            | Self::SourceDropped
            | Self::DefinitionPlaced
            | Self::FitDropped
            | Self::GeneralToleranceDropped
            | Self::DependencyCycleBroken
            | Self::RecordUnheld => Severity::Warning,
            Self::ParameterRenamed
            | Self::SourceCarried
            | Self::ValueQuantized
            | Self::FitRestated
            | Self::FeatureLowered => Severity::Info,
            Self::EditDropped(_)
            | Self::RecordInvalid(_)
            | Self::RuleInvalid
            | Self::LinkUnwritten
            | Self::OutputUnwritten => Severity::Error,
        }
    }

    const fn shared_taxonomy(self) -> LossTaxonomy {
        let kind = match self {
            Self::ArenaOmitted(kind) | Self::EditDropped(kind) | Self::RecordInvalid(kind) => kind,
            Self::NativeRecordsOmitted => return LossTaxonomy::PassthroughRecordOmitted,
            Self::SourceCarried | Self::SourceUnchecked | Self::SourceDropped => {
                return LossTaxonomy::RecordNotTyped;
            }
            Self::LinkUnwritten | Self::OutputUnwritten | Self::RecordUnheld => {
                return LossTaxonomy::AssemblyComponentsExternal;
            }
            Self::DefinitionPlaced => return LossTaxonomy::AssemblyPlacementsNotTransferred,
            Self::OutputEmpty => return LossTaxonomy::NoExportableSolids,
            Self::FacePartial | Self::SolidPartial => {
                return LossTaxonomy::TopologyNotTransferred;
            }
            Self::ProductOmitted
            | Self::EvaluationMissing
            | Self::EvaluationStale
            | Self::ParameterFlattened
            | Self::ParameterRenamed
            | Self::RecordResidualUnavailable
            | Self::ValueUnwritable
            | Self::RuleInvalid
            | Self::EditUnverified
            | Self::ValueQuantized
            | Self::FitRestated
            | Self::FitDropped
            | Self::GeneralToleranceDropped
            | Self::FeatureLowered
            | Self::DependencyCycleBroken => return LossTaxonomy::ParametricRecordOmitted,
        };
        match kind {
            EntityKind::Body
            | EntityKind::Region
            | EntityKind::Shell
            | EntityKind::Face
            | EntityKind::Loop
            | EntityKind::Coedge
            | EntityKind::Edge
            | EntityKind::Vertex => LossTaxonomy::TopologyNotTransferred,
            EntityKind::Point | EntityKind::Surface | EntityKind::Curve => {
                LossTaxonomy::GeometryNotTransferred
            }
            EntityKind::SubdSurface => LossTaxonomy::SubdOmitted,
            EntityKind::Pcurve => LossTaxonomy::PcurveOmitted,
            EntityKind::ProceduralSurface | EntityKind::ProceduralCurve => {
                LossTaxonomy::ProceduralReduced
            }
            EntityKind::Asset => LossTaxonomy::AssetNotTransferred,
            EntityKind::ProductDefinition | EntityKind::Occurrence => {
                LossTaxonomy::AssemblyPlacementsNotTransferred
            }
            EntityKind::Drawing | EntityKind::DeclaredMeasure | EntityKind::SavedView => {
                LossTaxonomy::MetadataNotTransferred
            }
            EntityKind::PmiAnnotation => LossTaxonomy::PmiOmitted,
            EntityKind::Tessellation => LossTaxonomy::TessellationOmitted,
            EntityKind::PointCloud => LossTaxonomy::PointCloudOmitted,
            EntityKind::DesignScope
            | EntityKind::DesignContainer
            | EntityKind::DesignFeature
            | EntityKind::DesignSketch
            | EntityKind::DesignSketchEntity
            | EntityKind::DesignSketchConstraint
            | EntityKind::DesignSpatialSketch
            | EntityKind::DesignSpatialSketchEntity
            | EntityKind::DesignSpatialSketchConstraint
            | EntityKind::DesignParameter
            | EntityKind::DesignSpreadsheet
            | EntityKind::DesignSheetMetalRule
            | EntityKind::DesignProgram
            | EntityKind::DesignConfiguration
            | EntityKind::DesignArrangement
            | EntityKind::DesignPublication
            | EntityKind::DesignEvaluation
            | EntityKind::DesignWeld
            | EntityKind::DesignCableRoute
            | EntityKind::DesignMotionStudy
            | EntityKind::DesignMotionTrace
            | EntityKind::DesignContactSet
            | EntityKind::DesignConfigurationRules => LossTaxonomy::ParametricRecordOmitted,
            EntityKind::Appearance | EntityKind::AppearanceBinding => {
                LossTaxonomy::MaterialNotTransferred
            }
            EntityKind::SourceAttribute | EntityKind::PresentationLayer => {
                LossTaxonomy::AttributesNotTransferred
            }
            EntityKind::PhysicalMaterial
            | EntityKind::MassProperties
            | EntityKind::RigidBody
            | EntityKind::Collider
            | EntityKind::Articulation
            | EntityKind::PhysicsScene
            | EntityKind::SolverSettings => LossTaxonomy::PhysicsNotTransferred,
            EntityKind::ProcessSetup
            | EntityKind::ProcessOperation
            | EntityKind::ProcessFeature
            | EntityKind::ProcessGroup
            | EntityKind::ProcessTool
            | EntityKind::ProcessPreset
            | EntityKind::ProcessMachine
            | EntityKind::ProcessProgram
            | EntityKind::ProcessParameter
            | EntityKind::ProcessToolpath
            | EntityKind::ProcessState => LossTaxonomy::ProcessRecordOmitted,
        }
    }

    fn kind(self) -> LossKind {
        NamespacedLossKind::new(NAMESPACE, self.code(), self.shared_taxonomy()).into()
    }

    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// Sorted, deduplicated list of ids, or `None` when `ids` is empty.
pub fn sorted_unique_ids<I, S>(ids: I) -> Option<Vec<String>>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut ids = ids.into_iter().map(Into::into).collect::<Vec<String>>();
    if ids.is_empty() {
        return None;
    }
    ids.sort_unstable();
    ids.dedup();
    Some(ids)
}

/// `export:native.records-omitted`: the writer dropped these records of its
/// own native namespace. The message gives the count and then every id,
/// sorted, and the note's `count` states the count (§3.2). `None` when
/// `ids` is empty.
#[must_use]
pub fn native_records_omitted<I, S>(format: &str, reason: &str, ids: I) -> Option<LossNote>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let ids = sorted_unique_ids(ids)?;
    Some(
        ExportLossCode::NativeRecordsOmitted
            .note(format!(
                "the {format} write omits {} native record(s) {reason}: {}",
                ids.len(),
                ids.join(", ")
            ))
            .with_count(cadmpeg_core::decode::u64_from_index(ids.len())),
    )
}

/// Export loss codes whose message states a `format` write, a `reason`, and a
/// sorted, deduplicated list of entries (§3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedExportLoss {
    /// `export:evaluation.missing`: the writer writes no item for these features.
    EvaluationMissing,
    /// `export:evaluation.stale`: stale or failed states written without a stale mark.
    EvaluationStale,
    /// `export:parameter.flattened`: parameters written as cached values (§5.13).
    ParameterFlattened,
    /// `export:parameter.renamed`: parameters written under other names (§5.13).
    ParameterRenamed,
    /// `export:record.residual-unavailable`: unstated residual byte positions (§3.4).
    RecordResidualUnavailable,
    /// `export:value.unwritable`: values written without an unwritable binding (§3.2).
    ValueUnwritable,
    /// `export:value.quantized`: values written at coarser resolution (§3.2).
    ValueQuantized,
    /// `export:link.unwritten`: links naming the source file instead of output (§3.4).
    LinkUnwritten,
    /// `export:definition.placed`: unplaced definitions written placed (§3.4).
    DefinitionPlaced,
    /// `export:fit.restated`: fit deviations restated as dimension's own (§5.12).
    FitRestated,
    /// `export:fit.dropped`: fits written without tolerance (§5.12).
    FitDropped,
    /// `export:feature.lowered`: features lowered to target constructions (§3.4).
    FeatureLowered,
    /// `export:dependency.cycle-broken`: dependency cycles broken at these entries (§3.4).
    DependencyCycleBroken,
    /// `export:edit.dropped`: records of this kind written unedited (§3.4).
    EditDropped(EntityKind),
}

impl ListedExportLoss {
    const fn code(self) -> ExportLossCode {
        match self {
            Self::EvaluationMissing => ExportLossCode::EvaluationMissing,
            Self::EvaluationStale => ExportLossCode::EvaluationStale,
            Self::ParameterFlattened => ExportLossCode::ParameterFlattened,
            Self::ParameterRenamed => ExportLossCode::ParameterRenamed,
            Self::RecordResidualUnavailable => ExportLossCode::RecordResidualUnavailable,
            Self::ValueUnwritable => ExportLossCode::ValueUnwritable,
            Self::ValueQuantized => ExportLossCode::ValueQuantized,
            Self::LinkUnwritten => ExportLossCode::LinkUnwritten,
            Self::DefinitionPlaced => ExportLossCode::DefinitionPlaced,
            Self::FitRestated => ExportLossCode::FitRestated,
            Self::FitDropped => ExportLossCode::FitDropped,
            Self::FeatureLowered => ExportLossCode::FeatureLowered,
            Self::DependencyCycleBroken => ExportLossCode::DependencyCycleBroken,
            Self::EditDropped(kind) => ExportLossCode::EditDropped(kind),
        }
    }

    /// Formats a loss note listing `ids` sorted and deduplicated after their
    /// count. Returns `None` when `ids` is empty.
    #[must_use]
    pub fn note<I, S>(self, format: &str, reason: &str, ids: I) -> Option<LossNote>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        listed(self.code(), format, reason, ids)
    }
}

/// The message of a write loss that states what the `format` writer does,
/// `reason`, for each entry of `ids`, listed sorted after their count. `None`
/// when `ids` is empty.
#[must_use]
pub fn listed_message<I, S>(format: &str, reason: &str, ids: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let ids = sorted_unique_ids(ids)?;
    Some(format!(
        "the {format} write {reason} ({}): {}",
        ids.len(),
        ids.join(", ")
    ))
}

pub(super) fn listed<I, S>(
    code: ExportLossCode,
    format: &str,
    reason: &str,
    ids: I,
) -> Option<LossNote>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    listed_message(format, reason, ids).map(|message| code.note(message))
}

/// `export:output.unwritten`: the output of `definition` is not written, for
/// `cause`, while another output of the encode set is (§3.4, Encode sets).
#[must_use]
pub(super) fn output_unwritten(format: &str, definition: &str, cause: &str) -> LossNote {
    ExportLossCode::OutputUnwritten.note(format!(
        "the {format} write holds no output of definition {definition}: {cause}"
    ))
}

/// `export:general_tolerance.dropped`: the annotation is written without the
/// general tolerance of its context definition (§8.1).
///
/// `definition` is that definition's id where the targets name one.
#[must_use]
pub fn general_tolerance_dropped(
    format: &str,
    annotation: &str,
    definition: Option<&str>,
) -> LossNote {
    ExportLossCode::GeneralToleranceDropped.note(match definition {
        Some(definition) => {
            format!("{format} writes {annotation} without the general tolerance of {definition}")
        }
        None => format!("{format} writes {annotation} without its general tolerance"),
    })
}

/// `export:edit.dropped` for one record, or the file, with a message that
/// names it and why its edit is not written (§3.4, Paths item 4).
#[must_use]
pub fn edit_dropped_note(kind: EntityKind, message: impl Into<String>) -> LossNote {
    ExportLossCode::EditDropped(kind).note(message)
}

/// `export:output.empty`: the written file holds no geometry (§3.5).
#[must_use]
pub fn output_empty(message: impl Into<String>) -> LossNote {
    ExportLossCode::OutputEmpty.note(message)
}

/// `export:face.partial`: the writer did not write the partial face `face`
/// (§3.4, Content the target cannot hold).
#[must_use]
pub fn face_partial(format: &str, face: &crate::ids::FaceId) -> LossNote {
    ExportLossCode::FacePartial.note(format!(
        "{format} writes no partial face: {face} does not state its boundary in full"
    ))
}

/// `export:solid.partial`: the writer did not write `region` as a solid,
/// because it is marked or holds a marked shell or a partial face (§3.4,
/// Content the target cannot hold). `form` names what it wrote instead.
#[must_use]
pub fn solid_partial(format: &str, region: &crate::ids::RegionId, form: &str) -> LossNote {
    ExportLossCode::SolidPartial.note(format!(
        "{format} writes no solid for {region}, which does not state every shell or face: {form}"
    ))
}

/// The losses of a writer that omits every partial face and writes no region
/// [`crate::topology::ChildLists::complete_shells`] does not answer for as a
/// solid: `export:face.partial` naming each such face and
/// `export:solid.partial` naming each such region, with `form` saying what the
/// writer writes for it (§3.4, Content the target cannot hold).
#[must_use]
pub fn partial_topology_omitted(
    format: &str,
    geometry: &crate::brep::Topology,
    form: &str,
) -> Vec<LossNote> {
    let faces = geometry
        .faces
        .iter()
        .filter(|face| face.loops.is_partial())
        .map(|face| face_partial(format, &face.id));
    let lists = geometry.child_lists();
    let regions = geometry
        .regions
        .iter()
        .filter(|region| lists.complete_shells(region).is_none())
        .map(|region| solid_partial(format, &region.id, form));
    faces.chain(regions).collect()
}

/// `export:record.invalid`: the writer wrote these records of `kind` from the
/// canonical side, and the output's own validation finds an Error in them
/// (§3.4, Refusals). The message names each record.
#[must_use]
pub fn record_invalid(kind: EntityKind, message: impl Into<String>) -> LossNote {
    ExportLossCode::RecordInvalid(kind).note(message)
}

/// `export:record.invalid` for Errors that name no record of a model arena:
/// the message names each rule (§3.4, Refusals).
#[must_use]
pub fn rule_invalid(message: impl Into<String>) -> LossNote {
    ExportLossCode::RuleInvalid.note(message)
}

/// `export:edit.unverified`: the writer patched a file of which it holds no
/// digest, so it cannot tell which records are edited. The message names the
/// file (§3.4, Paths item 4).
#[must_use]
pub fn edit_unverified(message: impl Into<String>) -> LossNote {
    ExportLossCode::EditUnverified.note(message)
}

/// The losses of a file that `path` wrote from the retained records of
/// `fidelity`: `export:source.carried` for a replay or a patch that holds the
/// bytes of an `untyped` record, and `export:source.unchecked` beside it for a
/// patch. Each note names the records and the classes they can hold (§3.4,
/// Paths).
pub(super) fn carried_source_losses(
    fidelity: Option<&SourceFidelity>,
    path: &WritePath,
) -> Vec<LossNote> {
    let patched = match path {
        WritePath::Synthesized { .. } => return Vec::new(),
        WritePath::VerbatimReplay => false,
        WritePath::Patched { .. } => true,
    };
    let records = untyped_records(fidelity);
    if records.is_empty() {
        return Vec::new();
    }
    let records = records.join("; ");
    let mut losses = vec![ExportLossCode::SourceCarried.note(format!(
        "the file holds the bytes of untyped retained records, content the document does not \
         state: {records}"
    ))];
    if patched {
        losses.push(ExportLossCode::SourceUnchecked.note(format!(
            "the patched file holds the bytes of untyped retained records beside the edits it \
             wrote, unchecked against them: {records}"
        )));
    }
    losses
}

/// `export:source.dropped` for a synthesized file of a same-format source:
/// the note names each `untyped` retained record of `fidelity` and its
/// classes (§3.4, Paths). `None` when `fidelity` holds no such record.
pub(super) fn dropped_source_loss(fidelity: Option<&SourceFidelity>) -> Option<LossNote> {
    let records = untyped_records(fidelity);
    if records.is_empty() {
        return None;
    }
    Some(ExportLossCode::SourceDropped.note(format!(
        "the synthesized file holds none of the bytes of the untyped retained records of its \
         source file: {}",
        records.join("; ")
    )))
}

fn untyped_records(fidelity: Option<&SourceFidelity>) -> Vec<String> {
    fidelity
        .into_iter()
        .flat_map(SourceFidelity::retained_records)
        .filter(|(id, record)| {
            !record.untyped().is_empty()
                && !fidelity.is_some_and(|source| source.cadir_stubs.contains(id.as_str()))
        })
        .map(|(id, record)| format!("{id} ({})", class_list(record.untyped())))
        .collect()
}

#[cfg(test)]
mod tests;
