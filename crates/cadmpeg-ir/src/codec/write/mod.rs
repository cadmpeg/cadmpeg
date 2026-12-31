// SPDX-License-Identifier: Apache-2.0
//! The sealed encoder contract and its blanket implementation.
//!
//! A backend declares the domain its targets come from, receives only a
//! request resolved through that domain, and returns a bare [`ExportBody`].
//! The sealed [`Encoder::plan`] wrapper is the single author of the export's
//! identity and fidelity resolution: a backend cannot report a format, a
//! target, or a fidelity state other than the one it was given.

use crate::topology::{Edge, EdgeEnds};
use std::collections::BTreeMap;
use std::io::Write;

use crate::design::container::Container;
use crate::design::nested_override::RepresentationRef;
use crate::document::CadIr;
use crate::document_digest::Rendering;
use crate::hash::spooled::SpooledPayload;
use crate::ids::FormatId;
use crate::ids::ProductDefinitionId;
use crate::native::NativeToken;
use crate::products::{ProductDefinition, Storage};
use crate::report::{
    check::{Finding, ValidationReport},
    export::{
        CensusBasis, EntityCensus, ExportReport, FidelityResolution, LoweringReport,
        ReplayFidelity, SynthesisCause, SynthesisFidelity, WritePath as ReportWritePath,
    },
    loss::{LossNamespace, LossNote},
    strictness::Strictness,
};
use crate::source_fidelity::SourceFidelity;
use cadmpeg_core::decode::{
    Companions, DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy, LimitScope,
    Omitted, ResourceLimit, ResourceLimits, Spool,
};
use cadmpeg_core::target::{TargetCatalog, TargetRefusal};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

mod cages;
mod canonical;
#[doc(hidden)]
pub use cages::{cage_bodies, cage_bodies_clause, remove_cage_bodies, without_cage_bodies};
mod carried;
mod coverage;
mod encode_set;
#[doc(hidden)]
pub mod kept_source;
mod loss;
mod native;
pub use loss::{
    edit_dropped_note, edit_unverified, face_partial, general_tolerance_dropped, listed_message,
    native_records_omitted, output_empty, partial_topology_omitted, record_invalid, rule_invalid,
    solid_partial, sorted_unique_ids, ListedExportLoss,
};
#[doc(hidden)]
pub mod partial;
#[doc(hidden)]
pub use partial::{
    leave_out, without_faces_and_bodies, without_partial_topology, LeftOut, NamedOutside,
};
mod released;
#[doc(hidden)]
pub use released::{record_ids, release_records, state_record_ids, ReleasedRecords};
mod scene;
pub mod target;

pub use coverage::{
    ArenaCoverage, ArenaDisposition, ArenaDispositions, DesignArenaDispositions,
    ProcessArenaDispositions,
};
pub use native::{NativeDisposition, NativeDispositions};
pub use scene::SceneOptions;
use target::{DialectFree, TargetDomain, TargetRequest, TargetResolution};

/// How a target encoder handles parametric edits.
///
/// [`EditSupport::EvaluatedOnly`] makes [`Encoder::plan`] charge
/// `export:evaluation.stale` for each current state whose status is `Stale`
/// or `Failed` and whose bodies or poses are not empty. The target writes
/// that geometry and stores no stale mark. [`EditSupport::UnverifiedHistory`]
/// and [`EditSupport::VerifiedHistory`] report that loss from `plan_resolved`
/// when the encoder writes such a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditSupport {
    /// Writes evaluated geometry or a scene (`step`, `iges`, `rhino`, `xt`, `usd`).
    /// Refuses `--set`. Admits `--config` when every exported state is current.
    /// [`Encoder::plan`] charges `export:evaluation.stale` for a `Stale` or
    /// `Failed` current state that holds bodies or poses.
    EvaluatedOnly,
    /// Writes construction history. Cache-free edit reopen is unverified, so
    /// `edit` refuses the target. A current-state `export:evaluation.stale`
    /// loss is one [`EncoderBackend::plan_resolved`] records.
    UnverifiedHistory,
    /// Writes construction history with verified cache-free edit reopen, or
    /// writes neutral CADIR. Admits `--set` and `--config`. A current-state
    /// `export:evaluation.stale` loss is one [`EncoderBackend::plan_resolved`]
    /// records.
    VerifiedHistory,
}

/// Implementation surface for one output format.
///
/// Backends declare one target domain and receive only a request already
/// resolved through that domain. Callers use the sealed [`Encoder`] wrapper.
///
/// Decoders interpret source records. CADIR states their portable meaning.
/// Writers lower that meaning to the target. If a writer needs a missing
/// fact, project it in the decoder or extend CADIR. Do not interpret another
/// codec's syntax, identifiers, native operations, or options in a writer.
pub trait EncoderBackend {
    /// Stable output format id, taken from the codec that reads the format.
    const FORMAT: FormatId;

    /// The format's name as this write's losses spell it, as in "the IGES
    /// write omits".
    const NAME: &'static str;

    /// What this backend plans from, the decode the caller requests for it.
    /// [`Encoder::plan`] refuses no document for its scope; a shallower one,
    /// or one that omits a product the demand reads, is planned with a note.
    const DEMAND: DecodeDemand;

    /// Whether the writer has a patch or replay path (§3.4, Paths). For such
    /// a writer [`ExportReport::synthesis_cause`] records why a file of a
    /// same-format source was synthesized.
    const REUSES_SOURCE: bool;

    /// How this encoder handles parametric edits.
    ///
    /// [`EditSupport::EvaluatedOnly`] makes [`Encoder::plan`] charge
    /// `export:evaluation.stale` for each current state whose status is
    /// `Stale` or `Failed` and whose bodies or poses are not empty.
    /// [`EditSupport::UnverifiedHistory`] and [`EditSupport::VerifiedHistory`]
    /// report that loss from [`EncoderBackend::plan_resolved`] when the
    /// encoder writes such a state.
    const EDIT_SUPPORT: EditSupport;

    /// Whether the format holds the rigid bodies of a simulation and the
    /// records about them.
    const HOLDS_PHYSICS: bool = false;

    /// Whether this encoder writes its primary payload through a caller-held
    /// [`Spool`] for at least one target.
    const USES_SPOOL: bool = false;

    /// Whether this encoder writes its primary payload through a caller-held
    /// [`Spool`] for `target`.
    #[must_use]
    fn uses_spool(_target: target::TargetRequest<'_>) -> bool {
        Self::USES_SPOOL
    }

    /// Whether the writer compares a document that its caller states
    /// unedited ([`EncodeInput::unedited`]) with the digests its decode
    /// recorded. Where it does not, the caller's decode records no digest.
    const COMPARES_UNEDITED: bool = true;

    /// Whether the writer writes an instance of a definition that the source
    /// deactivates as it writes a suppressed one (§4, §8.1).
    const APPLIES_DEACTIVATION: bool = false;

    /// Whether the format stores one definition per file (§3.4, Encode
    /// sets). For such a backend [`Encoder::plan`] produces one output per
    /// `File` definition of the document, the root definition included, and
    /// plans each from the part of the document that output holds.
    const DEFINITION_PER_FILE: bool = false;

    /// The domain this backend's targets come from.
    type Target: TargetDomain;

    /// The domain value: [`DialectFree`] or a [`target::Catalog`] of this format's
    /// output flavors.
    const TARGET: Self::Target;

    /// Plans a write from the request resolved by [`Encoder::plan`], in the
    /// encode's session `ctx`, which holds the caller's limits. One encode
    /// is one session: each read of the retained source charges `ctx`, so
    /// the cumulative ceilings bound the whole write. A decode that reads a
    /// written output back runs in a session of its own under the caller's
    /// limits: the output is not input of the encode.
    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: <Self::Target as TargetDomain>::Resolved<'_>,
    ) -> Result<ExportBody, CodecError>;
}

mod encoder_sealed {
    pub trait Sealed {}
    impl<E: super::EncoderBackend> Sealed for E {}
}

/// Public planning interface for an output format.
pub trait Encoder: encoder_sealed::Sealed {
    /// Stable output format id.
    fn id(&self) -> FormatId;

    /// The static catalog of output flavors this encoder can produce.
    ///
    /// Whether a given input reaches one is resolution's answer, not the
    /// catalog's: a patch-only writer's row is reachable only from a retained
    /// source of that flavor, and `plan` refuses by name where it cannot
    /// deliver. Preservation of dialects outside the catalog is not listed
    /// here; [`TargetRequest::Inherit`] and [`TargetRequest::Unnamed`] on a
    /// same-format source ask for it. Ids come from this encoder's own format
    /// namespace only.
    fn targets(&self) -> TargetCatalog;

    /// What this encoder plans from, [`EncoderBackend::DEMAND`].
    fn demand(&self) -> DecodeDemand;

