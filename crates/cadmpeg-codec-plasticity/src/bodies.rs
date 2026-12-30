// SPDX-License-Identifier: Apache-2.0
//! Embedded Parasolid transmit-stream decoding for Plasticity items.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{AnnotationBuilder, SourceFidelity, StreamName};
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::stream;
use cadmpeg_parasolid::stream::{description_kind, holds_no_node, DescriptionKind, TransmitForm};
use cadmpeg_parasolid::xt::attribute::{attribute_facts_with_primary, AttributeUnresolved};
use cadmpeg_parasolid::xt::driver::{XtHost, XtHostHooks};
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, XtIdScope, XtIdentityKind, XtIdentityProfile, XtProfiles,
    XtScopeRole,
};
use cadmpeg_parasolid::xt::issue::{completion_losses, XtCompletionLoss};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes, StreamAttributes,
};
use cadmpeg_parasolid::xt::XtDecode;
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::{find_schema_token, Carrier, OwnedSchemaToken};

use crate::loss::PlasticityLossCode;
use crate::manifest::Manifest;

pub(crate) struct ItemBodyOutcome {
    pub(crate) bodies_by_item: BTreeMap<usize, Vec<BodyId>>,
    pub(crate) schema_streams: Vec<(OwnedSchemaToken, Carrier)>,
    pub(crate) decoded_items: usize,
    pub(crate) failed_items: usize,
    pub(crate) transferred: bool,
}

struct PlasticityIdentity {
    scope: String,
}

impl XtIdentityProfile for PlasticityIdentity {
    fn format(&self) -> &'static str {
        crate::dialect::registry_ids::FORMAT
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        match kind {
            XtIdentityKind::NurbsPcurve => "nurbs-pcurve",
            other => other.parasolid_name(),
        }
    }

    fn scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        XtIdScope::new(crate::dialect::registry_ids::FORMAT, &self.scope)
    }

    fn stream_name(&self, _ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        StreamName::try_from(format!(
            "{}:{}:{kind_label}",
            crate::dialect::registry_ids::FORMAT,
            self.scope
        ))
        .map_err(CodecError::malformed)
    }
}

struct ItemHost {
    name: StreamName,
    scope: String,
    admitted_entities: u64,
    retained: bool,
    attributes: Vec<StreamAttributes>,
    unresolved_attributes: Vec<AttributeUnresolved>,
    fallback_meta: SourceMeta,
}

impl XtHostHooks for ItemHost {
    fn completes_boundaries(&self) -> bool {
        true
    }

    fn ring_partners(&self) -> cadmpeg_parasolid::xt::project::RingPartners {
        cadmpeg_parasolid::xt::project::RingPartners::Required
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(self.fallback_meta.clone())
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (
            &mut self.admitted_entities,
            "admit Plasticity Parasolid entities",
        )
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        let stream = parsed.stream(0);
        let facts = attribute_facts_with_primary(stream.source, parsed.primary(0))?;
        self.attributes
            .push(stream_attributes(&stream.graph, 0, facts));
        Ok(())
    }

    fn apply_body_selection(&mut self, _ir: &mut CadIr) -> Result<(), CodecError> {
        Ok(())
    }

    fn attach_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        let identity = PlasticityIdentity {
            scope: self.scope.clone(),
        };
        let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
        let labels = BTreeMap::from([(0, self.scope.clone())]);
        let unresolved = attach_attributes(
            ir,
            annotations,
            profiles,
            &labels,
            std::mem::take(&mut self.attributes),
            &BTreeMap::new(),
        )?;
        self.unresolved_attributes
            .extend(unresolved.into_iter().map(|(_, fact)| fact));
        Ok(())
    }

    fn retain_stream_data(
        &mut self,
        ctx: &DecodeContext<'_>,
        _stream_index: usize,
        stream: &XtStream<'_>,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        XtDecode::retain_stream_once(
            ctx,
            &mut self.retained,
            stream.bytes,
            "retain Plasticity Parasolid transmit bytes",
            unknown,
        )
    }

    fn stream_name(&self, _stream_index: usize, _stream: &XtStream<'_>) -> Option<StreamName> {
        Some(self.name.clone())
    }
}

fn inc_item_count(count: &mut usize) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("Plasticity item count overflow"))?;
    Ok(())
}

