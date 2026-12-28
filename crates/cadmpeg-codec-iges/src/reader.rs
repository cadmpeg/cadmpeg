// SPDX-License-Identifier: Apache-2.0
//! Physical graph to CADIR native preservation and loss reporting.

use crate::loss::IgesLossCode;
use crate::representation::Representation;
use crate::{card, directory, entities, global, graph, native, parameter};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
#[cfg(test)]
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::{
    decode::{TransferLedger, TransferOutcome, TransferRecord},
    loss::LossNote,
    Severity,
};
use cadmpeg_ir::unknown::part::at_offset::PartsAtOffset;
use cadmpeg_ir::unknown::part::{Cause, Part};
use cadmpeg_ir::ContainerSummary;
use cadmpeg_ir::{CadIr, RetainedSourceRecord, SourceFidelity, SourceMeta};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

fn source_meta_with_losses(
    global: &global::GlobalRecord,
    representation: Representation,
    primary: cadmpeg_core::dialect::DialectMatch,
) -> (SourceMeta, Vec<LossNote>) {
    let mut losses = Vec::new();
    let mut attributes = BTreeMap::from([(
        cadmpeg_core::nonblank_const!("representation"),
        representation.as_str().to_owned(),
    )]);
    let global::GlobalRecord::Resolved(global) = global else {
        return (
            SourceMeta::classified(
                cadmpeg_core::dialect::DialectLayers::of(primary),
                attributes,
            ),
            losses,
        );
    };
    attributes.insert(
        cadmpeg_core::nonblank_const!("parameter_delimiter"),
        char::from(global.parameter_delimiter).to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("record_delimiter"),
        char::from(global.record_delimiter).to_string(),
    );
    for (key, value) in [
        (
            cadmpeg_core::nonblank_literal!("native_units"),
            global.units_name(),
        ),
        (
            cadmpeg_core::nonblank_literal!("sender_product"),
            global.sender_product(),
        ),
        (
            cadmpeg_core::nonblank_literal!("native_file_name"),
            global.native_file_name(),
        ),
        (
            cadmpeg_core::nonblank_literal!("native_system_id"),
            global.native_system(),
        ),
        (
            cadmpeg_core::nonblank_literal!("preprocessor_version"),
            global.preprocessor_version(),
        ),
        (cadmpeg_core::nonblank_literal!("author"), global.author()),
        (
            cadmpeg_core::nonblank_literal!("organization"),
            global.organization(),
        ),
    ] {
        let Some(raw) = value else {
            continue;
        };
        if cadmpeg_core::text::insert_attribute_text(&mut attributes, key.clone(), raw) {
            losses.push(IgesLossCode::GlobalMetadataFieldUnusable.note(format!(
                "IGES Global attribute {key} contained control characters that were omitted."
            )));
        }
    }
    if let Some(flag) = global.units_flag() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("units_flag"),
            flag.to_string(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("drafting_standard"),
        global.drafting_standard().to_string(),
    );
    if let Some(scale) = global.model_scale() {
        attributes.insert(
            cadmpeg_core::nonblank_const!("model_scale"),
            scale.get().to_string(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("iges_version_flag"),
        global.declared_version_flag().to_string(),
    );
    (
        SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(primary),
            attributes,
        ),
        losses,
    )
}

fn push_occurrence_loss(
    losses: &mut Vec<LossNote>,
    code: IgesLossCode,
    message: fmt::Arguments<'_>,
    source_sequence: u32,
    directory: &[directory::DirectoryEntry],
) {
    let note = code.note(message.to_string());
    if let Some(entry) = directory
        .iter()
        .find(|entry| entry.sequence == source_sequence)
    {
        losses.push(note.with_provenance(entry.loss_provenance()));
    } else {
        losses.push(note);
    }
}

fn attributed_sequences<'a>(losses: impl IntoIterator<Item = &'a LossNote>) -> BTreeSet<u32> {
    fn rendered_sequence(rendered: &str) -> Option<u32> {
        if rendered.len() > 1 && rendered.starts_with('0')
            || !rendered.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        rendered.parse::<u32>().ok()
    }

    let sequences = losses
        .into_iter()
        .filter_map(|loss| loss.provenance.as_ref()?.tag.as_deref())
        .filter_map(|tag| {
            tag.strip_prefix("directory_entry:D")
                .and_then(rendered_sequence)
                .or_else(|| {
                    let (head, _) = tag.split_once(':')?;
                    rendered_sequence(head.strip_prefix('D')?)
                })
        });
    let mut attributed = BTreeSet::new();
    for sequence in sequences {
        attributed.insert(sequence);
    }
    attributed
}

