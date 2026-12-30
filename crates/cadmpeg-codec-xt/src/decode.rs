// SPDX-License-Identifier: Apache-2.0
//! Decode of standalone transmit files through the shared XT driver.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{AnnotationBuilder, SourceFidelity};
use cadmpeg_parasolid::records::normalize::{needs_pre11004_normalization, normalize_pre11004};
use cadmpeg_parasolid::records::primary::bare;
use cadmpeg_parasolid::records::text::{self, TextStream};
use cadmpeg_parasolid::records::transcode::TransmitStopReason;
use cadmpeg_parasolid::records::{PrimaryReadLosses, PrimaryRecords};
use cadmpeg_parasolid::xt::attribute::attribute_facts_with_primary;
use cadmpeg_parasolid::xt::driver::{XtHost, XtHostHooks};
use cadmpeg_parasolid::xt::file::TransmitFileGuise;
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdentityKind, XtProfiles, XtScopeRole,
};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::transfer::assembly::{attach_assembly, stream_assembly, StreamAssembly};
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes, StreamAttributes,
};
use cadmpeg_parasolid::xt::transfer::extras::extras_from_records;
use cadmpeg_parasolid::xt::transfer::group::{attach_groups, stream_groups, StreamGroups};
use cadmpeg_parasolid::xt::XtDecode;
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;

use crate::detect::{insert_text, preamble_metadata};
use crate::dialect::{StreamForm, STREAM_CARRIER};
use crate::loss::{assembly_loss, completion_losses, project_issue_loss, xt_loss, XtLossCode};
use crate::open::open;
use crate::FORMAT;

const PROFILES: XtProfiles<'static> = XtProfiles::new(
    &ParasolidIdentityProfile::new(FORMAT),
    &ParasolidAnnotationProfile,
);

