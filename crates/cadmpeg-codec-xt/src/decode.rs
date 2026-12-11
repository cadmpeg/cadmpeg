// SPDX-License-Identifier: Apache-2.0
//! Decode of standalone transmit files through the shared XT driver.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, SourceFidelity};
use cadmpeg_parasolid::records::primary::bare::{neutral_from_bare, BareRead};
use cadmpeg_parasolid::records::text::{self, TextStopReason, TextStream};
use cadmpeg_parasolid::xt::attribute::AttributeUnresolved;
use cadmpeg_parasolid::xt::driver::{XtHost, XtHostHooks, XtSelection};
use cadmpeg_parasolid::xt::file::{TransmitFile, TransmitFileForm};
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdentityKind, XtProfiles, XtScopeRole,
};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::stream::{read as read_transmit_header, TransmitForm};
use cadmpeg_parasolid::xt::transfer::assembly::{attach_assembly, stream_assembly, StreamAssembly};
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes, StreamAttributes,
};
use cadmpeg_parasolid::xt::transfer::extras::primary_extras;
use cadmpeg_parasolid::xt::transfer::group::{attach_groups, stream_groups, StreamGroups};
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;

use crate::detect::{preamble, preamble_attributes, preamble_losses};
use crate::dialect::{self, StreamForm, STREAM_CARRIER};
use crate::loss::{assembly_loss, completion_losses, project_issue_loss, xt_loss, XtLossCode};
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
    let preamble = preamble(root.window())?;
    let stored = dialect::stream_view(root, preamble.stream_start).unread();
    let bare = neutral_from_bare(stored)?;
    if let BareRead::Neutral(neutral) = &bare {
        ctx.retain_bytes(
            u64_from_index(neutral.len()),
            "retain the neutral-binary form of a bare-binary XT stream",
        )?;
    }
    let source_stream = match &bare {
        BareRead::Neutral(neutral) => neutral.as_slice(),
        BareRead::Unframed { offset } if preamble.form == TransmitFileForm::Binary => {
            return unframed_bare(ctx, &preamble, decode_digest, *offset);
        }
        BareRead::NotBare | BareRead::Unframed { .. } => stored,
    };
    let form = dialect::stream_form(&preamble, source_stream);
    if form == StreamForm::Unknown {
        let (layers, _) = dialect::layers(form, source_stream);
        return Err(CodecError::UnsupportedDialect {
            dialects: Box::new(layers),
            message: "the transmit-file preamble names no stream form and the stream opens \
                      with no neutral-binary transmit header"
                .to_owned(),
        });
    }
    let mut losses = preamble_losses(&preamble);
    let text_header;
    let text_stream;
    let stream: &[u8] = match form {
        StreamForm::Text if ctx.container_only() => {
            text_header = dialect::text_binary_header(root, preamble.stream_start);
            &text_header
        }
        StreamForm::Text => {
            text_stream = text::read(ctx, dialect::stream_view(root, preamble.stream_start))?;
            losses.extend(text_losses(&text_stream));
            text_stream.binary.window()
        }
        StreamForm::Binary { .. } | StreamForm::Unknown => source_stream,
    };
    let (layers, layer_losses) = dialect::layers(form, stream);
    losses.extend(layer_losses);
    let mut attributes = preamble_attributes(&preamble);
    if let Some(header) = read_transmit_header(stream, TransmitForm::Transmit) {
        attributes.insert(
            "transmit_description".to_owned(),
            String::from_utf8_lossy(header.description).into_owned(),
        );
    }
    if let Some(schema) = dialect::stream_schema(stream) {
        attributes.insert("parasolid_schema".to_owned(), schema.to_string());
    }
    let source_meta = SourceMeta::classified(
        layers,
        cadmpeg_core::text::named_entries("the transmit-file preamble", attributes)?,
    );
    if ctx.container_only() {
        return Ok(decoded(
            ctx,
            CadIr::decoded(source_meta),
            SourceFidelity::new(decode_digest),
            losses,
            false,
        ));
    }
    let streams = [XtStream {
        bytes: stream,
        origin: XtOrigin {
            carrier: Carrier::new(STREAM_CARRIER.to_owned()),
            offset: preamble.stream_start,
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
    if !transferred {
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

/// The decode result of a declared binary stream whose bare-binary node
/// sequence does not convert to the neutral-binary form: the preamble
/// metadata, and no nodes.
fn unframed_bare(
    ctx: &DecodeContext<'_>,
    preamble: &TransmitFile<'_>,
    decode_digest: Sha256Digest,
    offset: usize,
) -> Result<Decoded, CodecError> {
    let form = StreamForm::Binary { declared: true };
    let mut losses = preamble_losses(preamble);
    let (layers, layer_losses) = dialect::layers(form, &[]);
    losses.extend(layer_losses);
    losses.push(XtLossCode::SourceBareStreamUnframed.note(format!(
        "the bare-binary stream does not convert to the neutral-binary form at file byte {}: \
         its node sequence does not frame to the terminator with the field lists its schema \
         token selects; the nodes are not transferred",
        preamble.stream_start + offset
    )));
    let source_meta = SourceMeta::classified(
        layers,
        cadmpeg_core::text::named_entries(
            "the transmit-file preamble",
            preamble_attributes(preamble),
        )?,
    );
    Ok(decoded(
        ctx,
        CadIr::decoded(source_meta),
        SourceFidelity::new(decode_digest),
        losses,
        false,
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
    fn select_streams(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _parsed: &ParsedStreams<'_>,
        _body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    ) -> Result<Option<XtSelection>, CodecError> {
        Ok(None)
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(self.source_meta.clone())
    }

    fn admit_entities(&mut self, ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<(), CodecError> {
        ctx.admit_entities(
            u64_from_index(ir.model.entity_count()),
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
            let extras = primary_extras(stream.source);
            if !extras.groups.is_empty() {
                self.groups
                    .push(stream_groups(&stream.graph, index, &extras));
            }
            self.attributes
                .push(stream_attributes(&stream.graph, stream.source, index)?);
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
                .push(XtLossCode::MetadataAttributeUnresolved.note(attribute_fact_message(fact)));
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

/// The loss message of one unresolved attribute fact.
fn attribute_fact_message(fact: &AttributeUnresolved) -> String {
    match fact {
        AttributeUnresolved::DefinitionRefused { offset } => format!(
            "type-80 attribute declaration at stream byte {offset} resolves no class; its \
             attributes are not transferred"
        ),
        AttributeUnresolved::InstanceRefused { offset, .. } => format!(
            "type-81 attribute record at stream byte {offset} resolves no instance; its \
             attribute row is not transferred"
        ),
        AttributeUnresolved::ClassUnresolved {
            instance_offset,
            definition_xmt,
        } => format!(
            "type-81 attribute record at stream byte {instance_offset} names definition XMT \
             {definition_xmt}, which no unique type-80 declaration states; the attribute row \
             is not transferred"
        ),
        AttributeUnresolved::ValueUnresolved {
            instance_offset,
            field_ordinal,
            reference,
        } => format!(
            "type-81 attribute record at stream byte {instance_offset} field {field_ordinal} \
             names value reference {reference}, which no unique declared-family value record \
             states; the field is not transferred"
        ),
        AttributeUnresolved::FieldNamesUnresolved {
            definition_offset,
            field_names_xmt,
        } => format!(
            "type-80 attribute declaration at stream byte {definition_offset} field-name list \
             {field_names_xmt} does not resolve; its declared field names are not transferred"
        ),
        AttributeUnresolved::ListUnresolved { offset, list_xmt } => format!(
            "topology attribute list {list_xmt} at stream byte {offset} reaches a type-81 \
             record that did not decode or has no resolved class; the list's attributes are \
             not all transferred"
        ),
        AttributeUnresolved::OwnerFlagExtentUnresolved { offset } => format!(
            "type-80 attribute declaration at stream byte {offset} states no owner-flag extent \
             that its instances support; the declaration keeps the extended layout"
        ),
    }
}

/// The losses of one text stream read: where it stopped before its
/// terminator, and the token readings that apply an assumed encoding.
fn text_losses(stream: &TextStream<'_>) -> Vec<LossNote> {
    let mut losses = Vec::new();
    if let Some(stop) = stream.stop {
        let reason = match stop.reason {
            TextStopReason::UnestablishedBase { base } => {
                losses.push(XtLossCode::KernelSchemaBaseUnestablished.note(format!(
                    "the text stream declares schema base {base}, which has no established \
                     field lists; its node tokens from file byte {} on are not read",
                    stop.offset
                )));
                "the declared schema base has no established field lists"
            }
            TextStopReason::Header => "its header tokens frame no transmit header",
            TextStopReason::NotPrimary => "its header names no partition or transmit node sequence",
            TextStopReason::InvalidToken => "a token is not a value of its field type",
            TextStopReason::InvalidKind => "a node type is outside the declared range",
            TextStopReason::InvalidDefinition => "a first-use declaration does not frame",
            TextStopReason::UnsupportedField => "a field type has no established instance encoding",
            TextStopReason::Truncated => "the stream ends before the terminator",
        };
        losses.push(XtLossCode::SourceTextStreamStopped.note(format!(
            "the text stream stops at file byte {}: {reason}; the nodes from there on are not \
             transferred",
            stop.offset
        )));
    }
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