fn projection_directory(
    directory: &[directory::DirectoryEntry],
    quarantined: &BTreeSet<u32>,
) -> Option<Vec<directory::DirectoryEntry>> {
    if quarantined.is_empty() {
        return None;
    }
    let mut projected = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| !quarantined.contains(&entry.sequence))
    {
        projected.push(entry.clone());
    }
    Some(projected)
}

fn quarantined_parameter_sequences(
    records: &[parameter::QuarantinedParameterRecord],
) -> BTreeSet<u32> {
    let mut sequences = BTreeSet::new();
    for record in records {
        sequences.insert(record.sequence);
    }
    sequences
}

fn source_fidelity(
    source_bytes: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<SourceFidelity, CodecError> {
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(source_bytes.len()),
        "iges_source_image",
    )?;
    let retained_source = source_bytes.to_vec();
    let id = crate::SOURCE_IMAGE_ID.to_owned();
    let id = cadmpeg_ir::ids::UnknownId::try_from(id)
        .map_err(|_| CodecError::Malformed("IGES source image id is invalid".into()))?;
    let owner = "iges".to_owned();

    let mut fidelity = SourceFidelity::new(Sha256Digest::digest(source_bytes));
    fidelity.insert_retained_record(id, RetainedSourceRecord::whole(owner, retained_source))?;
    Ok(fidelity)
}

fn append_generic_losses(
    losses: &mut Vec<LossNote>,
    directory: &[directory::DirectoryEntry],
    projection: &entities::geometry::Projection,
    attributed: &BTreeSet<u32>,
    global_table: global::GlobalTable,
) {
    for entry in directory.iter().filter(|entry| entry.entity_type != 0) {
        let admitted =
            crate::profile::envelope_a_admits(entry.entity_type, entry.form, global_table);
        if admitted
            && (projection.decoded.contains(&entry.sequence)
                || projection.consumed.contains(&entry.sequence)
                || attributed.contains(&entry.sequence))
        {
            continue;
        }

        let (code, message) = if admitted {
            (
                IgesLossCode::EntityRetainedUnprojected,
                format!(
                    "IGES entity type {} form {} retained without neutral projection",
                    entry.entity_type, entry.form
                ),
            )
        } else {
            (
                IgesLossCode::EntityOutsideEnvelope,
                format!("IGES entity type {} form {} is outside the Fixed ASCII mechanical/document envelope",
                entry.entity_type, entry.form),
            )
        };

        losses.push(code.note(message).with_provenance(entry.loss_provenance()));
    }
}

fn record_retained_transfer(
    ledger: &mut TransferLedger,
    source: String,
    target: String,
    note: &'static str,
) {
    ledger.record(
        source,
        TransferOutcome::Retained {
            target,
            note: Some(note.to_owned()),
        },
    );
}

fn unresolved_transfer_target<'a>(
    token: NativeToken,
    ledger: &'a TransferLedger,
    ir: &CadIr,
) -> Option<&'a TransferRecord> {
    let mut unresolved = ledger
        .entries
        .iter()
        .filter_map(TransferRecord::target)
        .collect::<std::collections::HashSet<_, cadmpeg_ir::identity_hash::FastBuildHasher>>(
    );
    let records = ir
        .native
        .own(token)
        .into_iter()
        .flat_map(|namespace| namespace.arenas().values().flatten());
    for record in records {
        if unresolved.is_empty() {
            return None;
        }
        unresolved.remove(record.id());
    }
    ledger.entries.iter().find(|entry| {
        entry
            .target()
            .is_some_and(|target| unresolved.contains(target))
    })
}

fn annotate_representation(
    summary: &mut ContainerSummary,
    representation: Representation,
    source_size: usize,
) {
    if representation == Representation::FixedAscii {
        return;
    }
    summary.container_kind = representation.container_kind();
    if let Some(note) = summary
        .notes
        .iter_mut()
        .find(|note| note.starts_with("source_bytes="))
    {
        *note = format!("source_bytes={source_size}");
    }

    summary.notes.push(format!(
        "normalized_representation={}",
        representation.as_str()
    ));
}