    /// [`EncoderBackend::uses_spool`].
    fn uses_spool(&self, target: target::TargetRequest<'_>) -> bool;

    /// [`EncoderBackend::COMPARES_UNEDITED`].
    fn compares_unedited(&self) -> bool;

    /// [`EncoderBackend::EDIT_SUPPORT`].
    fn edit_support(&self) -> EditSupport;

    /// [`EncoderBackend::HOLDS_PHYSICS`].
    fn holds_physics(&self) -> bool;

    /// The definitions whose outputs [`Self::plan`] produces from `ir`, the
    /// root definition's first; `None` keys the output of a document that
    /// states no root definition. The caller names each one in
    /// [`EncodeInput::outputs`] (§3.4, Encode sets).
    fn output_definitions(&self, ir: &CadIr) -> Vec<Option<ProductDefinitionId>>;

    /// Plans one export of [`EncodeInput::target`] without writing to the
    /// destination.
    ///
    /// Refuses with [`EncodeError::OutputUnnamed`] before planning where
    /// [`EncodeInput::outputs`] names no output the writer produces. Never
    /// refuses on scope. A document that records less depth than
    /// [`Self::demand`] is planned from what it holds, and the report notes
    /// the shortfall. Charges `export:record.invalid` for each Error of the
    /// check ([`EncodeInput::checked`]) that the output carries, then refuses
    /// with [`EncodeError::StrictRejected`] where [`EncodeInput::strictness`]
    /// refuses an entry of the completed report (§3.4, Refusals).
    fn plan(&self, input: EncodeInput<'_>) -> Result<ExportPlan, EncodeError>;
}

impl<E: EncoderBackend> Encoder for E {
    fn id(&self) -> FormatId {
        E::FORMAT
    }

    fn targets(&self) -> TargetCatalog {
        E::TARGET.targets(E::FORMAT)
    }

    fn demand(&self) -> DecodeDemand {
        E::DEMAND
    }

    fn uses_spool(&self, target: target::TargetRequest<'_>) -> bool {
        E::uses_spool(target)
    }

    fn compares_unedited(&self) -> bool {
        E::COMPARES_UNEDITED
    }

    fn edit_support(&self) -> EditSupport {
        E::EDIT_SUPPORT
    }

    fn holds_physics(&self) -> bool {
        E::HOLDS_PHYSICS
    }

    fn output_definitions(&self, ir: &CadIr) -> Vec<Option<ProductDefinitionId>> {
        output_definitions(ir, E::DEFINITION_PER_FILE)
            .into_iter()
            .map(|definition| definition.map(|definition| definition.id.clone()))
            .collect()
    }

    fn plan(&self, input: EncodeInput<'_>) -> Result<ExportPlan, EncodeError> {
        run_export_plan::<E, ()>(input, false, |session, unchecked, outputs| {
            let planned = if let [_] = outputs.as_slice() {
                plan_output(self, session, unchecked).map(
                    |(report, coverage, payload, companions, annotations)| {
                        let census = report.census.clone();
                        let mut outputs = outputs;
                        let mut payloads = vec![(payload, census)];
                        add_companions(&mut outputs, &mut payloads, companions);
                        (report, coverage, outputs, payloads, annotations)
                    },
                )
            } else {
                plan_encode_set(self, session, unchecked, outputs)
            }?;
            Ok((planned, ()))
        })
        .map(|(plan, ())| plan)
    }
}

fn run_export_plan<'a, E: EncoderBackend, Extra>(
    input: EncodeInput<'a>,
    single_output: bool,
    build: impl FnOnce(
        &DecodeContext<'_>,
        EncodeInput<'a>,
        Vec<PlannedOutput>,
    ) -> Result<(PlannedSet, Extra), EncodeError>,
) -> Result<(ExportPlan, Extra), EncodeError> {
    crate::document::check_state_chain_limit(input.ir, &input.limits)
        .map_err(EncodeError::from_backend)?;
    let outputs = planned_outputs(input.ir, input.outputs, E::DEFINITION_PER_FILE)?;
    if single_output && !matches!(outputs.as_slice(), [_]) {
        return Err(EncodeError::failed(CodecError::malformed(format!(
            "the {} plan holds more than one output",
            E::NAME
        ))));
    }
    let unchecked = EncodeInput {
        validation: None,
        ..input
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy {
        limits: input.limits,
    };
    let session = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let built = build(&session, unchecked, outputs);
    if let Some(limit) = session.resource_refusal() {
        return Err(EncodeError::from_backend(CodecError::ResourceLimit(limit)));
    }
    let ((report, coverage, outputs, payloads, annotations), extra) = built?;
    let (payloads, censuses) = payloads.into_iter().unzip();
    let (annotations, annotations_unchanged) = annotations.into_parts();
    let mut plan = ExportPlan {
        report,
        payloads,
        censuses,
        carried_errors: Vec::new(),
        outputs,
        annotations,
        annotations_unchanged,
    };
    if let Some(validation) = input.validation {
        for (finding, kind) in carried::carried(input.ir, validation, &coverage, E::FORMAT) {
            plan.report
                .losses
                .push(carried::invalid_record(finding, kind));
            plan.carried_errors.push(finding.clone());
        }
    }
    match input.strictness.first_refused(&plan.report.losses, false) {
        None => Ok((plan, extra)),
        Some(entry) => Err(EncodeError::StrictRejected(StrictWriteRejection {
            report: Box::new(plan.report),
            entry,
        })),
    }
}

fn plan_output<E: EncoderBackend>(
    encoder: &E,
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<PlannedOutputBody, EncodeError> {
    let target = E::TARGET
        .resolve(input.ir, input.target, E::FORMAT)
        .map_err(EncodeError::from_backend)?;
    let lowered = if E::NAME != CadirEncoder::NAME {
        lower_listed_representations(input.ir)
    } else {
        None
    };
    let encode_input = match &lowered {
        Some((ir, _)) => EncodeInput { ir, ..input },
        None => input,
    };
    let body = encoder
        .plan_resolved(
            ctx,
            NativeToken::new(E::FORMAT),
            encode_input,
            target.clone(),
        )
        .map_err(EncodeError::from_backend)?;
    let mut planned = finish_plan_output::<E>(input, &target, body);
    if let Some((_, split)) = lowered {
        if let Some(loss) = ListedExportLoss::ValueUnwritable.note(
            E::NAME,
            "split these occurrences off their shared prototype to keep the content of their listed representation",
            split.iter().map(crate::ids::OccurrenceId::as_str),
        ) {
            planned.0.losses.push(loss);
        }
    }
    Ok(planned)
}

/// Lowers occurrences selecting a `Listed` representation into occurrences of
/// dedicated product definitions holding only the listed bodies and
/// occurrences, for writers whose targets lack representations (CADIR v11 §9).
fn lower_listed_representations(ir: &CadIr) -> Option<(CadIr, Vec<crate::ids::OccurrenceId>)> {
    use std::collections::{HashMap, HashSet};

    let has_listed = {
        let defs: HashMap<&ProductDefinitionId, &ProductDefinition> = ir
            .model
            .product_definitions
            .iter()
            .map(|def| (&def.id, def))
            .collect();
        ir.model.occurrences.iter().any(|occ| {
            defs.get(&occ.prototype)
                .is_some_and(|proto| crate::products::selected_listed_content(proto, occ).is_some())
        })
    };
    if !has_listed {
        return None;
    }

    let mut out = ir.clone();
    let was_placed: HashSet<ProductDefinitionId> = out
        .model
        .occurrences
        .iter()
        .map(|occ| occ.prototype.clone())
        .collect();
    let mut existing_defs: HashSet<ProductDefinitionId> = out
        .model
        .product_definitions
        .iter()
        .map(|def| def.id.clone())
        .collect();
    let mut existing_occs: HashSet<crate::ids::OccurrenceId> = out
        .model
        .occurrences
        .iter()
        .map(|occ| occ.id.clone())
        .collect();
    let original_occ_count = out.model.occurrences.len();
    let mut split = Vec::new();
    let mut ordinal = 1_usize;

    let mut idx = 0_usize;
    while idx < out.model.occurrences.len() {
        if out.model.occurrences.len() >= crate::queries::placed::MAX_PLACED_INSTANCES {
            break;
        }
        let occ = &out.model.occurrences[idx];
        let Some(proto_pos) = out
            .model
            .product_definitions
            .iter()
            .position(|def| def.id == occ.prototype)
        else {
            idx += 1;
            continue;
        };
        let Some(listed) = crate::products::selected_listed_content(
            &out.model.product_definitions[proto_pos],
            occ,
        ) else {
            idx += 1;
            continue;
        };
        let listed_bodies = listed.bodies.clone();
        let listed_occs = listed.occurrences.clone();
        let proto = out.model.product_definitions[proto_pos].clone();

        let variant_id = loop {
            let candidate =
                ProductDefinitionId::mint(format!("{}-rep{ordinal}", proto.id.as_str()));
            ordinal += 1;
            if let Ok(id) = candidate {
                if existing_defs.insert(id.clone()) {
                    break id;
                }
            }
        };

        let mut new_child_ids = Vec::with_capacity(listed_occs.len());
        let mut new_children = Vec::with_capacity(listed_occs.len());
        for child_id in &proto.occurrences {
            if !listed_occs.contains(child_id) {
                continue;
            }
            let Some(child) = out.model.occurrences.iter().find(|o| o.id == *child_id) else {
                continue;
            };
            let new_child_id = loop {
                let candidate =
                    crate::ids::OccurrenceId::mint(format!("{}-rep{ordinal}", child_id.as_str()));
                ordinal += 1;
                if let Ok(id) = candidate {
                    if existing_occs.insert(id.clone()) {
                        break id;
                    }
                }
            };
            let mut copy = child.clone();
            copy.id = new_child_id.clone();
            new_child_ids.push(new_child_id);
            new_children.push(copy);
        }

        let mut variant = proto;
        variant.id = variant_id.clone();
        variant.storage = Storage::Embedded;
        variant.representations = None;
        variant.default_representation = None;
        variant.instance_bodies.clear();
        variant.bodies.retain(|body| listed_bodies.contains(body));
        variant.occurrences = new_child_ids;

        out.model.product_definitions.push(variant);
        out.model.occurrences.extend(new_children);
        if idx < original_occ_count {
            split.push(out.model.occurrences[idx].id.clone());
        }
        out.model.occurrences[idx].prototype = variant_id;
        out.model.occurrences[idx].representation = None;
        idx += 1;
    }

    // Prune previously placed non-root definitions that now have no incoming occurrences.
    let mut incoming: HashMap<ProductDefinitionId, usize> = HashMap::new();
    for occ in &out.model.occurrences {
        *incoming.entry(occ.prototype.clone()).or_insert(0) += 1;
    }
    let mut pruned: HashSet<ProductDefinitionId> = HashSet::new();
    loop {
        let next: Vec<ProductDefinitionId> = out
            .model
            .product_definitions
            .iter()
            .filter(|def| {
                !def.is_root()
                    && was_placed.contains(&def.id)
                    && !pruned.contains(&def.id)
                    && incoming.get(&def.id).copied().unwrap_or(0) == 0
            })
            .map(|def| def.id.clone())
            .collect();
        if next.is_empty() {
            break;
        }
        let occ_by_id: HashMap<crate::ids::OccurrenceId, ProductDefinitionId> = out
            .model
            .occurrences
            .iter()
            .map(|occ| (occ.id.clone(), occ.prototype.clone()))
            .collect();
        for def_id in next {
            if let Some(def) = out
                .model
                .product_definitions
                .iter()
                .find(|d| d.id == def_id)
            {
                for child_id in &def.occurrences {
                    if let Some(target) = occ_by_id.get(child_id) {
                        if let Some(count) = incoming.get_mut(target) {
                            *count = count.saturating_sub(1);
                        }
                    }
                }
            }
            pruned.insert(def_id);
        }
    }
    if !pruned.is_empty() {
        let removed_occs: HashSet<crate::ids::OccurrenceId> = out
            .model
            .product_definitions
            .iter()
            .filter(|def| pruned.contains(&def.id))
            .flat_map(|def| def.occurrences.iter().cloned())
            .collect();
        let pruned_bodies: HashSet<crate::ids::BodyId> = out
            .model
            .product_definitions
            .iter()
            .filter(|def| pruned.contains(&def.id))
            .flat_map(ProductDefinition::listed_bodies)
            .cloned()
            .collect();
        out.model
            .product_definitions
            .retain(|def| !pruned.contains(&def.id));
        out.model
            .occurrences
            .retain(|occ| !removed_occs.contains(&occ.id));
        let kept_bodies: HashSet<crate::ids::BodyId> = out
            .model
            .product_definitions
            .iter()
            .flat_map(ProductDefinition::listed_bodies)
            .cloned()
            .collect();
        let dropped_bodies: HashSet<crate::ids::BodyId> =
            pruned_bodies.difference(&kept_bodies).cloned().collect();
        if !dropped_bodies.is_empty() {
            out.geometry
                .bodies
                .retain(|body| !dropped_bodies.contains(&body.id));
        }
    }

    Some((out, split))
}

fn finish_plan_output<E: EncoderBackend>(
    input: EncodeInput<'_>,
    target: &impl TargetResolution,
    body: ExportBody,
) -> PlannedOutputBody {
    let ExportBody {
        bytes,
        census,
        write_path,
        coverage,
        native,
        losses: body_losses,
        mut notes,
        lowering,
        synthesis_cause,
        written_row,
        annotations,
        annotations_unchanged,
        spooled,
        companions,
    } = body;
    let plan_annotations = if annotations_unchanged {
        PlanAnnotations::Unchanged
    } else {
        annotations.map_or(PlanAnnotations::None, PlanAnnotations::Owned)
    };
    let payload = match spooled {
        Some(payload) => Payload::Spooled(payload),
        None => Payload::Held(bytes),
    };
    let namespace = const {
        match LossNamespace::new(E::FORMAT.as_str()) {
            Ok(namespace) => namespace,
            Err(_) => panic!("an encoder format is a loss namespace"),
        }
    };
    let (identity, mut losses) = target.report_target(
        namespace,
        matches!(write_path, WritePath::Synthesized { .. }),
        written_row,
    );
    let displaced = losses
        .iter()
        .any(|loss| loss.code.local_code() == target::SOURCE_DIALECT_DISPLACED);
    losses.extend(loss::carried_source_losses(input.fidelity, &write_path));
    losses.extend(body_losses);
    if identity.is_some() {
        let marked = input
            .ir
            .design
            .features
            .iter()
            .filter(|feature| feature.unstated.is_some())
            .map(|feature| feature.id.as_str());
        losses.extend(if matches!(write_path, WritePath::Synthesized { .. }) {
            ListedExportLoss::EvaluationMissing.note(
                E::NAME,
                "does not state all operands of these features",
                marked,
            )
        } else {
            ListedExportLoss::ValueUnwritable.note(
                E::NAME,
                "cannot state the unread operands of these features",
                marked,
            )
        });
        let process =
            input
                .ir
                .process
                .setups
                .iter()
                .filter_map(|setup| setup.unstated.is_some().then_some(setup.id.as_str()))
                .chain(
                    input
                        .ir
                        .process
                        .tools
                        .iter()
                        .filter_map(|tool| tool.unstated.is_some().then_some(tool.id.as_str())),
                )
                .chain(input.ir.process.operations.iter().filter_map(|operation| {
                    operation
                        .unstated
                        .is_some()
                        .then_some(operation.id.as_str())
                }))
                .chain(
                    input.ir.process.presets.iter().filter_map(|preset| {
                        preset.unstated.is_some().then_some(preset.id.as_str())
                    }),
                )
                .chain(input.ir.process.programs.iter().filter_map(|program| {
                    program.unstated.is_some().then_some(program.id.as_str())
                }));
        losses.extend(if matches!(write_path, WritePath::Synthesized { .. }) {
            ListedExportLoss::EvaluationMissing.note(
                E::NAME,
                "does not state all operands of these process records",
                process,
            )
        } else {
            ListedExportLoss::ValueUnwritable.note(
                E::NAME,
                "cannot state the unread operands of these process records",
                process,
            )
        });
        let design = &input.ir.design;
        let model = &input.ir.model;
        let incomplete = design
            .scopes
            .iter()
            .filter(|scope| scope.unstated.is_some())
            .map(|scope| scope.definition.as_str())
            .chain(
                design
                    .containers
                    .iter()
                    .filter(|container| matches!(container, Container::Unstated { .. }))
                    .map(|container| container.id().as_str()),
            )
            .chain(
                model
                    .product_definitions
                    .iter()
                    .filter(|definition| definition.unstated.is_some())
                    .map(|definition| definition.id.as_str()),
            )
            .chain(
                design
                    .configurations
                    .iter()
                    .filter(|configuration| configuration.unstated.is_some())
                    .map(|configuration| configuration.id.as_str()),
            )
            .chain(
                design
                    .arrangements
                    .iter()
                    .filter(|arrangement| arrangement.unstated.is_some())
                    .map(|arrangement| arrangement.id.as_str()),
            )
            .collect::<std::collections::BTreeSet<_>>();
        losses.extend(ListedExportLoss::ValueUnwritable.note(
            E::NAME,
            "cannot state that the document omits members of these records",
            incomplete,
        ));
    }
    if E::NAME != CadirEncoder::NAME {
        losses.extend(unhomed_members::<E>(input.ir));
    }
    if E::EDIT_SUPPORT == EditSupport::EvaluatedOnly {
        losses.extend(stale_current_geometry(input.ir, E::NAME));
    }
    losses.extend(coverage.omission_losses(input.ir, E::FORMAT.as_str()));
    losses.extend(native.omission_losses(input.ir, E::NAME));
    losses.extend(placed_definition_loss(
        input.ir,
        &coverage,
        E::FORMAT.as_str(),
    ));
    let same_format = input.is_same_format_source(E::FORMAT);
    if same_format && matches!(write_path, WritePath::Synthesized { .. }) {
        losses.extend(loss::dropped_source_loss(input.fidelity));
    }
    let recorded = input.ir.scope().depth();
    if recorded < E::DEMAND.depth() {
        notes.push(format!(
            "the document records {recorded} depth; the {} writer plans from {}, so it wrote \
                 what the document holds",
            E::FORMAT,
            E::DEMAND.depth()
        ));
    }
    let mut unread = Vec::new();
    for omitted in input.ir.omitted().iter() {
        match omitted {
            Omitted::Product(product) if !E::DEMAND.wants(*product) => {
                losses.push(loss::ExportLossCode::ProductOmitted.note(format!(
                    "the {} write does not represent `{product}`, which the decode skipped",
                    E::FORMAT
                )));
            }
            _ => unread.push(omitted.name()),
        }
    }
    if !unread.is_empty() {
        notes.push(format!(
            "the document omits {}; the {} writer plans from what it holds",
            unread.join(", "),
            E::FORMAT
        ));
    }
    let synthesis_cause = match &write_path {
        WritePath::Synthesized { consumption } if E::REUSES_SOURCE && same_format => {
            Some(synthesis_cause.unwrap_or_else(|| {
                let degraded =
                    matches!(consumption, Consumption::Degraded { .. }) && input.fidelity.is_some();
                if displaced && !degraded {
                    SynthesisCause::PatchDeclined {
                        reason: "the write target displaces the source dialect".to_owned(),
                    }
                } else {
                    consumption.patch_declined(input.fidelity)
                }
            }))
        }
        WritePath::Synthesized { .. } | WritePath::Patched { .. } | WritePath::VerbatimReplay => {
            None
        }
    };
    let write_path = match write_path {
        WritePath::Synthesized {
            consumption: Consumption::Degraded { .. },
        } if synthesis_cause.is_some() => WritePath::Synthesized {
            consumption: Consumption::Degraded {
                reason: "the writer wrote the file from the document, not from its source"
                    .to_owned(),
            },
        },
        write_path => write_path,
    };
    let write_path = write_path.into_report(input.fidelity.is_some());
    let mut report = ExportReport::new(identity, census, write_path, losses, notes);
    report.synthesis_cause = synthesis_cause;
    report.lowering = lowering;
    (report, coverage, payload, companions, plan_annotations)
}

fn unwritten_factories(format: &str, ir: &CadIr) -> Option<LossNote> {
    let generated = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.generated_from.is_some())
        .map(|definition| definition.id.as_str());
    ListedExportLoss::ValueUnwritable.note(
        format,
        "cannot store the factory a table-driven member came from for these product definitions",
        generated,
    )
}

fn unhomed_members<E: EncoderBackend>(ir: &CadIr) -> Vec<LossNote> {
    let format = E::NAME;
    let applied: std::collections::BTreeSet<_> = ir
        .model
        .occurrences
        .iter()
        .filter(|_| E::APPLIES_DEACTIVATION)
        .map(|occurrence| &occurrence.prototype)
        .collect();
    let mut representations = Vec::new();
    let mut deactivations = Vec::new();
    for definition in &ir.model.product_definitions {
        if definition
            .representations
            .as_ref()
            .is_some_and(|stated| !stated.is_empty())
            || matches!(
                definition.default_representation,
                Some(RepresentationRef::Named(_))
            )
        {
            representations.push(definition.id.as_str());
        }
        if definition.active == Some(false) && !applied.contains(&definition.id) {
            deactivations.push(definition.id.as_str());
        }
    }
    let driven = ir
        .design
        .features
        .iter()
        .filter(|feature| feature.driven_by.is_some())
        .map(|feature| feature.id.as_str());
    let mut named = Vec::new();
    visit_occurrence_representations(ir, |id, _, _| {
        named.push(id);
    });
    [
        ListedExportLoss::ValueUnwritable.note(
            format,
            "cannot store the representations of these product definitions",
            representations,
        ),
        unwritten_factories(format, ir),
        ListedExportLoss::ValueUnwritable.note(
            format,
            "cannot store the deactivation of these product definitions",
            deactivations,
        ),
        ListedExportLoss::ValueUnwritable.note(
            format,
            "cannot store the driving feature of these features",
            driven,
        ),
        ListedExportLoss::ValueUnwritable.note(
            format,
            "cannot store which representation of their prototype these occurrences show",
            named,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Visits every occurrence representation override across model occurrences,
/// their nested overrides, and configuration/arrangement occurrence overrides.
fn visit_occurrence_representations<'a>(
    ir: &'a CadIr,
    mut visit: impl FnMut(
        &'a str,
        Option<&'a crate::design::selection::OccurrencePath>,
        &'a crate::design::nested_override::RepresentationRef,
    ),
) {
    for occurrence in &ir.model.occurrences {
        occurrence.visit_representations(|path, shown| visit(occurrence.id.as_str(), path, shown));
    }
    for overrides in ir
        .design
        .configurations
        .iter()
        .map(|configuration| &configuration.overrides)
        .chain(
            ir.design
                .arrangements
                .iter()
                .map(|arrangement| &arrangement.overrides),
        )
    {
        for (id, value) in &overrides.occurrences {
            value.visit_representations(|path, shown| visit(id.as_str(), path, shown));
        }
    }
}

#[derive(Debug, Default)]
enum PlanAnnotations {
    #[default]
    None,
    Unchanged,
    Owned(crate::annotations::Annotations),
}

impl PlanAnnotations {
    fn into_parts(self) -> (Option<crate::annotations::Annotations>, bool) {
        match self {
            Self::None => (None, false),
            Self::Unchanged => (None, true),
            Self::Owned(annotations) => (Some(annotations), false),
        }
    }
}

type PlannedOutputBody = (
    ExportReport,
    ArenaCoverage,
    Payload,
    Vec<Companion>,
    PlanAnnotations,
);

/// Adds the files that the last of `outputs` names. They count no record.
fn add_companions(
    outputs: &mut Vec<PlannedOutput>,
    payloads: &mut Vec<(Payload, EntityCensus)>,
    companions: Vec<Companion>,
) {
    let definition = outputs.last().and_then(|output| output.definition.clone());
    for Companion { name, bytes } in companions {
        outputs.push(PlannedOutput {
            definition: definition.clone(),
            name: Some(name),
            ..PlannedOutput::new(true)
        });
        payloads.push((
            Payload::Held(bytes),
            EntityCensus::new(CensusBasis::IrArenas),
        ));
    }
}

/// Plans each of `outputs` from the part of `input`'s document that it holds
/// ([`encode_set::output_document`]), in the encode's session `ctx`, and
/// merges their reports into the first written output's, the root's where
/// it is written: the coverage is that output's, and the losses and notes
/// are every output's, with a note per written output that names it and
/// the target it is written as. Only the root output reads the decode's
/// sidecar.
///
/// An output whose plan fails is not written, and the report charges
/// `export:output.unwritten` naming its definition, while another output is
/// written. The report charges `export:record.unheld` for each other record
/// that no written output holds, or that a written output holds without a
/// record of another output it names ([`encode_set::Holdings`]), and each
/// `target.*` loss names the output it charges. If any output reports
/// lowering, the notes identify each written output's rows or state that
/// it reported none. The encode refuses where no
/// output can be written, with the first output's refusal, and where the
/// session runs out (§3.4, Refusals).
/// Returns the outputs written with the payload and census of each, and the
/// root output's annotations.
fn plan_encode_set<E: EncoderBackend>(
    encoder: &E,
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    outputs: Vec<PlannedOutput>,
) -> Result<PlannedSet, EncodeError> {
    let names: OutputNames = outputs
        .iter()
        .filter_map(|output| Some((output.definition.clone()?, output.name.clone()?)))
        .collect();
    let root = outputs.first().and_then(|output| output.definition.clone());
    let output_names: Vec<String> = outputs
        .iter()
        .map(|output| match (&output.name, &output.definition) {
            (Some(name), _) => name.as_str().to_owned(),
            (None, Some(definition)) => definition.as_str().to_owned(),
            (None, None) => String::new(),
        })
        .collect();
    let mut holdings = encode_set::Holdings::default();
    let mut planned: Option<(ExportReport, ArenaCoverage)> = None;
    let mut written = Vec::with_capacity(outputs.len());
    let mut payloads = Vec::with_capacity(outputs.len());
    let mut unwritten = Vec::new();
    let mut root_annotations = PlanAnnotations::None;
    let mut unreported = Vec::new();
    let mut outside = None;
    for (position, output) in outputs.into_iter().enumerate() {
        let definition = output.definition.as_ref();
        let planned_output = encode_set::output_document(
            ctx,
            input.ir,
            definition,
            root.as_ref(),
            &names,
            &mut outside,
        )
        .map_err(EncodeError::from_backend)
        .and_then(|(document, released)| {
            let fidelity = if definition == root.as_ref() {
                input.fidelity
            } else {
                None
            };
            let planned = plan_output(
                encoder,
                ctx,
                EncodeInput {
                    fidelity,
                    ..input.derived(&document)
                },
            )?;
            holdings.add(position, &document, released);
            Ok(planned)
        });
        let (mut report, coverage, payload, companions, annotations) = match planned_output {
            Ok(planned_output) => planned_output,
            Err(EncodeError::ResourceLimit(limit)) => {
                return Err(EncodeError::ResourceLimit(limit))
            }
            Err(error) => {
                unwritten.push((output, error));
                continue;
            }
        };
        name_target_losses::<E>(&mut report, &output_names[position]);
        let census = report.census.clone();
        let name = &output_names[position];
        if let Some(rows) = report.lowering() {
            let previous = planned.as_ref().and_then(|(report, _)| report.lowering());
            let features = previous.map_or(0, |rows| rows.features.len());
            let boundaries = previous.map_or(0, |rows| rows.freeze_boundaries.len());
            report.notes.push(format!(
                "the output {name:?} reports lowering features[{features}..{}] and \
                 freeze_boundaries[{boundaries}..{}] (zero-based, end excluded)",
                features + rows.features.len(),
                boundaries + rows.freeze_boundaries.len(),
            ));
        } else {
            unreported.push(name);
        }
        match &mut planned {
            None => {
                let mut report = report;
                report.notes.insert(0, output_note(&output, &report));
                planned = Some((report, coverage));
            }
            Some((merged, _)) => merge_output(merged, &output, report)?,
        }
        if output.definition == root {
            root_annotations = annotations;
        }
        written.push(output);
        payloads.push((payload, census));
        add_companions(&mut written, &mut payloads, companions);
    }
    let Some((mut report, coverage)) = planned else {
        return Err(unwritten.into_iter().next().map_or_else(
            || EncodeError::failed(CodecError::malformed("an encode set holds no output")),
            |(_, error)| error,
        ));
    };
    if report.lowering.is_some() {
        for name in unreported {
            report.notes.push(format!(
                "the output {name:?} reports no lowering; the merged lowering covers only \
                 the outputs that report one"
            ));
        }
    }
    report.losses.extend(unwritten_factories(E::NAME, input.ir));
    let mut named = std::collections::BTreeSet::new();
    for (output, error) in &unwritten {
        let definition = output
            .definition
            .as_ref()
            .map_or("", ProductDefinitionId::as_str);
        named.insert(definition);
        report.losses.push(loss::output_unwritten(
            E::FORMAT.as_str(),
            definition,
            &error.to_string(),
        ));
    }
    report
        .losses
        .extend(holdings.losses(E::FORMAT.as_str(), input.ir, &output_names, &named));
    Ok((report, coverage, written, payloads, root_annotations))
}

type PlannedSet = (
    ExportReport,
    ArenaCoverage,
    Vec<PlannedOutput>,
    Vec<(Payload, EntityCensus)>,
    PlanAnnotations,
);

/// Names `output`, an output of an encode set, in each `target.*` loss of
/// its `report`, so that each states the file it charges (§3.4).
fn name_target_losses<E: EncoderBackend>(report: &mut ExportReport, output: &str) {
    for loss in &mut report.losses {
        let code = loss.code.local_code();
        if loss.code.namespace() == E::FORMAT.as_str()
            && (code == target::SOURCE_DIALECT_DISPLACED || code == target::REQUEST_DISPLACED)
        {
            loss.message = format!("in the output {output:?}, {}", loss.message);
        }
    }
}

fn output_note(output: &PlannedOutput, report: &ExportReport) -> String {
    let name = output.name.as_ref().map_or("", NonBlankString::as_str);
    let definition = output
        .definition
        .as_ref()
        .map_or("", ProductDefinitionId::as_str);
    let target = report
        .target()
        .map_or_else(String::new, |target| format!(", written as {target}"));
    format!(
        "the output {name:?} holds definition {definition}{target}; its write path is {}",
        report.write_path()
    )
}

fn merge_output(
    merged: &mut ExportReport,
    output: &PlannedOutput,
    report: ExportReport,
) -> Result<(), EncodeError> {
    let name = output.name.as_ref().map_or("", NonBlankString::as_str);
    merged.notes.push(output_note(output, &report));
    if let Some(cause) = report.synthesis_cause() {
        merged
            .notes
            .push(format!("the output {name:?} was synthesized: {cause}"));
    }
    if merged.census.basis == report.census.basis {
        for (key, count) in report.census.counts {
            let total = merged.census.counts.entry(key).or_default();
            *total = total.checked_add(count).ok_or_else(|| {
                EncodeError::failed(CodecError::malformed(
                    "the census of the encode set overflows",
                ))
            })?;
        }
    } else {
        merged.notes.push(format!(
            "the output {name:?} counts its records on another basis than the root output's, \
             and the census counts the root output's alone"
        ));
    }
    merged.losses.extend(report.losses);
    merged.notes.extend(report.notes);
    if let Some(rows) = report.lowering {
        if let Some(kept) = &mut merged.lowering {
            kept.features.extend(rows.features);
            kept.freeze_boundaries.extend(rows.freeze_boundaries);
        } else {
            merged.lowering = Some(rows);
        }
    }
    Ok(())
}

/// The end vertices of `edge`, for a writer that does not encode an edge with
/// no vertex. `writer` names the writer in the refusal.
pub fn required_edge_ends<'a>(writer: &str, edge: &'a Edge) -> Result<&'a EdgeEnds, CodecError> {
    edge.ends.as_ref().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "{writer} writer does not encode edge {} with no vertex",
            edge.id
        ))
    })
}