const STREAM_LABEL: &str = "stream";

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let decode_digest = Sha256Digest::digest(root.window());
    let opened = open(root)?;
    let (layers, layer_losses) = opened.layers();
    if opened.form == StreamForm::Unknown {
        return Err(CodecError::UnsupportedDialect {
            dialects: Box::new(layers),
            message: "the transmit-file preamble names no stream form and the stream opens \
                      with no neutral-binary transmit header"
                .to_owned(),
        });
    }
    let (mut attributes, mut losses) = preamble_metadata(&opened.preamble)?;
    if let Some(description) = opened.description() {
        insert_text(
            &mut attributes,
            "transmit_description",
            description,
            &mut losses,
        );
    }
    if let Some(schema) = opened.schema() {
        attributes.insert("parasolid_schema".to_owned(), schema);
    }
    let source_meta = SourceMeta::classified(
        layers,
        cadmpeg_core::text::named_entries("the transmit-file preamble", attributes)?,
    );
    if ctx.container_only() {
        losses.extend(layer_losses);
        if normalized_stream {
            if let Some(unread) = neutral_unread.take() {
                if let Some(words) = unread.nonzero_user_fields {
                    losses.push(
                        XtLossCode::SourceUserFieldsNotTransferred
                            .note(PrimaryReadLosses::user_field_clause(words)),
                    );
                }
                if unread.stop_offset.is_some() {
                    losses.push(XtLossCode::TopologyNotTransferred.note(unread.stop_clause()));
                }
            }
        }
        return Ok(decoded(
            ctx,
            CadIr::decoded(source_meta),
            SourceFidelity::new(decode_digest),
            losses,
            false,
        ));
    }
    let non_transmit_guise = match opened.preamble.guise() {
        TransmitFileGuise::Journal => Some(("journal", true)),
        TransmitFileGuise::Schema => Some(("schema", true)),
        TransmitFileGuise::Transmit | TransmitFileGuise::Other => opened
            .description()
            .and_then(cadmpeg_parasolid::stream::non_transmit_description_guise)
            .map(|guise| (guise, false)),
    };
    if let Some((guise, from_preamble)) = non_transmit_guise {
        losses.extend(layer_losses);
        if normalized_stream {
            if let Some(unread) = neutral_unread.take() {
                if let Some(words) = unread.nonzero_user_fields {
                    losses.push(
                        XtLossCode::SourceUserFieldsNotTransferred
                            .note(PrimaryReadLosses::user_field_clause(words)),
                    );
                }
                if unread.stop_offset.is_some() {
                    losses.push(XtLossCode::TopologyNotTransferred.note(unread.stop_clause()));
                }
            }
        }
        let message = if from_preamble {
            format!(
                "the Parasolid file declares GUISE={guise}; it is not a transmit model and \
                 carries no geometry"
            )
        } else {
            format!(
                "the Parasolid stream is a {guise} file, not a transmit model; it carries no \
                 geometry"
            )
        };
        losses.push(XtLossCode::SourceNonTransmitGuise.note(message));
        return Ok(decoded(
            ctx,
            CadIr::decoded(source_meta),
            SourceFidelity::new(decode_digest),
            losses,
            false,
        ));
    }
    let stored = opened.stored.unread();
    let stream_start = opened.preamble.stream_start;
    let text_stream;
    let bare_stream;
    let mut stopped = false;
    let (stream, source_stream) = if opened.form == StreamForm::Text {
        text_stream = text::read(ctx, opened.stored)?;
        stopped = text_stream.stop.is_some();
        losses.extend(text_losses(&text_stream));
        (text_stream.binary.window(), stored)
    } else if opened.bare {
        bare_stream = bare::read(stored)?;
        ctx.retain_bytes(
            u64_from_index(bare_stream.binary.len()),
            "retain the neutral-binary form of a bare-binary XT stream",
        )?;
        if bare_stream.nonzero_user_fields {
            losses.push(XtLossCode::SourceUserFieldsNotTransferred.note(
                PrimaryReadLosses::user_field_clause(bare_stream.user_field_words),
            ));
        }
        if let Some(stop) = bare_stream.stop {
            stopped = true;
            let file_byte = stream_start.checked_add(stop.offset).ok_or_else(|| {
                CodecError::malformed("bare-binary XT stop offset overflows usize")
            })?;
            losses.extend(stop_losses(
                XtLossCode::SourceBareStreamUnframed,
                "bare-binary",
                file_byte,
                stop.reason,
            ));
        }
        (&bare_stream.binary[..], &bare_stream.binary[..])
    } else {
        (stored, stored)
    };
    let normalized_pre11004;
    let mut neutral_unread = None;
    let mut normalized_stream = false;
    let stream = match PrimaryRecords::read(stream)? {
        Some(ref primary) => {
            if !opened.bare && opened.form != StreamForm::Text {
                let unread = primary.unread_losses();
                if unread.stop_offset.is_some() {
                    stopped = true;
                }
                if unread.any() {
                    neutral_unread = Some(unread);
                }
            }
            if primary
                .assumed_schema()
                .is_some_and(|assumed| needs_pre11004_normalization(assumed.lists))
            {
                if let Some(normalized) = normalize_pre11004(primary)? {
                    let note = if normalized.assumed_fin_senses > 0 {
                        format!(
                            "the stream declares direct schema {}; its nodes frame with the field lists \
                             of {} and normalize to base 11004; {} edge FIN sense(s) are not uniquely \
                             determined by endpoint geometry and are paired or assumed",
                            normalized.source_schema, normalized.lists, normalized.assumed_fin_senses
                        )
                    } else {
                        format!(
                            "the stream declares direct schema {}; its nodes frame with the field lists \
                             of {} and normalize to base 11004",
                            normalized.source_schema, normalized.lists
                        )
                    };
                    losses.push(XtLossCode::KernelSchemaFieldsAssumed.note(note));
                    ctx.retain_bytes(
                        u64_from_index(normalized.binary.len()),
                        "retain the base-11004 normalized form of a pre-11004 XT stream",
                    )?;
                    normalized_pre11004 = normalized.binary;
                    normalized_stream = true;
                    &normalized_pre11004[..]
                } else {
                    stream
                }
            } else {
                stream
            }
        }
        _ => stream,
    };
    losses.extend(layer_losses);
    if normalized_stream {
        if let Some(unread) = neutral_unread.take() {
            if let Some(words) = unread.nonzero_user_fields {
                losses.push(
                    XtLossCode::SourceUserFieldsNotTransferred
                        .note(PrimaryReadLosses::user_field_clause(words)),
                );
            }
            if unread.stop_offset.is_some() {
                losses.push(XtLossCode::TopologyNotTransferred.note(unread.stop_clause()));
            }
        }
    }
    let streams = [XtStream {
        bytes: stream,
        origin: XtOrigin {
            carrier: Carrier::new(STREAM_CARRIER.to_owned()),
            offset: stream_start,
            compressed: false,
        },
        kind: XtKind::Plain,
        schema: None,
        mesh_file: None,
    }];
    let mut host = XtFileHost {
        source_stream,
        source_stream_retained: false,
        admitted_entities: 0,
        source_meta: source_meta.clone(),
        notes: Vec::new(),
        attributes: Vec::new(),
        groups: Vec::new(),
        attribute_annotations: AnnotationBuilder::new(),
        assemblies: Vec::new(),
    };
    let mut xt_host = XtHost {
        profiles: PROFILES,
        stream_base: 0,
        container_stream: StreamHandle::new(cadmpeg_ir::stream_name!("xt:container")),
        codec_format: cadmpeg_ir::codec_id!("xt"),
        part_codec: FORMAT,
        profile: &ParasolidFixedLayout,
        hooks: &mut host,
    };
    let decoded = cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host)?;
    let mut decoded = match decoded {
        Ok(decoded) => decoded,
        Err(refused) => {
            if let Some(unread) = neutral_unread {
                if let Some(words) = unread.nonzero_user_fields {
                    losses.push(
                        XtLossCode::SourceUserFieldsNotTransferred
                            .note(PrimaryReadLosses::user_field_clause(words)),
                    );
                }
                if unread.stop_offset.is_some() {
                    losses.push(XtLossCode::TopologyNotTransferred.note(unread.stop_clause()));
                }
            }
            let mut ir = CadIr::decoded(source_meta);
            let mut admitted = 0;
            let issues = attach_assembly(
                ctx,
                &mut ir,
                PROFILES,
                vec![stream_assembly(stream, 0)],
                &BTreeMap::new(),
                &mut admitted,
            )?;
            losses.extend(issues.iter().map(assembly_loss));
            if ir.model.occurrences.is_empty()
                && !stopped
                && !cadmpeg_parasolid::stream::holds_no_node(stream)
            {
                losses.push(framed_without_carriers());
            }
            state_root(ctx, &mut ir)?;
            let mut source_fidelity = SourceFidelity::new(decode_digest);
            GivenUpPart::commit_all(
                refused.given_up,
                ctx,
                &mut ir,
                &mut source_fidelity,
                &mut losses,
            )?;
            return Ok(self::decoded(ctx, ir, source_fidelity, losses, false));
        }
    };
    losses.extend(decoded.finish_carriers(
        ctx,
        None,
        false,
        &cadmpeg_ir::identity_namespace!("xt", "brep", "torus-sheet"),
        |loss| match loss {
            cadmpeg_parasolid::xt::driver::CarrierLoss::SupportPcurvesCleared(msg) => {
                XtLossCode::GeometryPcurveNotTransferred.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetUnresolved(msg) => {
                XtLossCode::SurfaceTorusSheetUnresolved.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetAssumed(msg) => {
                XtLossCode::SurfaceTorusSheetAssumed.note(msg)
            }
        },
    )?);
    cadmpeg_parasolid::xt::project::retain_live_annotations(
        &decoded.ir,
        &decoded.unknowns,
        &mut decoded.annotations,
    );
    state_root(ctx, &mut decoded.ir)?;
    let mut given_up = std::mem::take(&mut decoded.given_up);
    losses.extend(decoded.give_up_parts(
        ctx,
        |si| streams.get(si).map(|stream| stream.bytes),
        crate::loss::give_up_note,
        &mut given_up,
    )?);
    let mut source_fidelity = SourceFidelity::with_annotations(decoded.annotations, decode_digest);
    source_fidelity.attach_native_unknown_records(
        &mut decoded.ir,
        FORMAT,
        decoded.unknowns,
        ctx,
    )?;
    source_fidelity
        .annotations
        .append(std::mem::take(&mut host.attribute_annotations).build())?;
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut decoded.ir,
        &mut source_fidelity,
        &mut losses,
    )?;
    losses.extend(decoded.losses.primary.iter().filter_map(xt_loss));
    losses.extend(decoded.projection_issues.iter().map(project_issue_loss));
    losses.extend(decoded.losses.native.iter().filter_map(xt_loss));
    losses.extend(decoded.losses.transfer.iter().filter_map(xt_loss));
    losses.append(&mut host.notes);
    losses.extend(completion_losses(&decoded.ir, &decoded.stats));
    let transferred = decoded.ir.has_transferred_geometry();
    if !transferred && !stopped {
        losses.push(framed_without_carriers());
    }
    Ok(self::decoded(
        ctx,
        decoded.ir,
        source_fidelity,
        losses,
        transferred,
    ))
}