fn mark_quarantined_placements(
    projection: &mut entities::geometry::Projection,
    directory: &[directory::DirectoryEntry],
    quarantined: &BTreeSet<u32>,
) {
    for entry in directory.iter().filter(|entry| {
        matches!(entry.entity_type, 408 | 420)
            && entry.form == 0
            && quarantined.contains(&entry.sequence)
    }) {
        projection.placement_rejections.insert(
            entry.sequence,
            entities::structure::PlacementRejection::MissingRecord,
        );
    }
}

struct PhysicalParse<'a> {
    scan: card::CardScan<'a>,
    global: global::GlobalRecord,
    global_losses: Vec<LossNote>,
    directory: Vec<directory::DirectoryEntry>,
    quarantined_directory: Vec<directory::QuarantinedDirectoryRecord>,
    parameters: Vec<parameter::ParameterRecord>,
    trailing: parameter::TrailingPointers,
    quarantined_parameters: Vec<parameter::QuarantinedParameterRecord>,
    framing_recoveries: card::FramingRecoveries,
    references: BTreeMap<u32, Vec<graph::ReferenceEdge>>,
}

impl<'a> PhysicalParse<'a> {
    fn unfinished(scan: card::CardScan<'a>) -> Self {
        let mut scan = scan;
        let framing_recoveries = std::mem::take(&mut scan.recoveries);
        Self {
            scan,
            global: global::GlobalRecord::Unfinished,
            global_losses: Vec::new(),
            directory: Vec::new(),
            quarantined_directory: Vec::new(),
            parameters: Vec::new(),
            trailing: parameter::TrailingPointers::default(),
            quarantined_parameters: Vec::new(),
            framing_recoveries,
            references: BTreeMap::new(),
        }
    }

    fn run(bytes: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        let scan = card::scan(bytes)?;
        let (global, mut global_losses) = if scan.source_end.ends_before_directory() {
            match global::parse_if_complete(&scan)? {
                global::GlobalParse::Resolved(resolved, losses) => (resolved, losses),
                global::GlobalParse::Unfinished => return Ok(Self::unfinished(scan)),
            }
        } else {
            let (resolved, losses) = global::parse(&scan)?;
            (Box::new(resolved), losses)
        };
        let (directory, quarantined_directory) =
            directory::parse(&scan, global.global_table(), ctx)?;
        global_losses.extend(directory::metadata_losses(&directory));
        let parameter::ParameterAssembly {
            records: parameters,
            trailing,
            quarantined: quarantined_parameters,
            recoveries: parameter_recoveries,
        } = parameter::assemble(&scan, &directory, &quarantined_directory, &global)?;
        let conditional_losses = global
            .conditional_double_precision_losses(parameter::uses_double_precision(&parameters));

        global_losses.extend(conditional_losses);
        let references = graph::build(&directory);
        let mut scan = scan;
        let mut framing_recoveries = std::mem::take(&mut scan.recoveries);
        framing_recoveries.merge(parameter_recoveries)?;
        Ok(Self {
            scan,
            global: global::GlobalRecord::Resolved(global),
            global_losses,
            directory,
            quarantined_directory,
            parameters,
            trailing,
            quarantined_parameters,
            framing_recoveries,
            references,
        })
    }

    fn admission_losses(&mut self) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if let Some(loss) = crate::dialect::dialect_loss(&self.global) {
            losses.push(loss);
        }