/// `export:evaluation.stale` naming each current state of `ir` whose status
/// is `Stale` or `Failed` and that holds bodies or poses, for a `format`
/// write that writes that geometry without a stale mark.
#[must_use]
pub fn stale_current_geometry(ir: &CadIr, format: &str) -> Option<LossNote> {
    use crate::design::evaluation::EvaluationStatus;
    let states = ir.design.scopes.iter().flat_map(|scope| {
        scope.current.iter().filter_map(|state| {
            if state.status == EvaluationStatus::Current
                || (state.bodies.is_empty() && state.poses.is_empty())
            {
                return None;
            }
            Some(state.at.id().to_owned())
        })
    });
    ListedExportLoss::EvaluationStale.note(
        format,
        "writes the current geometry of these stale or failed states without a stale mark",
        states,
    )
}

/// `export:definition.placed` for a payload that carries bodies and no
/// product definition: it writes the contents of each definition that no
/// occurrence places at the top of the output, and names each such
/// definition that holds a body, an occurrence, or a mesh the payload
/// carries (§3.4, Encode sets).
fn placed_definition_loss(ir: &CadIr, coverage: &ArenaCoverage, format: &str) -> Option<LossNote> {
    use crate::schema::EntityKind;
    use crate::tessellation::Meshed;
    if coverage.carries(EntityKind::ProductDefinition) || !coverage.carries(EntityKind::Body) {
        return None;
    }
    let meshes = coverage.carries(EntityKind::Tessellation);
    let meshed = |id: &ProductDefinitionId| {
        meshes
            && ir.model.tessellations.iter().any(|tessellation| {
                matches!(
                    &tessellation.of,
                    Meshed::Display { definition } | Meshed::Definition { definition, .. }
                        if definition == id
                )
            })
    };
    ListedExportLoss::DefinitionPlaced.note(
        format,
        "holds no product definition and writes the contents of each definition that no \
         occurrence places at the top of the output",
        crate::queries::placed::unplaced_definitions(&ir.model)
            .filter(|definition| {
                definition.listed_bodies().next().is_some()
                    || !definition.occurrences.is_empty()
                    || meshed(&definition.id)
            })
            .map(|definition| definition.id.as_str().to_owned()),
    )
}