fn framed_without_carriers() -> LossNote {
    XtLossCode::GeometryFramedWithoutCarriers
        .note("the transmit stream framed but its nodes decoded no geometry carriers")
}

fn decoded(
    ctx: &DecodeContext<'_>,
    ir: CadIr,
    source_fidelity: SourceFidelity,
    losses: Vec<LossNote>,
    transferred: bool,
) -> Decoded {
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = losses;
    Decoded {
        ir,
        body,
        source_fidelity,
    }
}

fn state_root(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    let id = PROFILES
        .identity
        .scope(XtScopeRole::Stream(0))?
        .id_from_display_kind(PROFILES.identity.kind(XtIdentityKind::Part), "root")?;
    if let Some(root) =
        ir.state_root_definition(ctx, id, cadmpeg_ir::ExternalDocument::default())?
    {
        let root = root.id.clone();
        ir.display_unresolved_meshes(&root);
    }
    Ok(())
}

struct XtFileHost<'s> {
    source_stream: &'s [u8],
    source_stream_retained: bool,
    admitted_entities: u64,
    source_meta: SourceMeta,
    notes: Vec<LossNote>,
    attributes: Vec<StreamAttributes>,
    groups: Vec<StreamGroups>,
    attribute_annotations: AnnotationBuilder,
    assemblies: Vec<StreamAssembly>,
}

