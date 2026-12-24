// SPDX-License-Identifier: Apache-2.0
//! Decode of standalone transmit files through the shared XT driver.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, SourceFidelity};
use cadmpeg_parasolid::records::primary::bare;
use cadmpeg_parasolid::records::text::{self, TextStream};
use cadmpeg_parasolid::records::transcode::TransmitStopReason;
use cadmpeg_parasolid::xt::attribute::attribute_facts_with_primary;
use cadmpeg_parasolid::xt::driver::{XtHost, XtHostHooks};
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
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;

use crate::detect::{insert_text, preamble_metadata};
use crate::dialect::{StreamForm, STREAM_CARRIER};
use crate::loss::{assembly_loss, completion_losses, project_issue_loss, xt_loss, XtLossCode};
use crate::open::open;
use crate::FORMAT;

/// The transmit-file identity and annotation profiles.
const PROFILES: XtProfiles<'static> = XtProfiles::new(
    &ParasolidIdentityProfile::new(FORMAT),
    &ParasolidAnnotationProfile,
);

/// The per-stream label attribute and GROUP identities carry.
const STREAM_LABEL: &str = "stream";

/// Decode one transmit file.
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
    let (mut attributes, mut losses) = preamble_metadata(&opened.preamble);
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
    let mut bare_stopped = false;
    let (stream, source_stream) = if opened.form == StreamForm::Text {
        text_stream = text::read(ctx, opened.stored)?;
        losses.extend(text_losses(&text_stream));
        (text_stream.binary.window(), stored)
    } else if opened.bare {
        bare_stream = bare::read(stored)?;
        ctx.retain_bytes(
            u64_from_index(bare_stream.binary.len()),
            "retain the neutral-binary form of a bare-binary XT stream",
        )?;
        if let Some(stop) = bare_stream.stop {
            bare_stopped = true;
            losses.extend(stop_losses(
                XtLossCode::SourceBareStreamUnframed,
                "bare-binary",
                stream_start + stop.offset,
                stop.reason,
            ));
        }
        (&bare_stream.binary[..], &bare_stream.binary[..])
    } else {
        (stored, stored)
    };
    losses.extend(layer_losses);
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
                && !bare_stopped
                && !cadmpeg_parasolid::xt::stream::holds_no_node(stream)
            {
                losses.push(framed_without_carriers());
            }
            state_root(ctx, &mut ir)?;
            let mut source_fidelity = SourceFidelity::new(decode_digest);
            commit_given_up(
                ctx,
                &mut ir,
                &mut source_fidelity,
                refused.given_up,
                &mut losses,
            )?;
            return Ok(self::decoded(ctx, ir, source_fidelity, losses, false));
        }
    };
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
    for (id, classes) in std::mem::take(&mut decoded.untyped) {
        if source_fidelity.retained_record(id.as_str()).is_some() {
            source_fidelity.mark_untyped(id.as_str(), classes)?;
        }
    }
    source_fidelity
        .annotations
        .append(std::mem::take(&mut host.attribute_annotations).build())?;
    commit_given_up(
        ctx,
        &mut decoded.ir,
        &mut source_fidelity,
        given_up,
        &mut losses,
    )?;
    losses.extend(decoded.losses.primary.iter().filter_map(xt_loss));
    losses.extend(decoded.projection_issues.iter().map(project_issue_loss));
    losses.extend(decoded.losses.native.iter().filter_map(xt_loss));
    losses.extend(decoded.losses.transfer.iter().filter_map(xt_loss));
    losses.append(&mut host.notes);
    losses.extend(completion_losses(&decoded.ir, &decoded.stats));
    let model = &decoded.ir.geometry;
    let transferred =
        !(model.surfaces.is_empty() && model.points.is_empty() && model.faces.is_empty());
    if !transferred && !bare_stopped {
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

/// The loss of a stream whose nodes frame but decode no carriers.
fn framed_without_carriers() -> LossNote {
    XtLossCode::GeometryFramedWithoutCarriers
        .note("the transmit stream framed but its nodes decoded no surfaces, points, or faces")
}

/// Commits each given-up part once: a record that two refusals name is one
/// part.
fn commit_given_up(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut committed = BTreeSet::new();
    for part in given_up {
        if committed.insert(part.id().clone()) {
            losses.push(part.commit(ctx, ir, source_fidelity)?);
        }
    }
    Ok(())
}

/// The decode result of one transmit file.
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

/// States the root definition of the file: the one the assembly pass states
/// for its root occurrences, which owns every body no part definition owns.
fn state_root(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    let id = PROFILES
        .identity
        .scope(XtScopeRole::Stream(0))?
        .id_from_display_kind(PROFILES.identity.kind(XtIdentityKind::Part), "root")?;
    if let Some(root) =
        ir.state_root_definition(ctx, id, cadmpeg_ir::products::ExternalDocument::default())?
    {
        let root = root.id.clone();
        ir.display_unresolved_meshes(&root);
    }
    Ok(())
}

/// The transmit-file host state one shared XT decode reads.
struct XtFileHost<'s> {
    /// The stream bytes as the file stores them, in either form.
    source_stream: &'s [u8],
    /// Whether an unknown record already retains [`Self::source_stream`].
    source_stream_retained: bool,
    /// Entity count already charged against the decode budget.
    admitted_entities: u64,
    /// Source metadata the driver attaches to the decoded document.
    source_meta: SourceMeta,
    /// Loss notes the host passes produce.
    notes: Vec<LossNote>,
    /// Owned attribute facts of the stream.
    attributes: Vec<StreamAttributes>,
    /// GROUP records the transfer retains as source attributes.
    groups: Vec<StreamGroups>,
    /// Source annotations of the attribute rows.
    attribute_annotations: AnnotationBuilder,
    /// Part records of the stream.
    assemblies: Vec<StreamAssembly>,
}

impl XtFileHost<'_> {
    /// The per-stream labels of the attribute and GROUP identities.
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

    fn retained_stream_classes(&self) -> &'static [cadmpeg_core::decode::ArenaClass] {
        &[cadmpeg_core::decode::ArenaClass::Model]
    }

    fn retain_stream_data(
        &mut self,
        ctx: &DecodeContext<'_>,
        _stream_index: usize,
        _stream: &XtStream<'_>,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        // The file stores one stream, so one record retains its bytes.
        if unknown.data().is_some() || self.source_stream_retained {
            return Ok(());
        }
        ctx.retain_bytes(
            u64_from_index(self.source_stream.len()),
            "retain XT transmit stream bytes",
        )?;
        unknown.retain_data(self.source_stream.to_vec());
        self.source_stream_retained = true;
        Ok(())
    }
}

/// The losses of a `form` stream that stops at `file_byte`, before its
/// terminator.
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

/// The losses of one text stream read: where it stopped before its
/// terminator, and the token readings that apply an assumed encoding.
fn text_losses(stream: &TextStream<'_>) -> Vec<LossNote> {
    let mut losses = stream.stop.map_or_else(Vec::new, |stop| {
        stop_losses(
            XtLossCode::SourceTextStreamStopped,
            "text",
            stop.offset,
            stop.reason,
        )
    });
    let assumed = stream.assumed;
    if assumed.any() {
        losses.push(XtLossCode::KernelTextReadingAssumed.note(format!(
            "the text stream reads {} variable-field transmit flag(s) as decimals, {} \
             declaration(s) of node types absent from the base schema with string names, and \
             {} interval, Hvec, or box value(s) whose leading null token states null reals",
            assumed.transmit_flags, assumed.new_types, assumed.null_composites
        )));
    }
    losses
}