/// A refused write (§3.4, Refusals).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EncodeError {
    /// The requested target names no catalog entry, the catalog has no
    /// default, or the writer cannot deliver the target from this document.
    #[error("{0}")]
    UnsupportedTarget(Box<TargetRefusal>),
    /// An output the writer produces has no name of its own. Nothing is
    /// written.
    #[error("{}", .reason.message(.definition))]
    OutputUnnamed {
        /// The definition whose output has no name of its own.
        definition: ProductDefinitionId,
        /// What the output lacks.
        reason: UnnamedOutput,
    },
    /// A session ceiling of the caller's limits ran out.
    #[error(
        "resource limit on {:?}: {:?} (scope {:?}, limit {}, used {}, requested {})",
        .0.dimension, .0.reason, .0.scope, .0.limit, .0.used, .0.additional
    )]
    ResourceLimit(ResourceLimit),
    /// A write or seek on the destination failed.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// The caller's [`EncodeInput::strictness`] refused an entry of the
    /// completed export report. Nothing is written.
    #[error("{0}")]
    StrictRejected(StrictWriteRejection),
    /// The writer failed in a way no other variant names.
    #[error("{0}")]
    Failed(WriterFailure),
}

/// Why an output has no name of its own (§3.4, Encode sets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnnamedOutput {
    /// [`EncodeInput::outputs`] holds no name for it.
    NoName,
    /// [`EncodeInput::outputs`] gives it the name of an earlier output.
    RepeatedName,
    /// A plan with several outputs is given one destination
    /// ([`ExportPlan::write_to`]).
    OneDestination,
}

impl UnnamedOutput {
    fn message(self, definition: &ProductDefinitionId) -> String {
        match self {
            Self::NoName => format!("the encode names no output for definition {definition}"),
            Self::RepeatedName => {
                format!("the output of definition {definition} has the name of an earlier output")
            }
            Self::OneDestination => format!(
                "the plan has several outputs, and one destination cannot hold the output of \
                 definition {definition}"
            ),
        }
    }
}

/// The text of a writer's failure. The text is for people: no release keeps
/// its wording.
#[derive(Debug)]
pub struct WriterFailure(CodecError);

impl std::fmt::Display for WriterFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl EncodeError {
    const fn failed(error: CodecError) -> Self {
        Self::Failed(WriterFailure(error))
    }

    /// A planning failure. Planning writes into memory and touches no
    /// destination, so it meets no failure of the destination's I/O, which
    /// is [`Self::Io`] (§3.4). A backend that meets an I/O failure reading
    /// its retained source data passes it up as [`CodecError::Io`], and it
    /// is [`Self::Failed`]. A write gives up no part, so each of its
    /// resource refusals has [`LimitScope::Session`] (§2.5).
    fn from_backend(error: CodecError) -> Self {
        match error {
            CodecError::UnsupportedTarget(refusal) => Self::UnsupportedTarget(refusal),
            CodecError::ResourceLimit(limit) => {
                Self::ResourceLimit(limit.with_scope(LimitScope::Session))
            }
            error => Self::failed(error),
        }
    }
}

/// The caller's names of the outputs of one encode, keyed by the definition
/// each output holds (§3.4, Encode sets).
pub type OutputNames = BTreeMap<ProductDefinitionId, NonBlankString>;

/// How the caller names the outputs of one encode (§3.4, Encode sets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outputs<'a> {
    /// No name: the encode writes one output, the root definition's, which
    /// the destination of [`ExportPlan::write_to`] names. An encode that
    /// produces more outputs is refused with [`EncodeError::OutputUnnamed`].
    Root,
    /// The caller's name of every output, keyed by definition.
    Named(&'a OutputNames),
}

/// One output file of an [`ExportPlan`].
#[derive(Debug, Clone, PartialEq, Eq, cadmpeg_derive::New)]
pub struct PlannedOutput {
    /// The definition the output holds: the document's root definition, or
    /// `None` where the document states none.
    pub definition: Option<ProductDefinitionId>,
    /// The caller's name of the output; `None` where the destination of
    /// [`ExportPlan::write_to`] names it. A link that another output writes
    /// to this one names it.
    pub name: Option<NonBlankString>,
    /// Whether this is a file that the last output before it without this mark
    /// names ([`ExportBody::companions`]). Such an output holds no definition.
    pub companion: bool,
}