impl XtFileHost<'_> {
    fn labels() -> BTreeMap<usize, String> {
        BTreeMap::from([(0, STREAM_LABEL.to_owned())])
    }
}

impl XtHostHooks for XtFileHost<'_> {
    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(self.source_meta.clone())
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (
            &mut self.admitted_entities,
            "admit XT transmit-file entities",
        )
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        for (index, stream) in parsed.iter() {
            if stream.graph.primary_header_unread() {
                self.notes.push(XtLossCode::TopologyNotTransferred.note(
                    "the stream opens with no transmit header that node framing reads; its node \
                     sequence is not framed, and only records of the fixed layouts transfer",
                ));
            }
            let extras = parsed
                .primary(index)
                .map(extras_from_records)
                .unwrap_or_default();
            if !extras.groups.is_empty() {
                self.groups
                    .push(stream_groups(&stream.graph, index, &extras));
            }
            let facts = attribute_facts_with_primary(stream.source, parsed.primary(index))?;
            let non_utf8 = facts.non_utf8_string_offsets().len();
            if non_utf8 > 0 {
                self.notes
                    .push(XtLossCode::MetadataAttributeTextNonUtf8.note(format!(
                    "{non_utf8} type-84 CHAR_VALUES record(s) are not UTF-8; U+FFFD stands for \
                     each byte sequence that does not decode"
                )));
            }
            self.attributes
                .push(stream_attributes(&stream.graph, index, facts));
            self.assemblies.push(stream_assembly(stream.source, index));
        }
        Ok(())
    }

    fn apply_body_selection(&mut self, _ir: &mut CadIr) -> Result<(), CodecError> {
        Ok(())
    }

    fn attach_native(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        _annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        let labels = Self::labels();
        let decomposed = BTreeMap::new();
        attach_groups(
            ir,
            PROFILES,
            &labels,
            std::mem::take(&mut self.groups),
            &decomposed,
        )?;
        let unresolved = attach_attributes(
            ir,
            &mut self.attribute_annotations,
            PROFILES,
            &labels,
            std::mem::take(&mut self.attributes),
            &decomposed,
        )?;
        let assembly_issues = attach_assembly(
            ctx,
            ir,
            PROFILES,
            std::mem::take(&mut self.assemblies),
            &decomposed,
            &mut self.admitted_entities,
        )?;
        self.notes.extend(assembly_issues.iter().map(assembly_loss));
        for (_, fact) in &unresolved {
            self.notes
                .push(XtLossCode::MetadataAttributeUnresolved.note(fact.message()));
        }
        Ok(())
    }

    fn retain_stream_data(
        &mut self,
        ctx: &DecodeContext<'_>,
        _stream_index: usize,
        _stream: &XtStream<'_>,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        XtDecode::retain_stream_once(
            ctx,
            &mut self.source_stream_retained,
            self.source_stream,
            "retain XT transmit stream bytes",
            unknown,
        )
    }
}