        losses.extend(std::mem::take(&mut self.global_losses));
        if let global::GlobalRecord::Resolved(global) = &self.global {
            if matches!(global.global_table(), global::GlobalTable::V4_0) {
                let post_terminate_count = self.scan.post_terminate_count();
                if post_terminate_count > 0 {
                    let message = format!(
                        "IGES 4.0 requires the Terminate Section to be the last physical line; \
                         retained {post_terminate_count} trailing record(s) as source data"
                    );
                    let code = IgesLossCode::GlobalNoncanonicalFraming;

                    losses.push(code.note(message));
                }
            }
        }
        losses
    }

    fn record_losses(
        &self,
        image: &entities::CardImage<'_>,
        mut costing: BTreeMap<u32, String>,
        mut give_up: impl FnMut(Part<'_>, String) -> Result<LossNote, CodecError>,
    ) -> Result<Vec<LossNote>, CodecError> {
        let mut losses = self.framing_recoveries.notes();
        for record in &self.quarantined_directory {
            let length = record.source_length.ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES Directory Entry D{} has no card span",
                    record.sequence
                ))
            })?;
            let mut part = image.part(
                entities::DIRECTORY_ENTRY_PART,
                record.sequence,
                record.source_offset,
                length,
            )?;
            if let Some(consequence) = costing.remove(&record.sequence) {
                part = part.costing(consequence);
            }
            losses.push(give_up(part, record.defect_message())?);
        }
        let mut parts = PartsAtOffset::default();
        for record in &self.quarantined_parameters {
            let mut part = image.part(
                entities::PARAMETER_DATA_PART,
                record.sequence,
                record.source_offset(),
                record.source_length().unwrap_or(0),
            )?;
            if let Some(consequence) = costing.remove(&record.sequence) {
                part = part.costing(consequence);
            }
            let why = record.loss_note()?;
            parts.push(
                part,
                Cause::Unreadable,
                format!("{}: {}", why.code, why.message),
            )?;
        }
        for failed in parts.into_parts() {
            let why = failed.why();
            losses.push(give_up(failed.part, why)?);
        }
        let mut entries = BTreeMap::new();
        for record in &self.parameters {
            record.for_each_unreadable_defect(|index, defect| {
                if entries.is_empty() {
                    for entry in &self.directory {
                        entries.insert(entry.sequence, entry);
                    }
                }
                let entry = entries.get(&record.directory_sequence).ok_or_else(|| {
                    CodecError::malformed("IGES parameter literal has no Directory owner")
                })?;
                let code = IgesLossCode::ParameterLiteralUnusable;
                let message = format!(
                    "Parameter field {index} in D{} is unreadable: {}; exact field retained",
                    record.directory_sequence,
                    defect.describe(),
                );

                losses.push(code.note(message).with_provenance(entry.loss_provenance()));
                Ok(())
            })?;
            record.for_each_recovered_real(|index, source| {
                if entries.is_empty() {
                    for entry in &self.directory {
                        entries.insert(entry.sequence, entry);
                    }
                }
                let entry = entries.get(&record.directory_sequence).ok_or_else(|| {
                    CodecError::malformed("IGES parameter real has no Directory owner")
                })?;
                let message = format!(
                    "Parameter field {index} in D{} uses noncanonical real syntax {source:?}; \
                     the decoder recovered its finite value",
                    record.directory_sequence,
                );
                losses.push(
                    IgesLossCode::ParameterNumericSyntaxRecovered
                        .note(message)
                        .with_provenance(entry.loss_provenance()),
                );
                Ok(())
            })?;
        }
        Ok(losses)
    }
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    window: &[u8],
    representation: Representation,
    source_size: usize,
) -> Result<ContainerSummary, CodecError> {
    let mut parse = PhysicalParse::run(window, ctx)?;
    let primary = crate::dialect::classify(representation, &parse.global);
    let mut losses = parse.admission_losses();
    let image = entities::CardImage::new(window, representation);
    let record_losses = parse.record_losses(&image, BTreeMap::new(), |part, error| {
        Ok(entities::give_up_part(ctx, part, Cause::Unreadable, error)?.loss())
    })?;

    losses.extend(record_losses);
    let mut summary = card::summarize(&parse.scan, primary)?;
    summary.notes.extend(parse.global.summary_notes());
    summary
        .notes
        .extend(directory::summary_notes(&parse.directory));
    summary
        .notes
        .extend(parameter::summary_notes(&parse.parameters));
    summary
        .notes
        .extend(graph::summary_notes(&parse.references));
    summary.losses = losses;
    annotate_representation(&mut summary, representation, source_size);
    Ok(summary)
}