/// The definitions whose outputs a writer produces (§3.4, Encode sets): the
/// root definition, `None` where the document states no `File` definition,
/// then, for a format that stores one definition per file, every other
/// `File` definition in arena order, with or without a `source` (§8.1).
///
/// The root is the `File` definition that no occurrence places, as the
/// placed instance tree starts there, and that has no `source`, as the
/// root definition has none (§8.1); where no definition meets both, the
/// first in that order of preference, then in arena order.
fn output_definitions(ir: &CadIr, per_file: bool) -> Vec<Option<&ProductDefinition>> {
    let model = &ir.model;
    let placed = crate::queries::placed::placed_definitions(model);
    let files = || {
        model
            .product_definitions
            .iter()
            .filter(|definition| matches!(definition.storage, Storage::File { .. }))
    };
    let root =
        files().min_by_key(|definition| (placed.contains(&definition.id), !definition.is_root()));
    let root_id = root.map(|root| &root.id);
    std::iter::once(root)
        .chain(
            files()
                .filter(|definition| per_file && Some(&definition.id) != root_id)
                .map(Some),
        )
        .collect()
}

fn planned_outputs(
    ir: &CadIr,
    names: Outputs<'_>,
    per_file: bool,
) -> Result<Vec<PlannedOutput>, EncodeError> {
    let mut taken = std::collections::BTreeSet::new();
    output_definitions(ir, per_file)
        .into_iter()
        .enumerate()
        .map(|(position, definition)| {
            let definition = definition.map(|definition| definition.id.clone());
            let name = match (names, &definition) {
                (Outputs::Root, _) if position == 0 => None,
                (_, None) => None,
                (Outputs::Root, Some(definition)) => {
                    return Err(EncodeError::OutputUnnamed {
                        definition: definition.clone(),
                        reason: UnnamedOutput::NoName,
                    })
                }
                (Outputs::Named(names), Some(definition)) => {
                    let unnamed = |reason| EncodeError::OutputUnnamed {
                        definition: definition.clone(),
                        reason,
                    };
                    let name = names
                        .get(definition)
                        .ok_or_else(|| unnamed(UnnamedOutput::NoName))?;
                    if !taken.insert(name) {
                        return Err(unnamed(UnnamedOutput::RepeatedName));
                    }
                    Some(name.clone())
                }
            };
            Ok(PlannedOutput {
                definition,
                name,
                ..PlannedOutput::new(false)
            })
        })
        .collect()
}

static PERMISSIVE: Strictness = Strictness::new(false);

/// Borrowed inputs used to plan an export. Build one with
/// [`EncodeInput::new`] and its `with_` methods.
///
/// Use neutral records for cross-format synthesis. A backend can read its
/// own preserved records for same-format replay, patching, or regeneration.
/// Treat foreign native data as opaque and ignore foreign `source_settings`
/// without charging a loss (§3.4).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct EncodeInput<'a> {
    ir: &'a CadIr,
    fidelity: Option<&'a SourceFidelity>,
    /// The target the caller asks for. The default names no target.
    pub target: TargetRequest<'a>,
    /// The caller's names of the outputs (§3.4, Encode sets).
    pub outputs: Outputs<'a>,
    /// The file name of the root output without its extension, from which a
    /// writer names the folder of further files ([`ExportBody::companions`]).
    /// Without it, two models in one folder can name the same files.
    pub stem: Option<&'a str>,
    /// The session ceilings of the write: a writer refuses with
    /// [`EncodeError::ResourceLimit`] only where one of them runs out.
    pub limits: ResourceLimits,
    /// The source of the files that external assets of the document name,
    /// for an encoder that writes their content into its output.
    pub assets: Option<&'a dyn Companions>,
    /// Scene settings for an encoder of a scene format.
    pub scene: SceneOptions,
    /// The form a writer to a target that holds no feature without its state
    /// gives the features whose states the document lacks (§3.4, Features
    /// without their state). Every other writer ignores it.
    pub missing_states: MissingStateForm,
    /// The report entries on which the caller refuses the write (§3.4,
    /// Refusals). The default refuses none. A code that only the errors of a
    /// checked document give the report refuses nothing for a plain one
    /// ([`Self::checked`]).
    pub strictness: &'a Strictness,
    validation: Option<&'a ValidationReport>,
    /// The caller's storage for the payload: a writer that uses a spool
    /// ([`Encoder::uses_spool`]) writes the payload there and not into
    /// memory. Every other writer, and an encode set, ignores it.
    pub spool: Option<&'a dyn Spool>,
    /// The caller states that [`Self::ir`] is the document that its decode
    /// returned with [`Self::fidelity`], unchanged. [`Self::edited`] is then
    /// false without computing the document's digest.
    pub unedited: bool,
    borrowed_annotations: bool,
    bounds_clean: bool,
}

/// A document and the report of the check that ran on it, in one value.
///
/// The composed check of `cadmpeg-registry` makes the one that an application
/// exports.
pub trait CheckedDocument {
    /// The document the check ran on.
    fn input(&self) -> EncodeInput<'_>;

    /// What the check found in the document of [`Self::input`].
    fn report(&self) -> &ValidationReport;
}

/// The form a writer gives features whose states the target needs and the
/// document lacks, for a target that holds no feature without its state
/// (§3.4, Features without their state).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MissingStateForm {
    /// The current geometry is written exactly.
    #[default]
    GeometryTrue,
    /// The stated run is written with its states, and the later features
    /// follow the timeline marker rolled back.
    HistoryTrue,
}

impl<'a> EncodeInput<'a> {
    /// Borrows a document and its decode-time fidelity for one export.
    #[must_use]
    pub const fn new(ir: &'a CadIr, fidelity: Option<&'a SourceFidelity>) -> Self {
        Self {
            ir,
            fidelity,
            target: TargetRequest::Unnamed,
            outputs: Outputs::Root,
            stem: None,
            limits: ResourceLimits::desktop(),
            assets: None,
            scene: SceneOptions::DEFAULT,
            missing_states: MissingStateForm::GeometryTrue,
            strictness: &PERMISSIVE,
            validation: None,
            spool: None,
            unedited: false,
            borrowed_annotations: false,
            bounds_clean: false,
        }
    }

    /// Borrows a document that a check ran on, for one export. The sealed
    /// wrapper charges `export:record.invalid` for each Error of the check
    /// that the output carries (§3.4, Refusals).
    ///
    /// The document cannot change afterwards:
    ///
    /// ```compile_fail,E0616
    /// use cadmpeg_ir::codec::write::{CheckedDocument, EncodeInput};
    /// fn replaced<'a>(checked: &'a dyn CheckedDocument, other: &'a cadmpeg_ir::CadIr) {
    ///     let mut input = EncodeInput::checked(checked);
    ///     input.ir = other;
    /// }
    /// ```
    #[must_use]
    pub fn checked(document: &'a dyn CheckedDocument) -> Self {
        Self {
            validation: Some(document.report()),
            ..document.input()
        }
    }

    /// The input with the document `ir`, made from [`Self::ir`], in its
    /// place. It keeps the settings of the export and the fidelity. It keeps
    /// nothing that a decode, a caller or a check stated of the first document,
    /// nor the storage of the first document's payload.
    #[must_use]
    pub fn derived<'b>(self, ir: &'b CadIr) -> EncodeInput<'b>
    where
        'a: 'b,
    {
        EncodeInput {
            ir,
            validation: None,
            spool: None,
            unedited: false,
            bounds_clean: false,
            ..self
        }
    }

    /// The neutral document to export.
    #[must_use]
    pub const fn ir(&self) -> &'a CadIr {
        self.ir
    }

    /// The decode-time fidelity state, when available.
    #[must_use]
    pub const fn fidelity(&self) -> Option<&'a SourceFidelity> {
        self.fidelity
    }

    /// Whether the document's source states `format`.
    #[must_use]
    pub fn is_same_format_source(&self, format: FormatId) -> bool {
        self.ir
            .source
            .as_ref()
            .is_some_and(|source| source.format() == format.as_str())
    }

    /// Selects the target of the export.
    #[must_use]
    pub const fn with_target(mut self, target: TargetRequest<'a>) -> Self {
        self.target = target;
        self
    }

    /// Names the outputs of the export.
    #[must_use]
    pub const fn with_outputs(mut self, outputs: Outputs<'a>) -> Self {
        self.outputs = outputs;
        self
    }

    /// Names the files beside the root output after `stem`.
    #[must_use]
    pub const fn with_stem(mut self, stem: &'a str) -> Self {
        self.stem = Some(stem);
        self
    }

    /// Selects the session ceilings of the export.
    #[must_use]
    pub const fn with_limits(mut self, limits: ResourceLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Attaches the source of the files that external assets name.
    #[must_use]
    pub const fn with_assets(mut self, assets: &'a dyn Companions) -> Self {
        self.assets = Some(assets);
        self
    }

    /// Selects the scene settings of the export.
    #[must_use]
    pub const fn with_scene(mut self, scene: SceneOptions) -> Self {
        self.scene = scene;
        self
    }

    /// Selects the form of features whose states the target needs and the
    /// document lacks.
    #[must_use]
    pub const fn with_missing_states(mut self, form: MissingStateForm) -> Self {
        self.missing_states = form;
        self
    }

    /// Selects the report entries on which the caller refuses the write.
    #[must_use]
    pub const fn with_strictness(mut self, strictness: &'a Strictness) -> Self {
        self.strictness = strictness;
        self
    }

    /// Attaches the caller's storage for the payload.
    #[must_use]
    pub const fn with_spool(mut self, spool: &'a dyn Spool) -> Self {
        self.spool = Some(spool);
        self
    }

    /// States that the document is the one its decode returned with the
    /// fidelity, unchanged ([`Self::unedited`]).
    #[must_use]
    pub const fn unedited(mut self) -> Self {
        self.unedited = true;
        self
    }

    /// Lets the planner omit cloning `fidelity.annotations` when the written
    /// document is [`Self::ir`] unchanged, setting
    /// [`ExportPlan::annotations_unchanged`] instead.
    #[must_use]
    pub const fn with_borrowed_annotations(mut self) -> Self {
        self.borrowed_annotations = true;
        self
    }

    /// Records that the decode already proved [`Self::ir`] within canonical
    /// bounds so a streaming CADIR write can skip a duplicate bounds walk.
    #[must_use]
    pub const fn with_bounds_clean(mut self, clean: bool) -> Self {
        self.bounds_clean = clean;
        self
    }

    /// Whether the document differs from the one its decode returned
    /// (§3.1, Rule B): false where the caller states it unedited, true
    /// without fidelity, and otherwise [`SourceFidelity::edited`].
    ///
    /// # Errors
    ///
    /// A session ceiling of `ctx` ran out.
    pub fn edited(&self, ctx: &DecodeContext<'_>) -> Result<bool, CodecError> {
        if self.unedited {
            return Ok(false);
        }
        self.fidelity
            .map_or(Ok(true), |fidelity| fidelity.edited(ctx, self.ir))
    }
}

/// What a backend did with the source fidelity it was given.
///
/// Carried only by synthesized writes and patches that did not replay source
/// content. The wrapper maps it onto [`FidelityResolution`] and discards it
/// when the input carried no fidelity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Consumption {
    /// This backend does not consume source fidelity.
    NotConsumed,
    /// Fidelity was available but could not be consumed.
    Degraded {
        /// Explanation of the degradation.
        reason: String,
    },
}

impl Consumption {
    fn patch_declined(&self, fidelity: Option<&SourceFidelity>) -> SynthesisCause {
        let reason = match (self, fidelity) {
            (_, None) => "the encode holds no source fidelity".to_owned(),
            (Self::Degraded { reason }, Some(_)) => reason.clone(),
            (Self::NotConsumed, Some(_)) => {
                "the writer wrote the file from the document without its source".to_owned()
            }
        };
        SynthesisCause::PatchDeclined { reason }
    }
}