fn stop_losses(
    code: XtLossCode,
    form: &str,
    file_byte: usize,
    reason: TransmitStopReason,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    if let TransmitStopReason::UnestablishedBase { base } = reason {
        losses.push(XtLossCode::KernelSchemaBaseUnestablished.note(format!(
            "the {form} stream declares schema base {base}, which has no established field \
             lists; its nodes from file byte {file_byte} on are not read"
        )));
    }
    losses.push(code.note(format!(
        "the {form} stream stops at file byte {file_byte}: {reason}; the nodes from there on are \
         not transferred"
    )));
    losses
}

fn text_losses(stream: &TextStream<'_>) -> Vec<LossNote> {
    let mut losses = stream.stop.map_or_else(Vec::new, |stop| {
        stop_losses(
            XtLossCode::SourceTextStreamStopped,
            "text",
            stop.offset,
            stop.reason,
        )
    });
    if stream.nonzero_user_fields {
        losses.push(XtLossCode::SourceUserFieldsNotTransferred.note(
            PrimaryReadLosses::user_field_clause(stream.user_field_words),
        ));
    }
    let assumed = stream.assumed;
    if assumed.any() {
        let base = format!(
            "the text stream reads {} variable-field transmit flag(s) as decimals, {} \
             declaration(s) of node types absent from the base schema with string names, and \
             {} interval, Hvec, or box value(s) whose leading null token states null reals",
            assumed.transmit_flags, assumed.new_types, assumed.null_composites
        );
        let message = if assumed.comma_decimals > 0 {
            format!(
                "{base}, and {} real token(s) with a comma decimal separator",
                assumed.comma_decimals
            )
        } else {
            base
        };
        losses.push(XtLossCode::KernelTextReadingAssumed.note(message));
    }
    losses
}