pub(crate) fn decode(
    parse_bytes: &[u8],
    source_bytes: &[u8],
    representation: Representation,
    ctx: &DecodeContext<'_>,
    token: NativeToken,
) -> Result<Decoded, CodecError> {
    let output = native::MAX_PRODUCT_OCCURRENCES;
    let depth = usize::try_from(ctx.policy().limits.max_recursion_depth)
        .ok()
        .map_or(native::MAX_PRODUCT_OCCURRENCE_DEPTH, |policy| {
            policy.min(native::MAX_PRODUCT_OCCURRENCE_DEPTH)
        });
    decode_with_limits(
        parse_bytes,
        source_bytes,
        representation,
        DecodeLimits {
            occurrences: native::ProductOccurrenceLimits::new(output, depth),
            projection: entities::geometry::ProjectionLimits::DEFAULT,
        },
        ctx,
        token,
    )
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DecodeLimits {
    pub(crate) occurrences: native::ProductOccurrenceLimits,
    pub(crate) projection: entities::geometry::ProjectionLimits,
}

#[cfg(test)]
impl DecodeLimits {
    pub(crate) const fn with_projection(projection: entities::geometry::ProjectionLimits) -> Self {
        Self {
            occurrences: native::ProductOccurrenceLimits::new(
                native::MAX_PRODUCT_OCCURRENCES,
                native::MAX_PRODUCT_OCCURRENCE_DEPTH,
            ),
            projection,
        }
    }
}

fn decode_with_limits(
    parse_bytes: &[u8],
    source_bytes: &[u8],
    representation: Representation,
    limits: DecodeLimits,
    ctx: &DecodeContext<'_>,
    token: NativeToken,
) -> Result<Decoded, CodecError> {
    let mut parse = PhysicalParse::run(parse_bytes, ctx)?;
    let image = entities::CardImage::new(parse_bytes, representation);
    let given_up_ids = entities::GivenUpIds::new(
        &image,
        &parse.quarantined_directory,
        &parse.quarantined_parameters,
    )?;
    let length_context = parse.global.length_context();
    let quarantined_parameter_sequences =
        quarantined_parameter_sequences(&parse.quarantined_parameters);
    let projected_directory =
        projection_directory(&parse.directory, &quarantined_parameter_sequences);
    let projected_directory = projected_directory.as_deref().unwrap_or(&parse.directory);
    let mut source_fidelity = source_fidelity(source_bytes, ctx)?;

    let primary = crate::dialect::classify(representation, &parse.global);
    let (meta, attribute_losses) = source_meta_with_losses(&parse.global, representation, primary);
    let mut ir = CadIr::decoded(meta);
    let mut invalid_resolution = false;
    if let Some(context) = &length_context {
        match cadmpeg_ir::scalar::PositiveLength::new(context.minimum_resolution_mm()) {
            Some(value) => ir.tolerances.linear = value,
            None => invalid_resolution = true,
        }
    }
    let mut projection = match length_context.filter(|_| !ctx.container_only()) {
        Some(context) => entities::geometry::project_geometry(
            &mut ir,
            projected_directory,
            &parse.parameters,
            &parse.trailing,
            &context,
            limits.projection,
            ctx,
        )?,
        None => entities::geometry::Projection::default(),
    };
    mark_quarantined_placements(
        &mut projection,
        &parse.directory,
        &quarantined_parameter_sequences,
    );
    // Free dense Type 126/128 spline token buffers once geometry projection is
    // complete and before building the native arena. Records with trailing
    // pointer groups retain their tokens so unresolved pointer diagnostics keep
    // exact byte offsets.
    clear_spline_tokens_after_projection(&parse.directory, &mut parse.parameters, &parse.trailing);
    let semantic_structure_admitted = (!ctx.container_only()).then_some(&projection);
    let native::NativeStoreResult {
        occurrence_expansion: product_occurrence_expansion,
        ambiguous_parameter_boundaries,
        overdeclared_counts,
        unstatable_attribute_tables,
    } = match &parse.global {
        global::GlobalRecord::Resolved(global) => native::store(
            &mut ir,
            native::NativeStoreInputs {
                scan: &parse.scan,
                directory: &parse.directory,
                parameters: &parse.parameters,
                trailing: &parse.trailing,
                structure_admitted: semantic_structure_admitted,
                sequences: &projection.sequences,
                boundary_vertex_derivations: &projection.boundary_vertex_derivations,
            },
            &mut parse.references,
            global,
            limits.occurrences,
            ctx,
            token,
        )?,
        global::GlobalRecord::Unfinished => {
            native::store_physical_cards(&mut ir, &parse.scan, ctx, token)?
        }
    };
    ir.state_root_definition(
        ctx,
        cadmpeg_ir::ids::ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("iges", "model", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        ),
        cadmpeg_ir::products::ExternalDocument::default(),
    )?;
    let (mut given_up, unplaced) = entities::give_up_entities(
        &mut projection.losses,
        &parse.directory,
        &given_up_ids,
        ctx,
        &mut ir,
        &mut source_fidelity,
    )?;
    loop {
        let dropped = projection
            .supports
            .iter()
            .filter(|&(input, readers)| {
                !projection.decoded.contains(input)
                    && !given_up.contains(input)
                    && readers.iter().any(|reader| given_up.contains(reader))
            })
            .map(|(input, _)| *input)
            .collect::<Vec<_>>();
        if dropped.is_empty() {
            break;
        }
        given_up.extend(dropped);
    }
    let record_losses = parse.record_losses(&image, unplaced, |part, error| {
        entities::give_up_part(ctx, part, Cause::Unreadable, error)?.commit(
            ctx,
            &mut ir,
            &mut source_fidelity,
        )
    })?;
    entities::drawing::admit(
        &mut ir,
        std::mem::take(&mut projection.drawings),
        &mut projection.losses,
        ctx,
    );
    entities::annotation::notes::admit(
        &mut ir,
        std::mem::take(&mut projection.notes),
        &mut projection.losses,
        ctx,
    );
    if !ctx.container_only() {
        entities::implementor_properties::state(
            &mut ir,
            projected_directory,
            &parse.parameters,
            &parse.trailing.property_owners,
            &projection.sequences,
            &mut projection.decoded,
            ctx,
        )?;
    }
    entities::ownership::mark_supports(&mut ir, &parse.directory, &parse.parameters);
    let admission_losses = parse.admission_losses();
    let graph_losses = graph::losses(&parse.references, &parse.scan, &parse.parameters);
    let parameter_notes = parameter::summary_notes(&parse.parameters);
    let graph_notes = graph::summary_notes(&parse.references);
    let PhysicalParse {
        scan,
        global,
        global_losses,
        directory,
        quarantined_directory,
        parameters,
        trailing,
        quarantined_parameters,
        framing_recoveries,
        references,
    } = parse;
    drop(parameters);
    drop(trailing);
    drop(references);
    drop(scan);
    drop(framing_recoveries);
    drop(global_losses);
    ir.finalize();
    let geometry_transferred = !projection.decoded.is_empty();
    let untyped_geometry = directory.iter().any(|entry| {
        (matches!(
            entry.entity_type,
            100 | 102 | 104 | 108 | 110 | 112 | 114 | 116 | 118 | 120 | 122 | 126 | 128 | 130 | 140
                ..=144 | 186 | 190 | 192 | 194 | 196 | 198 | 502 | 504 | 508 | 510 | 514
        ) || (entry.entity_type == 106 && entities::copious::geometry_form(entry.form)))
            && (ctx.container_only()
                || (!projection.decoded.contains(&entry.sequence)
                    && !projection.consumed.contains(&entry.sequence)))
    });
    if untyped_geometry {
        source_fidelity.mark_untyped(
            crate::SOURCE_IMAGE_ID,
            [cadmpeg_core::decode::ArenaClass::Model],
        )?;
    }
    let mut losses = admission_losses;
    losses.extend(attribute_losses);
    if invalid_resolution
        && !losses.iter().any(|loss| {
            [
                IgesLossCode::GlobalSemanticContextSubstituted,
                IgesLossCode::GlobalSemanticContextInvalid,
            ]
            .iter()
            .any(|code| loss.code.local_code() == code.code())
        })
    {
        let message =
            "minimum resolution must be positive and finite; the default linear tolerance is used"
                .to_string();
        let code = IgesLossCode::GlobalSemanticContextSubstituted;

        losses.push(code.note(message));
    }

    losses.extend(std::mem::take(&mut projection.losses));

    losses.extend(graph_losses);
    losses.extend(record_losses);
    if let Some(source_sequence) = product_occurrence_expansion.output_truncated_at {
        push_occurrence_loss(
            &mut losses,
            IgesLossCode::OccurrenceExpansionOutputTruncated,
            format_args!("IGES product occurrence expansion reached its configured output limit"),
            source_sequence,
            &directory,
        );
    }
    if let Some(source_sequence) = product_occurrence_expansion.depth_truncated_at {
        push_occurrence_loss(
            &mut losses,
            IgesLossCode::OccurrenceExpansionDepthTruncated,
            format_args!(
                "IGES product occurrence expansion reached its configured nesting-depth limit"
            ),
            source_sequence,
            &directory,
        );
    }
    for source_sequence in product_occurrence_expansion.cyclic_sequences {
        push_occurrence_loss(
            &mut losses,
            IgesLossCode::OccurrenceExpansionCyclic,
            format_args!(
                "IGES product occurrence expansion omitted the repetition of an instance that contains itself"
            ),
            source_sequence,
            &directory,
        );
    }
    for source_sequence in product_occurrence_expansion.malformed_definition_sequences {
        push_occurrence_loss(&mut losses,
            IgesLossCode::OccurrenceRootInferenceBlocked,
            format_args!("IGES product occurrence root inference was suppressed because a definition member list is malformed"),
            source_sequence,
            &directory,
        );
    }
    for source_sequence in product_occurrence_expansion.malformed_placement_sequences {
        push_occurrence_loss(&mut losses,
            IgesLossCode::OccurrencePlacementMalformed,
            format_args!("IGES product occurrence expansion omitted an instance or member with malformed placement data"),
            source_sequence,
            &directory,
        );
    }
    for native::AmbiguousParameterBoundary {
        sequence: source_sequence,
        ambiguity,
    } in ambiguous_parameter_boundaries
    {
        let (candidate_count, kind) = match ambiguity {
            native::ParameterBoundaryAmbiguity::EquallyValid(count) => (count, "equally valid"),
            native::ParameterBoundaryAmbiguity::Structural(count) => (count, "structural"),
        };
        push_occurrence_loss(
            &mut losses,
            IgesLossCode::ParameterBoundaryAmbiguous,
            format_args!(
                "IGES Parameter Data has {candidate_count} {kind} trailing pointer-group boundaries; primary parameters and pointer ownership were not guessed"
            ),
            source_sequence,
            &directory,
        );
    }
    for (source_sequence, crate::parameter::OverdeclaredCount { declared, present }) in
        overdeclared_counts
    {
        push_occurrence_loss(
            &mut losses,
            IgesLossCode::ParameterCountOverdeclared,
            format_args!(
                "IGES entity D{source_sequence} declares a counted list of {declared} \
                 items; its Parameter Data record holds {present} in whole or in part, \
                 so the list was not read"
            ),
            source_sequence,
            &directory,
        );
    }
    let count_code = IgesLossCode::AttributeTableCountUnstatable;
    let charged = attributed_sequences(losses.iter().filter(|loss| loss.code == count_code.kind()));
    for (source_sequence, refusal) in unstatable_attribute_tables
        .into_iter()
        .filter(|(sequence, _)| !charged.contains(sequence))
    {
        push_occurrence_loss(
            &mut losses,
            count_code,
            format_args!("{}", refusal.message(source_sequence)),
            source_sequence,
            &directory,
        );
    }
    let global_table = match &global {
        global::GlobalRecord::Resolved(global) => Some(global.global_table()),
        global::GlobalRecord::Unfinished => None,
    };
    if !ctx.container_only() {
        if let Some(table) = global_table {
            let mut attributed_before_generic = attributed_sequences(&losses);
            attributed_before_generic.extend(&given_up);
            append_generic_losses(
                &mut losses,
                &directory,
                &projection,
                &attributed_before_generic,
                table,
            );
        }
        losses.extend(invalid_semantic_ir(ctx, &ir)?);
    }
    let attributed = if ctx.container_only() {
        BTreeSet::new()
    } else {
        let mut attributed = attributed_sequences(&losses);
        attributed.append(&mut given_up);
        attributed
    };
    let mut transfer_ledger = TransferLedger::default();
    transfer_ledger
        .entries
        .reserve(directory.len() + quarantined_directory.len() + quarantined_parameters.len());
    let native_arenas = crate::depth::delivers_native_arenas(ctx);
    for entry in directory.iter().filter(|entry| entry.entity_type != 0) {
        let attributed_loss = attributed.contains(&entry.sequence);
        let projected = if ctx.container_only() {
            "semantic projection was not requested"
        } else if global_table.is_none_or(|table| {
            !crate::profile::envelope_a_admits(entry.entity_type, entry.form, table)
        }) {
            "entity is outside the declared read envelope"
        } else if projection.decoded.contains(&entry.sequence) && attributed_loss {
            "semantic projection emitted with an attributed loss"
        } else if projection.decoded.contains(&entry.sequence) {
            "semantic projection emitted"
        } else if attributed_loss {
            "semantic projection omitted with an attributed loss"
        } else if projection.consumed.contains(&entry.sequence) {
            "record was consumed as construction support"
        } else {
            "no standalone neutral projection was required"
        };
        let source = format!("D{}", entry.sequence);
        let outcome = if native_arenas {
            TransferOutcome::Retained {
                target: crate::ids::directory_entity(entry.sequence),
                note: Some(format!("native record retained; {projected}")),
            }
        } else {
            TransferOutcome::Omitted {
                note: Some(format!(
                    "native record omitted: a geometry-depth decode builds no `native.iges` \
                     arena; {projected}"
                )),
            }
        };
        transfer_ledger.record(source, outcome);
    }
    for record in &quarantined_directory {
        let source = format!("D{}", record.sequence);
        record_retained_transfer(
            &mut transfer_ledger,
            source,
            image
                .part_id(entities::DIRECTORY_ENTRY_PART, record.source_offset)?
                .as_str()
                .to_owned(),
            "quarantined directory record given up; its part keeps the cards",
        );
    }
    for record in &quarantined_parameters {
        let source = format!("D{}:parameter", record.sequence);
        record_retained_transfer(
            &mut transfer_ledger,
            source,
            image
                .part_id(entities::PARAMETER_DATA_PART, record.source_offset())?
                .as_str()
                .to_owned(),
            "quarantined parameter data given up; its part keeps the cards",
        );
    }
    if let Some(entry) = unresolved_transfer_target(token, &transfer_ledger, &ir) {
        return Err(CodecError::malformed(format_args!(
            "IGES transfer ledger is inconsistent: transfer source {:?} targets unresolved identity {:?}",
            entry.source,
            entry.target().unwrap_or_default()
        )));
    }
    let mut notes = directory::summary_notes(&directory);
    notes.extend(parameter_notes);
    notes.extend(graph_notes);
    let mut body = DecodeBody::new(if ctx.container_only() {
        cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {}
    } else {
        cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            geometry_transferred,
        )
    });
    body.losses = losses;
    body.notes = notes;
    body.transfer_ledger = transfer_ledger;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn clear_spline_tokens_after_projection(
    directory: &[directory::DirectoryEntry],
    parameters: &mut [parameter::ParameterRecord],
    trailing: &parameter::TrailingPointers,
) {
    let dir_types = directory::SeqIndex::from_pairs(
        directory.len(),
        directory
            .iter()
            .map(|entry| (entry.sequence, entry.entity_type)),
    );
    for record in parameters {
        if matches!(dir_types.get(record.directory_sequence), Some(126 | 128))
            && matches!(
                trailing.analysis.get(&record.directory_sequence),
                None | Some(parameter::TrailingPointerAnalysis::Ambiguous { candidates: 0, .. })
            )
        {
            record.clear_tokens();
        }
    }
}

fn invalid_semantic_ir(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Vec<LossNote>, CodecError> {
    let findings = cadmpeg_check::validate::validate_neutral_errors_for_decode(ctx, ir)?;
    Ok(findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .map(|finding| {
            let entity = finding
                .entity
                .as_deref()
                .map_or(String::new(), |entity| format!(" for {entity}"));
            IgesLossCode::ProjectionInvalid.note(format!(
                "IGES semantic projection holds an error-severity finding: {}{entity}: {}",
                finding.check, finding.message
            ))
        })
        .collect())
}

#[cfg(test)]
pub(crate) fn decode_with_test_limits(
    bytes: &[u8],
    options: &DecodeOptions,
    limits: DecodeLimits,
) -> Result<cadmpeg_ir::codec::DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
    use cadmpeg_ir::codec::{Codec, CodecBackend, Confidence, FormatId};

    struct LimitedCodec(DecodeLimits);

    impl CodecBackend for LimitedCodec {
        const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);

        fn detect_impl(
            &self,
            _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
            _prefix: cadmpeg_core::decode::View<'_>,
        ) -> Result<Confidence, cadmpeg_core::CodecError> {
            Ok(Confidence::High)
        }

        fn inspect_impl(
            &self,
            _ctx: &DecodeContext<'_>,
            _root: cadmpeg_core::decode::View<'_>,
        ) -> Result<cadmpeg_ir::ContainerSummary, CodecError> {
            panic!("test backend is decode-only")
        }

        fn decode_impl(
            &self,
            ctx: &DecodeContext<'_>,
            _token: cadmpeg_ir::native::NativeToken,
            root: cadmpeg_core::decode::View<'_>,
        ) -> Result<Decoded, CodecError> {
            decode_with_limits(
                root.window(),
                root.window(),
                Representation::FixedAscii,
                self.0,
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            )
        }
    }

    Codec::decode(
        &LimitedCodec(limits),
        &mut std::io::Cursor::new(bytes),
        options,
    )
}

#[cfg(test)]
mod tests;