impl From<Consumption> for FidelityResolution {
    fn from(consumption: Consumption) -> Self {
        match consumption {
            Consumption::NotConsumed => Self::NotConsumed {},
            Consumption::Degraded { reason } => Self::Degraded { reason },
        }
    }
}

impl From<Consumption> for SynthesisFidelity {
    fn from(consumption: Consumption) -> Self {
        match consumption {
            Consumption::NotConsumed => Self::NotConsumed {},
            Consumption::Degraded { reason } => Self::Degraded { reason },
        }
    }
}

/// How a patched write handled the source fidelity supplied to it.
///
/// Some patchers edit retained sidecar bytes. Others patch native records
/// already stored in the IR and either do not consume the sidecar or report
/// why an eligible sidecar path was unavailable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchConsumption {
    /// Retained source content was consumed successfully.
    Replayed,
    /// The patch did not replay retained source content.
    Independent(Consumption),
}

/// Structurally valid backend write paths and their fidelity consumption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WritePath {
    /// The writer authored every output byte from neutral IR.
    Synthesized {
        /// How the synthesized write handled available source fidelity.
        consumption: Consumption,
    },
    /// The writer rewrote part of a container it did not author in full.
    Patched {
        /// How the patch handled available source fidelity.
        consumption: PatchConsumption,
    },
    /// Retained source bytes were copied unchanged.
    VerbatimReplay,
}

impl WritePath {
    fn into_report(self, fidelity_provided: bool) -> ReportWritePath {
        match self {
            Self::Synthesized { consumption } => ReportWritePath::Synthesized {
                fidelity: if fidelity_provided {
                    consumption.into()
                } else {
                    SynthesisFidelity::NotProvided {}
                },
            },
            Self::Patched {
                consumption: PatchConsumption::Replayed,
            } => ReportWritePath::Patched {
                fidelity: if fidelity_provided {
                    FidelityResolution::Replayed {}
                } else {
                    FidelityResolution::NotProvided {}
                },
            },
            Self::Patched {
                consumption: PatchConsumption::Independent(consumption),
            } => ReportWritePath::Patched {
                fidelity: if fidelity_provided {
                    consumption.into()
                } else {
                    FidelityResolution::NotProvided {}
                },
            },
            Self::VerbatimReplay => ReportWritePath::VerbatimReplay {
                fidelity: if fidelity_provided {
                    ReplayFidelity::Replayed {}
                } else {
                    ReplayFidelity::NotProvided {}
                },
            },
        }
    }
}

/// What a backend returns from `plan_resolved`.
///
/// Identity is not here: the wrapper stamps the resolved target, and the
/// fidelity resolution, onto the report it builds from this body.
#[derive(Debug)]
#[non_exhaustive]
pub struct ExportBody {
    /// The complete materialized payload, empty where the body holds a
    /// spooled one ([`Self::with_spooled`]).
    pub bytes: Vec<u8>,
    /// Entity counts and the semantic basis on which they were measured.
    pub census: EntityCensus,
    /// How the payload was produced.
    pub write_path: WritePath,
    /// Which arenas the payload carries. The wrapper charges a loss for
    /// every non-empty arena this coverage omits.
    pub coverage: ArenaCoverage,
    /// What the payload does with each native record. The wrapper charges
    /// `export:native.records-omitted` for every record this drops.
    pub native: NativeDispositions,
    /// Losses charged while planning.
    pub losses: Vec<LossNote>,
    /// Free-form notes.
    pub notes: Vec<String>,
    /// Per-feature lowering outcomes. The wrapper copies this onto the report.
    pub lowering: Option<LoweringReport>,
    /// Why a writer with a patch or replay path synthesized a file of a
    /// same-format source. The wrapper reports it only for such a writer and
    /// such a file. Where this is `None`, it states the source-dialect
    /// displacement it charges, or else the fidelity's reason.
    pub synthesis_cause: Option<SynthesisCause>,
    /// The catalog row the payload is, where the writer wrote another row
    /// than the resolution names; `None` for the resolved row.
    pub written_row: Option<target::WrittenRow>,
    /// The annotations of the written document: those of the input's
    /// fidelity without the keys of each record the payload does not hold
    /// (§3.2, §3.4). `None` where the input has no fidelity, and for a
    /// payload that carries no annotations.
    pub annotations: Option<crate::annotations::Annotations>,
    /// Further files that the payload names, such as its meshes.
    pub companions: Vec<Companion>,
    pub(crate) spooled: Option<SpooledPayload>,
    pub(crate) annotations_unchanged: bool,
}

impl ExportBody {
    /// A payload with the stated census, write path, coverage, and native dispositions.
    #[must_use]
    pub fn new(
        bytes: Vec<u8>,
        census: EntityCensus,
        write_path: WritePath,
        coverage: ArenaCoverage,
        native: NativeDispositions,
    ) -> Self {
        Self {
            bytes,
            census,
            write_path,
            coverage,
            native,
            losses: Vec::new(),
            notes: Vec::new(),
            lowering: None,
            synthesis_cause: None,
            written_row: None,
            annotations: None,
            companions: Vec::new(),
            spooled: None,
            annotations_unchanged: false,
        }
    }

    /// A synthesized payload counted on IR arenas that consumes no fidelity.
    #[must_use]
    pub fn synthesized(
        bytes: Vec<u8>,
        ir: &CadIr,
        coverage: ArenaCoverage,
        native: NativeDispositions,
    ) -> Self {
        Self::new(
            bytes,
            EntityCensus {
                counts: ir.census(),
                ..EntityCensus::new(CensusBasis::IrArenas)
            },
            WritePath::Synthesized {
                consumption: Consumption::NotConsumed,
            },
            coverage,
            native,
        )
    }

    /// Replaces `bytes` with a payload written to the caller's spool.
    #[must_use]
    pub fn with_spooled(mut self, payload: SpooledPayload) -> Self {
        self.bytes.clear();
        self.spooled = Some(payload);
        self
    }
}

/// A file that a payload names, and that is written beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Companion {
    /// The path from the folder of the payload, with `/` between its parts.
    pub name: NonBlankString,
    /// The content.
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
enum Payload {
    Held(Vec<u8>),
    Spooled(SpooledPayload),
}

impl Payload {
    fn write_to(self, writer: &mut dyn Write) -> std::io::Result<()> {
        match self {
            Self::Held(bytes) => writer.write_all(&bytes),
            Self::Spooled(payload) => payload.write_to(writer),
        }
    }

    fn into_bytes(self) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Held(bytes) => Ok(bytes),
            Self::Spooled(payload) => {
                let mut bytes = Vec::new();
                payload.write_to(&mut bytes)?;
                Ok(bytes)
            }
        }
    }
}

/// A fully reported export awaiting its destination write.
///
/// The plan owns the complete payload, in memory or in storage of the
/// caller's spool. Atomic file staging belongs to the artifact store;
/// [`Self::write_to`] also supports non-file sinks.
#[derive(Debug)]
pub struct ExportPlan {
    report: ExportReport,
    carried_errors: Vec<Finding>,
    payloads: Vec<Payload>,
    censuses: Vec<EntityCensus>,
    outputs: Vec<PlannedOutput>,
    annotations: Option<crate::annotations::Annotations>,
    annotations_unchanged: bool,
}

impl ExportPlan {
    /// Returns the complete plan-time export report.
    pub fn report(&self) -> &ExportReport {
        &self.report
    }

    /// The outputs the plan writes (§3.4, Encode sets).
    #[must_use]
    pub fn outputs(&self) -> &[PlannedOutput] {
        &self.outputs
    }

    /// The report and payload of a plan with one output that wrote it to the
    /// caller's spool ([`EncodeInput::spool`]).
    ///
    /// # Errors
    ///
    /// The plan itself, where it holds its payloads in memory.
    pub fn into_spooled(self) -> Result<(ExportReport, SpooledPayload), Box<Self>> {
        let payloads = match <[Payload; 1]>::try_from(self.payloads) {
            Ok([Payload::Spooled(payload)]) => return Ok((self.report, payload)),
            Ok([held]) => vec![held],
            Err(payloads) => payloads,
        };
        Err(Box::new(Self { payloads, ..self }))
    }

    /// The census of each output, in the order of [`Self::outputs`]. The
    /// report's census is the sum of the outputs' censuses that count on its
    /// basis.
    #[must_use]
    pub fn censuses(&self) -> &[EntityCensus] {
        &self.censuses
    }

    /// The annotations of the root output's written document
    /// ([`ExportBody::annotations`]).
    #[must_use]
    pub fn annotations(&self) -> Option<&crate::annotations::Annotations> {
        self.annotations.as_ref()
    }

    /// Moves the annotations of the root output's written document out of
    /// the plan ([`Self::annotations`]).
    pub fn take_annotations(&mut self) -> Option<crate::annotations::Annotations> {
        self.annotations.take()
    }

    /// Whether the planner omitted cloning `fidelity.annotations` because the
    /// written document matches the input IR unchanged. Callers that opted in
    /// via [`EncodeInput::with_borrowed_annotations`] should borrow the
    /// original fidelity annotations directly when writing a sidecar.
    #[must_use]
    pub fn annotations_unchanged(&self) -> bool {
        self.annotations_unchanged
    }

    /// The Errors of the document's check ([`EncodeInput::checked`]) that name
    /// something this payload may carry; the report charges
    /// `export:record.invalid` for each.
    ///
    /// Findings with no resolved entity are
    /// carried because they cannot be shown to be outside the output. A located
    /// finding is carried if any entity or related id location is carried. Model
    /// locations follow the plan's arena coverage. Native locations are carried
    /// by complete coverage, by the CADIR encoder, which writes every native
    /// namespace, or by their own format's encoder; any other backend reads
    /// no native namespace other than its own format's.
    #[must_use]
    pub fn carried_errors(&self) -> &[Finding] {
        &self.carried_errors
    }

    /// Writes the payload of a plan with one output and returns the
    /// unchanged plan-time report. A plan with more outputs writes nothing and
    /// refuses with [`EncodeError::OutputUnnamed`] for the definition of its
    /// second output, which the one destination cannot name, or with
    /// [`EncodeError::Failed`] where its further outputs are the files that
    /// the first names; write it with [`Self::write_each`].
    pub fn write_to(self, writer: &mut dyn Write) -> Result<ExportReport, EncodeError> {
        let Ok([payload]) = <[Payload; 1]>::try_from(self.payloads) else {
            return Err(self
                .outputs
                .iter()
                .skip(1)
                .filter(|output| !output.companion)
                .find_map(|output| output.definition.clone())
                .map_or_else(
                    || {
                        EncodeError::failed(CodecError::InvalidInput(format!(
                            "one destination cannot hold the {} files of the plan",
                            self.outputs.len()
                        )))
                    },
                    |definition| EncodeError::OutputUnnamed {
                        definition,
                        reason: UnnamedOutput::OneDestination,
                    },
                ));
        };
        payload.write_to(writer)?;
        Ok(self.report)
    }

    /// Gives `write` each output and its payload, in the order of
    /// [`Self::outputs`] but the companions of an output before it, and
    /// returns the unchanged plan-time report. The first failure stops the
    /// write, so that no output names a file that was not written.
    pub fn write_each(
        self,
        mut write: impl FnMut(&PlannedOutput, &[u8]) -> std::io::Result<()>,
    ) -> Result<ExportReport, EncodeError> {
        let mut write =
            |(output, payload): (&PlannedOutput, Payload)| write(output, &payload.into_bytes()?);
        let mut naming = None;
        for planned in self.outputs.iter().zip(self.payloads) {
            if planned.0.companion {
                write(planned)?;
            } else if let Some(before) = naming.replace(planned) {
                write(before)?;
            }
        }
        naming.map_or(Ok(()), write)?;
        Ok(self.report)
    }
}

