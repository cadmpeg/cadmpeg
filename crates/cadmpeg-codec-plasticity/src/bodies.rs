// SPDX-License-Identifier: Apache-2.0
//! Embedded Parasolid transmit-stream decoding for Plasticity items.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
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
use cadmpeg_parasolid::xt::emitted::project::site::BoundaryCompletion;
use cadmpeg_parasolid::xt::emitted::project::EdgeAdmission;
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, XtIdScope, XtIdentityKind, XtIdentityProfile, XtProfiles,
    XtScopeRole,
};
use cadmpeg_parasolid::xt::issue::{completion_losses, XtCompletionLoss};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::policy::{
    EmittedProjectionHost, IdentityCandidate, ParasolidProjectionPolicy, XtExactness, XtKeySources,
    XtProjectionSite,
};
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes, StreamAttributes,
};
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

struct CompletionPolicy<'p>(ParasolidProjectionPolicy<'p>);

impl EmittedProjectionHost for CompletionPolicy<'_> {
    fn profiles(&self) -> XtProfiles<'_> {
        self.0.profiles()
    }

    fn identity_key(
        &self,
        site: XtProjectionSite,
        candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        if candidate.composite.is_some() {
            return XtKeySources::Composite;
        }
        self.0.identity_key(site, candidate)
    }

    fn annotation_label(&self, site: XtProjectionSite) -> Option<&'static str> {
        self.0.annotation_label(site)
    }

    fn annotation_exactness(&self, site: XtProjectionSite) -> Option<XtExactness> {
        self.0.annotation_exactness(site)
    }

    fn annotation_fields(&self, site: XtProjectionSite) -> &'static [(&'static str, XtExactness)] {
        self.0.annotation_fields(site)
    }
}

struct Admission<'a, 'ctx>(&'a DecodeContext<'ctx>);

impl EdgeAdmission for Admission<'_, '_> {
    fn admit_entity(&mut self) -> Result<(), CodecError> {
        self.0.charge_entities(1, "admit Plasticity B-rep entity")?;
        Ok(())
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
        if unknown.data().is_some() || self.retained {
            return Ok(());
        }
        ctx.retain_bytes(
            u64_from_index(stream.bytes.len()),
            "retain Plasticity Parasolid transmit bytes",
        )?;
        unknown.retain_data(stream.bytes.to_vec());
        self.retained = true;
        Ok(())
    }