pub(crate) fn decode_items(
    ctx: &DecodeContext<'_>,
    manifest: &Manifest,
    bin: Option<&[u8]>,
    fallback_meta: &SourceMeta,
    ir: &mut CadIr,
    source_fidelity: &mut SourceFidelity,
    losses: &mut Vec<LossNote>,
) -> Result<ItemBodyOutcome, CodecError> {
    let mut outcome = ItemBodyOutcome {
        bodies_by_item: BTreeMap::new(),
        schema_streams: Vec::new(),
        decoded_items: 0,
        failed_items: 0,
        transferred: false,
    };
    let Some(bin_bytes) = bin else {
        if !manifest.items.is_empty() {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "manifest lists {} item(s) but container has no BIN chunk",
                manifest.items.len()
            )));
            outcome.failed_items = manifest.items.len();
        }
        return Ok(outcome);
    };

    let mut unknowns = Vec::new();
    let mut given_up = Vec::new();

    for (item_idx, item) in manifest.items.iter().enumerate() {
        let Some(bv_idx) = item.buffer_view else {
            continue;
        };
        let Some(bv) = manifest.buffer_views.get(bv_idx) else {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} references out-of-range bufferView {bv_idx}"
            )));
            inc_item_count(&mut outcome.failed_items)?;
            continue;
        };
        if bv.buffer != 0 {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} bufferView {bv_idx} references unsupported buffer {}",
                bv.buffer
            )));
            inc_item_count(&mut outcome.failed_items)?;
            continue;
        }
        let Some(end) = bv.byte_offset.checked_add(bv.byte_length) else {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} bufferView {bv_idx} overflows usize"
            )));
            inc_item_count(&mut outcome.failed_items)?;
            continue;
        };
        let Some(payload) = bin_bytes.get(bv.byte_offset..end) else {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} bufferView {bv_idx} ({}..{end}) exceeds BIN length {}",
                bv.byte_offset,
                bin_bytes.len()
            )));
            inc_item_count(&mut outcome.failed_items)?;
            continue;
        };
        let scope = match item.stable_id {
            Some(stable_id) => format!("i{item_idx}s{stable_id}"),
            None => format!("i{item_idx}"),
        };
        let carrier_label = format!("bin@{}+{}", bv.byte_offset, bv.byte_length);
        if let Some(tok) = find_schema_token(&payload[..payload.len().min(256)]) {
            outcome.schema_streams.push((
                OwnedSchemaToken::from(tok),
                Carrier::new(carrier_label.clone()),
            ));
        }
        let mut sink = ItemDecodeSink {
            ir,
            source_fidelity,
            unknowns: &mut unknowns,
            given_up: &mut given_up,
            losses,
        };
        let env = ItemDecodeEnv {
            ctx,
            item_idx,
            scope: &scope,
            carrier_label: &carrier_label,
            payload,
            fallback_meta,
        };
        match decode_one_item(&env, &mut sink) {
            Ok(Some(body_ids)) => {
                inc_item_count(&mut outcome.decoded_items)?;
                outcome.bodies_by_item.insert(item_idx, body_ids);
            }
            Ok(None) => {
                inc_item_count(&mut outcome.failed_items)?;
            }
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                losses.push(
                    PlasticityLossCode::BodyScanCapped
                        .note(format!("item {item_idx} stopped at decode limit: {error}")),
                );
                inc_item_count(&mut outcome.failed_items)?;
                break;
            }
            Err(error) => {
                losses.push(
                    PlasticityLossCode::BodyUnreadable
                        .note(format!("item {item_idx} failed Parasolid decode: {error}")),
                );
                inc_item_count(&mut outcome.failed_items)?;
            }
        }
    }

    if !unknowns.is_empty() {
        source_fidelity.attach_native_unknown_records(
            ir,
            crate::dialect::registry_ids::FORMAT,
            unknowns,
            ctx,
        )?;
    }
    if !given_up.is_empty() {
        GivenUpPart::commit_all(given_up, ctx, ir, source_fidelity, losses)?;
    }

    outcome.transferred = ir.has_transferred_geometry() || !ir.geometry.bodies.is_empty();
    Ok(outcome)
}

struct ItemDecodeEnv<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    item_idx: usize,
    scope: &'a str,
    carrier_label: &'a str,
    payload: &'a [u8],
    fallback_meta: &'a SourceMeta,
}

struct ItemDecodeSink<'a> {
    ir: &'a mut CadIr,
    source_fidelity: &'a mut SourceFidelity,
    unknowns: &'a mut Vec<UnknownRecord>,
    given_up: &'a mut Vec<GivenUpPart>,
    losses: &'a mut Vec<LossNote>,
}