/// A write refused by the caller's [`Strictness`]: the completed export
/// report and the index of the first loss it refuses (§3.4, Refusals).
/// Only the sealed [`Encoder::plan`] wrapper constructs it.
#[derive(Debug, Clone, PartialEq)]
pub struct StrictWriteRejection {
    report: Box<ExportReport>,
    entry: usize,
}

impl StrictWriteRejection {
    /// The completed export report of the refused write.
    #[must_use]
    pub fn report(&self) -> &ExportReport {
        &self.report
    }

    /// The loss that refused the write.
    #[must_use]
    pub fn loss(&self) -> &LossNote {
        &self.report.losses[self.entry]
    }

    /// The index of [`Self::loss`] in the report's losses.
    #[must_use]
    pub const fn entry(&self) -> usize {
        self.entry
    }
}

impl std::fmt::Display for StrictWriteRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let loss = self.loss();
        write!(
            f,
            "the caller's strictness refuses the write at {}: {}",
            crate::report::strictness::code_name(&loss.code),
            loss.message
        )
    }
}

impl std::error::Error for StrictWriteRejection {}

/// Encoder for canonical versioned CADIR JSON.
#[derive(Debug, Clone, Copy, Default)]
pub struct CadirEncoder;

enum StreamIr<'a> {
    Borrowed(&'a CadIr),
    Owned(Box<CadIr>),
}

/// A planned CADIR export that streams canonical JSON directly to its
/// destination without buffering the full payload in memory.
pub struct CadirStreamPlan<'a> {
    ir: StreamIr<'a>,
    plan: ExportPlan,
}

impl std::fmt::Debug for CadirStreamPlan<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CadirStreamPlan")
            .field("report", &self.plan.report)
            .finish_non_exhaustive()
    }
}

impl CadirStreamPlan<'_> {
    /// Returns the complete plan-time export report.
    #[must_use]
    pub fn report(&self) -> &ExportReport {
        &self.plan.report
    }

    /// Streams the canonical JSON payload followed by a trailing newline to
    /// `writer` and returns the plan-time report.
    pub fn write_to(self, writer: &mut dyn Write) -> Result<ExportReport, EncodeError> {
        let ir = match &self.ir {
            StreamIr::Borrowed(ir) => *ir,
            StreamIr::Owned(ir) => ir.as_ref(),
        };
        crate::document_digest::write_canonical_json_stream(ir, writer).map_err(
            |error| match error {
                crate::hash::finite_json::CanonicalJsonError::Serialize(error) if error.is_io() => {
                    EncodeError::Io(std::io::Error::from(error))
                }
                other => EncodeError::failed(CodecError::Malformed(other.to_string())),
            },
        )?;
        writer.write_all(b"\n")?;
        Ok(self.plan.report)
    }
}

impl CadirEncoder {
    /// Plans a CADIR export for direct streaming without holding the serialized
    /// payload bytes in memory or requiring a spool file.
    ///
    /// Every bound, canonicality, validation, and strictness check completes
    /// before this returns `Ok`, preserving refusal-before-first-byte behavior.
    pub fn plan_stream<'a>(
        &self,
        input: EncodeInput<'a>,
    ) -> Result<CadirStreamPlan<'a>, EncodeError> {
        Self::plan_as(input, CadirDelivery::Stream).map(|(plan, ir)| CadirStreamPlan { ir, plan })
    }

    /// Plans a CADIR export that writes `rendering` where the document is the
    /// one its decode returned, unchanged, and renders the document again
    /// where it is any other.
    pub fn plan_rendered(
        &self,
        input: EncodeInput<'_>,
        rendering: Rendering,
    ) -> Result<ExportPlan, EncodeError> {
        Self::plan_as(input, CadirDelivery::Payload(Some(rendering))).map(|(plan, _)| plan)
    }

    fn plan_as<'a>(
        input: EncodeInput<'a>,
        delivery: CadirDelivery,
    ) -> Result<(ExportPlan, StreamIr<'a>), EncodeError> {
        run_export_plan::<Self, StreamIr<'a>>(input, true, |session, unchecked, outputs| {
            <Self as EncoderBackend>::TARGET
                .resolve(unchecked.ir, unchecked.target, Self::FORMAT)
                .map_err(EncodeError::from_backend)?;
            let (body, ir) =
                plan_cadir_core(session, unchecked, delivery).map_err(EncodeError::from_backend)?;
            let (report, coverage, payload, _, annotations) =
                finish_plan_output::<Self>(unchecked, &(), body);
            let census = report.census.clone();
            Ok((
                (
                    report,
                    coverage,
                    outputs,
                    vec![(payload, census)],
                    annotations,
                ),
                ir,
            ))
        })
    }
}

/// How a CADIR plan delivers its payload.
enum CadirDelivery {
    /// The caller streams it after the plan.
    Stream,
    /// The plan holds it, taken from the decode's rendering where one is given
    /// and is current.
    Payload(Option<Rendering>),
}

fn plan_cadir_core<'a>(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'a>,
    delivery: CadirDelivery,
) -> Result<(ExportBody, StreamIr<'a>), CodecError> {
    let (stream, rendering) = match delivery {
        CadirDelivery::Stream => (true, None),
        CadirDelivery::Payload(rendering) => (false, rendering),
    };
    let malformed = |error: crate::hash::finite_json::CanonicalJsonError| {
        CodecError::Malformed(error.to_string())
    };
    let mut owned = input
        .fidelity
        .filter(|fidelity| !fidelity.cadir_stubs.is_empty())
        .map(|fidelity| {
            let mut ir = input.ir.clone();
            ir.native.remove_ids(
                &crate::arenas::Arena::Native {
                    codec: "cadir".into(),
                    arena: "unknowns".into(),
                },
                &fidelity.cadir_stubs,
            );
            ir
        });
    let source_ir = owned.as_ref().unwrap_or(input.ir);
    let mut losses = match canonical::canonical_form(ctx, source_ir)? {
        Some((ir, losses)) => {
            owned = Some(ir);
            losses
        }
        None => Vec::new(),
    };
    if let Some(fidelity) = input.fidelity {
        if fidelity.has_cadir_read_losses() {
            let names = fidelity
                .cadir_dropped
                .iter()
                .chain(&fidelity.cadir_stubs)
                .cloned()
                .collect::<std::collections::BTreeSet<_>>();
            losses.push(loss::ExportLossCode::SourceDropped.note(format!(
                "the CADIR write omits records given up or released by the read: {}; parts: {}",
                names.into_iter().collect::<Vec<_>>().join(", "),
                fidelity
                    .cadir_parts
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            )));
        }
    }
    let mut native = NativeDispositions::written();
    let spool = if stream { None } else { input.spool };
    let decoded_digest = input
        .fidelity
        .filter(|_| input.unedited)
        .and_then(|fidelity| fidelity.content_digest.as_ref());
    let rendering = rendering
        .filter(|rendering| owned.is_none() && decoded_digest == Some(rendering.content_digest()));
    let (mut payload, measured) = if stream {
        let current = owned.as_ref().unwrap_or(input.ir);
        if owned.is_none() && input.bounds_clean {
            (None, crate::past_bounds::Measured::default())
        } else {
            match crate::document_digest::probe_bounds(
                current,
                crate::arena_records::probe::Floats::Refused,
            ) {
                Ok(measured) => (None, measured),
                Err(refusal) => {
                    let (ir, unwritable) =
                        without_unwritable_records(ctx, current, &refusal, &mut native)?;
                    losses.extend(unwritable);
                    let measured = crate::document_digest::probe_bounds(
                        &ir,
                        crate::arena_records::probe::Floats::Refused,
                    );
                    debug_assert!(
                        measured.is_ok(),
                        "a document without each record whose canonical JSON alone is refused \
                         writes: every value outside the records is a checked type"
                    );
                    let measured = measured.map_err(malformed)?;
                    owned = Some(ir);
                    (None, measured)
                }
            }
        }
    } else {
        match rendering {
            Some(rendering) => (
                Some(CadirPayload::Spooled(rendering)),
                crate::past_bounds::Measured::default(),
            ),
            None => {
                let current = owned.as_ref().unwrap_or(input.ir);
                match CadirPayload::measured(current, spool) {
                    Ok((payload, measured)) => (Some(payload), measured),
                    Err(refusal) => {
                        let (ir, unwritable) =
                            without_unwritable_records(ctx, current, &refusal, &mut native)?;
                        losses.extend(unwritable);
                        let measured = CadirPayload::measured(&ir, spool);
                        debug_assert!(
                            measured.is_ok(),
                            "a document without each record whose canonical JSON alone is refused \
                             writes: every value outside the records is a checked type"
                        );
                        let (payload, measured) = measured.map_err(malformed)?;
                        owned = Some(ir);
                        (Some(payload), measured)
                    }
                }
            }
        }
    };
    if !measured.records.is_empty() || !measured.outside.is_empty() {
        let current = owned.as_ref().unwrap_or(input.ir);
        let (ir, unwritable) = within_the_bounds(ctx, current, &measured, &mut native)?;
        losses.extend(unwritable);
        if !stream {
            payload = Some(CadirPayload::of_bytes(
                crate::hash::finite_json::to_canonical_json_string(&ir)
                    .map_err(malformed)?
                    .into_bytes(),
                spool,
            ));
        }
        owned = Some(ir);
    }
    if holds_records(input.ir) && !holds_records(owned.as_ref().unwrap_or(input.ir)) {
        losses.push(output_empty(
            "the written CADIR document holds no record: each record of the document is \
             dropped or needs one that is",
        ));
        let empty = without_records(owned.as_ref().unwrap_or(input.ir));
        if !stream {
            let written = crate::hash::finite_json::to_canonical_json_string(&empty);
            debug_assert!(
                written.is_ok(),
                "the CADIR empty file writes: it holds no record, and each document-level \
                 field it states is a checked type"
            );
            payload = Some(CadirPayload::of_bytes(
                written.map_err(malformed)?.into_bytes(),
                spool,
            ));
        }
        owned = Some(empty);
    }
    let ir = owned.as_ref().unwrap_or(input.ir);
    let (bytes, spooled) = match payload {
        Some(payload) => payload.finish(),
        None => (Vec::new(), None),
    };
    if !std::ptr::eq(input.ir, ir) {
        declare_absent_native_records(input.ir, ir, &mut native);
    }
    let mut body = ExportBody::synthesized(
        bytes,
        ir,
        ArenaCoverage::Declared(coverage::cadir_dispositions()),
        native,
    );
    body.spooled = spooled;
    body.losses = losses;
    if input.borrowed_annotations && std::ptr::eq(ir, input.ir) && input.fidelity.is_some() {
        body.annotations = None;
        body.annotations_unchanged = true;
    } else {
        body.annotations = input.fidelity.map(|fidelity| {
            let mut annotations = fidelity.annotations.clone();
            if !annotations.is_empty() && !std::ptr::eq(ir, input.ir) {
                annotations.remove(&crate::annotations::Removed::before(input.ir).after(ir));
            }
            annotations
        });
    }
    let stream_ir = match owned {
        Some(owned) => StreamIr::Owned(Box::new(owned)),
        None => StreamIr::Borrowed(input.ir),
    };
    Ok((body, stream_ir))
}

impl EncoderBackend for CadirEncoder {
    const FORMAT: FormatId = crate::format_id!("cadir");
    const NAME: &'static str = "CADIR";
    const DEMAND: DecodeDemand = DecodeDemand::everything();
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::VerifiedHistory;

    const HOLDS_PHYSICS: bool = true;
    const USES_SPOOL: bool = true;

    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        plan_cadir_core(ctx, input, CadirDelivery::Payload(None)).map(|(body, _)| body)
    }
}

enum CadirPayload {
    Held(Vec<u8>),
    Spooled(Rendering),
}