    fn stream_name(&self, _stream_index: usize, _stream: &XtStream<'_>) -> Option<StreamName> {
        Some(self.name.clone())
    }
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
            outcome.failed_items += 1;
            continue;
        };
        if bv.buffer != 0 {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} bufferView {bv_idx} references unsupported buffer {}",
                bv.buffer
            )));
            outcome.failed_items += 1;
            continue;
        }
        let Some(end) = bv.byte_offset.checked_add(bv.byte_length) else {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} bufferView {bv_idx} overflows usize"
            )));
            outcome.failed_items += 1;
            continue;
        };
        let Some(payload) = bin_bytes.get(bv.byte_offset..end) else {
            losses.push(PlasticityLossCode::BodyUnreadable.note(format!(
                "item {item_idx} bufferView {bv_idx} ({}..{end}) exceeds BIN length {}",
                bv.byte_offset,
                bin_bytes.len()
            )));
            outcome.failed_items += 1;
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
                outcome.decoded_items += 1;
                outcome.bodies_by_item.insert(item_idx, body_ids);
            }
            Ok(None) => {
                outcome.failed_items += 1;
            }
            Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                losses.push(
                    PlasticityLossCode::BodyScanCapped
                        .note(format!("item {item_idx} stopped at decode limit: {error}")),
                );
                outcome.failed_items += 1;
                break;
            }
            Err(error) => {
                losses.push(
                    PlasticityLossCode::BodyUnreadable
                        .note(format!("item {item_idx} failed Parasolid decode: {error}")),
                );
                outcome.failed_items += 1;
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

    outcome.transferred = !ir.geometry.bodies.is_empty()
        || !ir.geometry.faces.is_empty()
        || !ir.geometry.surfaces.is_empty()
        || !ir.geometry.points.is_empty();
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
                "item {item_idx}: Parasolid user-field trailer ({} word(s) per node) contains nonzero bytes not transferred",
                s.user_field_words
            )));
        }
    }
    let payload = stripped.as_ref().map_or(payload, |s| s.bytes.as_slice());
    match PrimaryRecords::read(payload) {
        Ok(Some(records)) if records.is_terminated() => {}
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

    let completion = cadmpeg_parasolid::xt::emitted::project::site::complete_boundaries(
        ctx,
        None,
        &mut decoded,
        &CompletionPolicy(ParasolidProjectionPolicy::new(profiles)),
        &name,
        &mut Admission(ctx),
    )?;
    let orders = cadmpeg_parasolid::xt::carrier::blend::state_blend_supports_in_rail_order(
        ctx,
        &mut decoded.ir,
        &decoded.completed_rail_orders,
    )?;
    decoded.stats.unconfirmed_pcurves = orders.unconfirmed_pcurves;
    cadmpeg_parasolid::xt::project::retain_live_annotations(
        &decoded.ir,
        &decoded.unknowns,
        &mut decoded.annotations,
    );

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
        .chain(&facts.native)
        .chain(&facts.transfer)
    {
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {fact}")));
    }
    for issue in &decoded.projection_issues {
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {issue}")));
    }
    for loss in completion_losses(&decoded.ir, &decoded.stats) {
        let text = match loss {
            XtCompletionLoss::PhasesBounded(t)
            | XtCompletionLoss::LanesUnresolved(t)
            | XtCompletionLoss::IntersectionsRejected(t) => t,
        };
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {text}")));
    }
    for text in completion_messages(completion) {
        losses.push(PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {text}")));
    }
    for fact in &host.unresolved_attributes {
        losses.push(
            PlasticityLossCode::BodyPartial.note(format!("item {item_idx}: {}", fact.message())),
        );
    }

    let geometry = &mut decoded.ir.geometry;
    let body_ids = geometry.bodies.iter().map(|b| b.id.clone()).collect();
    ir.geometry.bodies.append(&mut geometry.bodies);
    ir.geometry.regions.append(&mut geometry.regions);
    ir.geometry.shells.append(&mut geometry.shells);
    ir.geometry.faces.append(&mut geometry.faces);
    ir.geometry.loops.append(&mut geometry.loops);
    ir.geometry.coedges.append(&mut geometry.coedges);
    ir.geometry.edges.append(&mut geometry.edges);
    ir.geometry.vertices.append(&mut geometry.vertices);
    ir.geometry.points.append(&mut geometry.points);
    ir.geometry.surfaces.append(&mut geometry.surfaces);
    ir.geometry
        .procedural_surfaces
        .append(&mut geometry.procedural_surfaces);
    ir.geometry.curves.append(&mut geometry.curves);
    ir.geometry
        .procedural_curves
        .append(&mut geometry.procedural_curves);
    ir.geometry.pcurves.append(&mut geometry.pcurves);
    ir.geometry.subds.append(&mut geometry.subds);
    ir.model.attributes.append(&mut decoded.ir.model.attributes);
    unknowns.extend(decoded.unknowns);
    source_fidelity.annotations.append(decoded.annotations)?;
    Ok(Some(body_ids))
}

fn completion_messages(completion: BoundaryCompletion) -> Vec<String> {
    let mut messages = Vec::new();
    if completion.refined > 0 {
        messages.push(format!(
            "{} surface-intersection chart(s) carry a cubic cache refined onto the intersection of their supports",
            completion.refined
        ));
    }
    messages.extend(completion.blends.issues.iter().map(ToString::to_string));
    if completion.blends.dropped.support > 0 {
        messages.push(format!(
            "{} intersection support pcurve(s) on a newly cached blend do not move to the cache parameters and are removed",
            completion.blends.dropped.support
        ));
    }
    if completion.blends.dropped.coedges > 0 {
        messages.push(format!(
            "{} coedge(s) of a face on a newly cached blend give up a pcurve that does not move to the cache parameters by inversion of the edge curve",
            completion.blends.dropped.coedges
        ));
    }
    if completion.fitted > 0 {
        messages.push(format!(
            "{} surface-parameter curve(s) carry a fitted cubic cache within {} mm",
            completion.fitted,
            cadmpeg_parasolid::xt::emitted::fit::FIT_TOLERANCE_MM
        ));
    }
    messages.extend(completion.derived.refusals);
    messages
}