fn decode_one_item(
    env: &ItemDecodeEnv<'_, '_>,
    sink: &mut ItemDecodeSink<'_>,
) -> Result<Option<Vec<BodyId>>, CodecError> {
    let ctx = env.ctx;
    let item_idx = env.item_idx;
    let scope = env.scope;
    let carrier_label = env.carrier_label;
    let payload = env.payload;
    let fallback_meta = env.fallback_meta;
    let ir = &mut *sink.ir;
    let source_fidelity = &mut *sink.source_fidelity;
    let unknowns = &mut *sink.unknowns;
    let given_up = &mut *sink.given_up;
    let losses = &mut *sink.losses;
    if !payload.starts_with(b"PS") {
        losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
            "item {item_idx} payload lacks a Parasolid binary transmit header"
        )));
        return Ok(None);
    }
    let Some(header) = stream::read(payload, TransmitForm::Transmit) else {
        losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
            "item {item_idx} Parasolid transmit header is incomplete or malformed"
        )));
        return Ok(None);
    };
    let kind = match description_kind(header.description) {
        DescriptionKind::Partition => XtKind::Partition,
        DescriptionKind::Plain => XtKind::Plain,
        DescriptionKind::Mesh | DescriptionKind::Deltas | DescriptionKind::Unresolved => {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} Parasolid stream kind is not a plain or partition transmit stream"
            )));
            return Ok(None);
        }
    };
    let stripped = cadmpeg_parasolid::records::primary::strip_user_fields(payload)?;
    if let Some(ref s) = stripped {
        if s.any_nonzero {
            losses.push(PlasticityLossCode::BodyPartial.note(format!(
                "item {item_idx}: {}",
                cadmpeg_parasolid::records::PrimaryReadLosses::user_field_clause(
                    s.user_field_words
                )
            )));
        }
    }
    let payload = stripped.as_ref().map_or(payload, |s| s.bytes.as_slice());
    let mut reported_stop = false;
    match PrimaryRecords::read(payload) {
        Ok(Some(records)) if records.is_terminated() => {}
        Ok(Some(records)) if !records.records().is_empty() => {
            reported_stop = true;
            losses.push(PlasticityLossCode::BodyPartial.note(format!(
                "item {item_idx}: {}",
                records.unread_losses().stop_clause()
            )));
        }
        Ok(Some(_) | None) => {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx}: Parasolid node sequence does not frame to its terminator"
            )));
            return Ok(None);
        }
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx}: Parasolid node sequence failed to frame: {error}"
            )));
            return Ok(None);
        }
    }
    if holds_no_node(payload) {
        return Ok(Some(Vec::new()));
    }

    let name = StreamName::try_from(format!(
        "{}:{scope}:parasolid",
        crate::dialect::registry_ids::FORMAT
    ))
    .map_err(CodecError::malformed)?;
    let identity = PlasticityIdentity {
        scope: scope.to_owned(),
    };
    let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
    let streams = [XtStream {
        bytes: payload,
        origin: XtOrigin {
            carrier: Carrier::new(carrier_label.to_owned()),
            offset: 0,
            compressed: false,
        },
        kind,
        schema: None,
        mesh_file: None,
    }];
    let mut host = ItemHost {
        name: name.clone(),
        scope: scope.to_owned(),
        admitted_entities: 0,
        retained: false,
        attributes: Vec::new(),
        unresolved_attributes: Vec::new(),
        fallback_meta: fallback_meta.clone(),
    };
    let mut xt_host = XtHost {
        profiles,
        stream_base: 0,
        container_stream: StreamHandle::new(name.clone()),
        codec_format: cadmpeg_ir::codec_id!("plasticity"),
        part_codec: crate::dialect::registry_ids::FORMAT,
        profile: &ParasolidFixedLayout,
        hooks: &mut host,
    };

    let mut decoded = match cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host) {
        Ok(Ok(decoded)) => decoded,
        Ok(Err(refused)) => {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx}: Parasolid decode refused the stream"
            )));
            given_up.extend(refused.given_up);
            return Ok(None);
        }
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(
                PlasticityLossCode::BodyUnreadable
                    .note(format!("item {item_idx}: Parasolid decode failed: {error}")),
            );
            return Ok(None);
        }
    };

    let (carrier_losses, completion_messages) = decoded.complete_embedded_boundaries(
        ctx,
        profiles,
        &name,
        "admit Plasticity B-rep entity",
        &cadmpeg_ir::identity_namespace!("plasticity", "brep", "torus-sheet"),
        |loss| PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {loss}")),
    )?;
    losses.extend(carrier_losses);

    let mut local_given_up = std::mem::take(&mut decoded.given_up);
    losses.extend(decoded.give_up_parts(
        ctx,
        |index| streams.get(index).map(|s| s.bytes),
        |fact| PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {fact}")),
        &mut local_given_up,
    )?);
    given_up.extend(local_given_up);

    let facts = &decoded.losses;
    for fact in facts
        .primary
        .iter()
        .filter(|fact| {
            !(reported_stop
                && matches!(
                    fact,
                    cadmpeg_parasolid::xt::issue::XtLoss::PrimaryFramingStopped { .. }
                ))
        })
        .chain(&facts.native)
        .chain(&facts.transfer)
    {
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {fact}")));
    }
    for issue in &decoded.projection_issues {
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {issue}")));
    }
    for loss in completion_losses(&decoded.ir, &decoded.stats) {
        let text = XtCompletionLoss::into_message(loss);
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {text}")));
    }
    for text in completion_messages {
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {text}")));
    }
    for fact in &host.unresolved_attributes {
        losses.push(
            PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {}", fact.message())),
        );
    }

    let body_ids = decoded
        .ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.clone())
        .collect();
    ir.geometry.append(decoded.ir.geometry);
    ir.model.attributes.append(&mut decoded.ir.model.attributes);
    unknowns.extend(decoded.unknowns);
    source_fidelity.annotations.append(decoded.annotations)?;
    Ok(Some(body_ids))
}