impl CadirPayload {
    /// The canonical JSON of `ir`, in `spool` where the caller gives one,
    /// with each record it holds past a bound of §2.5.
    fn measured(
        ir: &CadIr,
        spool: Option<&dyn Spool>,
    ) -> Result<(Self, crate::past_bounds::Measured), crate::hash::finite_json::CanonicalJsonError>
    {
        match spool {
            Some(spool) => crate::document_digest::spooled_canonical_json(ir, spool)
                .map(|(rendering, measured)| (Self::Spooled(rendering), measured)),
            None => crate::document_digest::measured_canonical_json(ir)
                .map(|(bytes, measured)| (Self::Held(bytes), measured)),
        }
    }

    fn of_bytes(bytes: Vec<u8>, spool: Option<&dyn Spool>) -> Self {
        match spool {
            Some(spool) => Self::Spooled(Rendering::of_canonical_json(bytes, spool)),
            None => Self::Held(bytes),
        }
    }

    fn finish(self) -> (Vec<u8>, Option<SpooledPayload>) {
        match self {
            Self::Held(mut bytes) => {
                bytes.push(b'\n');
                (bytes, None)
            }
            Self::Spooled(rendering) => (Vec::new(), Some(rendering.into_payload())),
        }
    }
}

/// A copy of `ir` without each record whose canonical JSON is refused and
/// without each record that needs one, as §3.3 drops a record (§3.4).
/// `native` declares each native record so dropped, which the wrapper
/// charges as `export:native.records-omitted`. Each refused record charges
/// `export:record.invalid`, naming it, the other records dropped with it,
/// and the records marked with it.
///
/// # Errors
///
/// A resource refusal for the walk of the carriers.
fn without_unwritable_records(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    refusal: &crate::hash::finite_json::CanonicalJsonError,
    native: &mut NativeDispositions,
) -> Result<(CadIr, Vec<LossNote>), CodecError> {
    let unwritable: std::collections::BTreeMap<_, _> =
        ir.arenas().unwritable().into_iter().collect();
    debug_assert!(
        !unwritable.is_empty(),
        "a document whose canonical JSON is refused holds a record whose canonical JSON alone \
         is refused: every value outside the records is a checked type ({refusal})"
    );
    debug_assert!(
        !unwritable.values().any(|refusal| matches!(
            refusal,
            crate::hash::finite_json::CanonicalJsonError::NonFinite { .. }
        )),
        "no record the CADIR wire writes holds a non-finite number: every float of a record \
         is a checked type"
    );
    let native_codec = native_record_codecs(ir);
    let mut ir = ir.clone();
    let seeds = unwritable.keys().cloned().collect();
    let removed =
        crate::give_up::release_records(ctx, &mut ir, seeds, crate::give_up::ReleaseMode::Drop)?;
    let losses = removed
        .into_iter()
        .filter_map(|(seed, released)| {
            let refusal = unwritable.get(&seed)?;
            let others = partition_dropped_records(
                released.dropped,
                &native_codec,
                native,
                &format!(
                    "that need record {}, whose canonical JSON is refused",
                    seed.id
                ),
            );
            Some(canonical::record_invalid_code(&seed.arena).note(format!(
                "the {} write drops record {} of arena {}, whose canonical JSON is refused \
                 ({refusal}), with each record that needs it; dropped=[{}], marked=[{}]",
                CadirEncoder::NAME,
                seed.id,
                seed.arena,
                canonical::listed(&others),
                canonical::listed(&released.marked)
            )))
        })
        .collect();
    Ok((ir, losses))
}

fn partition_dropped_records(
    dropped: impl IntoIterator<Item = String>,
    native_codec: &std::collections::HashMap<String, String>,
    native: &mut NativeDispositions,
    reason: &str,
) -> std::collections::BTreeSet<String> {
    let mut others = std::collections::BTreeSet::new();
    for id in dropped {
        if let Some(codec) = native_codec.get(&id) {
            native.drop_records(codec, reason, [id.as_str()]);
        } else {
            others.insert(id);
        }
    }
    others
}

fn declare_absent_native_records(source: &CadIr, written: &CadIr, native: &mut NativeDispositions) {
    const REASON: &str = "that the CADIR write drops with a record it does not write";
    let mut kept: Option<std::collections::HashSet<&str>> = None;
    for (codec, namespace) in &source.native.0 {
        for (arena, records) in namespace.arenas() {
            if arena.as_str() == native::UNKNOWNS_ARENA {
                continue;
            }
            let unchanged = written
                .native
                .0
                .get(codec)
                .and_then(|namespace| namespace.arenas().get(arena))
                .is_some_and(|written| {
                    written.len() == records.len()
                        && written
                            .iter()
                            .zip(records)
                            .all(|(written, record)| written.id() == record.id())
                });
            if unchanged {
                native.drop_records(codec.as_str(), REASON, std::iter::empty::<&str>());
                continue;
            }
            let kept = kept.get_or_insert_with(|| {
                written
                    .native
                    .0
                    .values()
                    .flat_map(|namespace| namespace.arenas().values().flatten())
                    .map(crate::NativeRecord::id)
                    .collect()
            });
            let absent: Vec<&str> = records
                .iter()
                .map(crate::NativeRecord::id)
                .filter(|id| {
                    !kept.contains(id)
                        && native.disposition(codec.as_str(), arena.as_str(), id)
                            != NativeDisposition::Dropped
                })
                .collect();
            native.drop_records(codec.as_str(), REASON, absent);
        }
    }
}

fn native_record_codecs(ir: &CadIr) -> std::collections::HashMap<String, String> {
    ir.native
        .0
        .iter()
        .flat_map(|(codec, namespace)| {
            namespace
                .arenas()
                .iter()
                .filter(|(arena, _)| arena.as_str() != native::UNKNOWNS_ARENA)
                .flat_map(|(_, records)| records)
                .map(move |record| (record.id().to_owned(), codec.as_str().to_owned()))
        })
        .collect()
}

/// A copy of `ir` within the bounds of §2.5 (§3.4). Each value outside every
/// record past a bound is written as an unstated value, each expression past
/// its bound is written in its partial form, and each record still past a
/// bound is dropped with each record that needs it, as §3.3 drops a record;
/// `native` declares each native record so dropped.
fn within_the_bounds(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    measured: &crate::past_bounds::Measured,
    native: &mut NativeDispositions,
) -> Result<(CadIr, Vec<LossNote>), CodecError> {
    let mut ir = ir.clone();
    let mut losses = Vec::new();
    for unstated in crate::give_up::outside::unstate_outside(&mut ir, &measured.outside)? {
        losses.extend(ListedExportLoss::ValueUnwritable.note(
            CadirEncoder::NAME,
            &format!("writes {}", unstated.what),
            [unstated.field],
        ));
    }
    let (restated, records) = restate_expressions_past_the_bound(&mut ir, &measured.records)?;
    losses.extend(restated);
    losses.extend(drop_records_past_the_bounds(
        ctx, &mut ir, &records, native,
    )?);
    Ok((ir, losses))
}

/// The CADIR empty file of `ir` (§3.4): no records, with the document-level
/// fields of `ir`, its `fragment` flag, scope, omissions, source metadata, tolerances
/// and up axis.
fn without_records(ir: &CadIr) -> CadIr {
    let mut empty = CadIr::empty();
    empty.fragment = ir.fragment;
    empty.source.clone_from(&ir.source);
    empty.tolerances = ir.tolerances;
    empty.up_axis = ir.up_axis;
    empty.set_scope(ir.scope());
    empty.omitted_mut().clone_from(ir.omitted());
    empty
}

fn holds_records(ir: &CadIr) -> bool {
    ir.entity_count() > 0 || holds_native_records(ir)
}

fn holds_native_records(ir: &CadIr) -> bool {
    ir.native.0.values().any(|namespace| {
        namespace
            .arenas()
            .values()
            .any(|records| !records.is_empty())
    })
}

/// States `Source` with no tokens each expression past its bound in the
/// records of `records` that pass that bound, the partial form §3.3 gives
/// an expression, so that each such record and each record that needs it
/// stays. Each restated record charges one `export:value.unwritable` that
/// names it. Returns those losses and the records of `ir` still past a
/// bound.
fn restate_expressions_past_the_bound(
    ir: &mut CadIr,
    records: &std::collections::BTreeMap<crate::past_bounds::Place, crate::bounds::Bound>,
) -> Result<
    (
        Vec<LossNote>,
        std::collections::BTreeMap<crate::past_bounds::Place, crate::bounds::Bound>,
    ),
    CodecError,
> {
    let restated = crate::give_up::restate_expression_records(ir, records);
    if restated.is_empty() {
        return Ok((Vec::new(), records.clone()));
    }
    let losses = restated
        .into_iter()
        .filter_map(|seed| {
            let reason = format!(
                "writes each expression of record {} of arena {} deeper than the {} levels of \
                 an expression as Source with no tokens",
                seed.id,
                seed.arena,
                crate::bounds::MAX_EXPRESSION_DEPTH
            );
            ListedExportLoss::ValueUnwritable.note(CadirEncoder::NAME, &reason, [seed.id])
        })
        .collect();
    let measured =
        crate::document_digest::probe_bounds(&*ir, crate::arena_records::probe::Floats::Refused)
            .map_err(|error| CodecError::Malformed(error.to_string()))?;
    Ok((losses, measured.records))
}

/// Drops from `ir` each record of `records`, which it holds past a bound of
/// §2.5, and each record that needs one, as §3.3 drops a record (§3.4).
/// `native` declares each native record so dropped, which the wrapper
/// charges as `export:native.records-omitted`. The other records of each
/// drop charge one `export:value.unwritable` that names them, the bound, and
/// the records marked with them. A record of a native `unknowns` arena,
/// which the wrapper never charges, counts as one of those other records.
fn drop_records_past_the_bounds(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    records: &std::collections::BTreeMap<crate::past_bounds::Place, crate::bounds::Bound>,
    native: &mut NativeDispositions,
) -> Result<Vec<LossNote>, CodecError> {
    let bounds = crate::give_up::seeds_past_bounds(ir, records);
    if bounds.is_empty() {
        return Ok(Vec::new());
    }
    let native_codec = native_record_codecs(ir);
    let removed = crate::give_up::release_records(
        ctx,
        ir,
        bounds.keys().cloned().collect(),
        crate::give_up::ReleaseMode::Unstate,
    )?;
    let mut losses = Vec::new();
    for (seed, released) in removed {
        let bound = bounds
            .get(&seed)
            .map_or_else(String::new, |bound| bound.describe());
        let marked = released
            .marked
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        let others = partition_dropped_records(
            released.dropped,
            &native_codec,
            native,
            &format!("that need record {}, which {bound}", seed.id),
        );
        let Some(codec) = native_codec.get(&seed.id) else {
            let stood_in = released.marked.contains(&seed.id);
            losses.extend(ListedExportLoss::ValueUnwritable.note(
                CadirEncoder::NAME,
                &format!(
                    "{} record {} of arena {}, which {bound}{}; marked=[{marked}]",
                    if stood_in {
                        "states only the stand-in of"
                    } else {
                        "drops"
                    },
                    seed.id,
                    seed.arena,
                    if stood_in {
                        ""
                    } else {
                        ", with each record that needs it"
                    },
                ),
                std::iter::once(seed.id).chain(others),
            ));
            continue;
        };
        native.drop_records(codec, &format!("which {bound}"), [seed.id.as_str()]);
        let (what, ids) = if others.is_empty() {
            ("marks", released.marked)
        } else {
            ("drops", others)
        };
        losses.extend(ListedExportLoss::ValueUnwritable.note(
            CadirEncoder::NAME,
            &format!(
                "{what} these records, which need a native record of arena {} that {bound}; \
                 marked=[{marked}]",
                seed.arena
            ),
            ids,
        ));
    }
    Ok(losses)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod test_support;
