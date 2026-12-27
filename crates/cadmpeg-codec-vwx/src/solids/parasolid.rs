// SPDX-License-Identifier: Apache-2.0
//! Embedded `Parasolid` neutral-binary transmit stream extraction and scaling.
//!
//! `Vectorworks` type-114 solid cache records store a slot table whose section
//! 19 holds a plain neutral-binary `Parasolid` stream beginning directly at
//! `PS\0\0`. The shared `cadmpeg_parasolid` driver decodes streams at one
//! transmit unit per metre (`1000 mm`), whereas `Vectorworks` stores one
//! transmit unit per `10 m` (`10_000 mm`), so decoded geometry and tolerances
//! are scaled by `10.0` before optional rigid placement and merge into the
//! document IR.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::{CadIr, SourceMeta, Topology};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, PcurveId, SurfaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::topology::EdgeCarrier;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{DirectionAboveEpsilon, FinitePoint3, FiniteVector3};
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::unknown::UnknownRecord;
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
use cadmpeg_parasolid::Carrier;

use crate::dialect;
use crate::loss::VwxLossCode;

/// Active slot count in a type-114 solid cache slot table.
const SLOT_COUNT: usize = 14;
/// Byte width of each `(u16 section_id, u32 offset)` slot entry.
const SLOT_ENTRY_BYTES: usize = 6;
/// Header preceding the slot table: `(u16 slot_header, u32 total_size)`.
const SLOT_PREFIX_BYTES: usize = 6;
/// Unused slot marker.
const UNUSED_SLOT: u16 = 0xffff;
/// Section index holding the embedded `Parasolid` neutral-binary transmit stream.
const SECTION_PARASOLID: u16 = 19;
/// Scale factor converting `cadmpeg-parasolid` output (`1000 mm/unit`) to
/// `Vectorworks` document millimetres (`10_000 mm/unit`).
pub(crate) const VWX_XT_UNIT_SCALE: f64 = 10.0;

/// Returns the section-19 `Parasolid` stream slice of a type-114 record, if present.
///
/// `tbl_offset` is measured from the start of the full record (`raw`), not the
/// payload: `0x4e` for format versions `< 203`, `0x56` for `203..210`, and
/// `0x60` for `210..=232`.
pub(crate) fn extract_section_19(raw: &[u8], tbl_offset: usize) -> Option<&[u8]> {
    let table_len = SLOT_COUNT * SLOT_ENTRY_BYTES;
    if tbl_offset < SLOT_PREFIX_BYTES || raw.len() < tbl_offset.checked_add(table_len)? {
        return None;
    }
    let total_size = usize::try_from(View::u32_le_at(raw, tbl_offset - 4)?).ok()?;
    let end_limit = tbl_offset.checked_add(total_size)?;
    if end_limit > raw.len() {
        return None;
    }

    let mut active: [(u16, usize); SLOT_COUNT] = [(UNUSED_SLOT, 0); SLOT_COUNT];
    let mut active_len = 0_usize;
    for slot_idx in 0..SLOT_COUNT {
        let entry_off = tbl_offset + slot_idx * SLOT_ENTRY_BYTES;
        let sec = View::u16_le_at(raw, entry_off)?;
        let rel = usize::try_from(View::u32_le_at(raw, entry_off + 2)?).ok()?;
        if sec != UNUSED_SLOT {
            active[active_len] = (sec, rel);
            active_len += 1;
        }
    }

    for i in 0..active_len {
        let (sec, rel) = active[i];
        if sec != SECTION_PARASOLID {
            continue;
        }
        let start = tbl_offset.checked_add(rel)?;
        let next_rel = active[..active_len]
            .iter()
            .map(|&(_, r)| r)
            .filter(|&r| r > rel)
            .min();
        let end = match next_rel {
            Some(r) => tbl_offset.checked_add(r)?,
            None => end_limit,
        };
        if start <= end && end <= end_limit {
            return Some(&raw[start..end]);
        }
        return None;
    }
    None
}

/// Returns true when a type-114 record contains a section-19 `Parasolid` stream.
pub(crate) fn has_section_19(raw: &[u8], tbl_offset: usize) -> bool {
    extract_section_19(raw, tbl_offset).is_some()
}

struct VwxXtIdentity {
    scope: String,
}

impl XtIdentityProfile for VwxXtIdentity {
    fn format(&self) -> &'static str {
        "vwx"
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        match kind {
            XtIdentityKind::NurbsPcurve => "nurbs-pcurve",
            other => other.parasolid_name(),
        }
    }

    fn scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        XtIdScope::new("vwx", &self.scope)
    }

    fn stream_name(&self, _ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        StreamName::try_from(format!("vwx:{}:{kind_label}", self.scope))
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
        self.0.charge_entities(1, "admit vwx B-rep entity")?;
        Ok(())
    }
}

struct BodyHost {
    name: StreamName,
    scope: String,
    admitted_entities: u64,
    retained: bool,
    attributes: Vec<StreamAttributes>,
    unresolved_attributes: Vec<AttributeUnresolved>,
}

impl XtHostHooks for BodyHost {
    fn completes_boundaries(&self) -> bool {
        true
    }

    fn ring_partners(&self) -> cadmpeg_parasolid::xt::project::RingPartners {
        cadmpeg_parasolid::xt::project::RingPartners::Required
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(SourceMeta::classified(
            dialect::layers(BTreeMap::new()),
            BTreeMap::new(),
        ))
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (&mut self.admitted_entities, "admit vwx Parasolid entities")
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
        let identity = VwxXtIdentity {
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
        for face in &mut ir.geometry.faces {
            if face.name.as_deref() == Some("NONE") {
                face.name = None;
            }
        }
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
            "retain vwx Parasolid transmit bytes",
        )?;
        unknown.retain_data(stream.bytes.to_vec());
        self.retained = true;
        Ok(())
    }

    fn stream_name(&self, _stream_index: usize, _stream: &XtStream<'_>) -> Option<StreamName> {
        Some(self.name.clone())
    }
}

pub(crate) struct DecodedXtBody {
    pub(crate) body_ids: Vec<BodyId>,
}

pub(crate) struct XtDecodeSink<'a> {
    pub(crate) ir: &'a mut CadIr,
    pub(crate) source_fidelity: &'a mut SourceFidelity,
    pub(crate) unknowns: &'a mut Vec<UnknownRecord>,
    pub(crate) given_up: &'a mut Vec<GivenUpPart>,
    pub(crate) losses: &'a mut Vec<LossNote>,
}

/// Decodes one embedded `Parasolid` transmit stream, scales it by
/// [`VWX_XT_UNIT_SCALE`], applies `placement`, and appends its geometry into
/// `sink.ir`.
pub(crate) fn decode_xt_stream(
    ctx: &DecodeContext<'_>,
    scope: &str,
    label: &str,
    ps_bytes: &[u8],
    placement: Option<Transform>,
    sink: &mut XtDecodeSink<'_>,
) -> Result<DecodedXtBody, CodecError> {
    let ir = &mut *sink.ir;
    let source_fidelity = &mut *sink.source_fidelity;
    let unknowns = &mut *sink.unknowns;
    let given_up = &mut *sink.given_up;
    let losses = &mut *sink.losses;
    if !ps_bytes.starts_with(b"PS\x00\x00") {
        losses.push(
            VwxLossCode::SolidBodyUnreadable
                .note(format!("{label}: section 19 does not start with PS magic")),
        );
        return Ok(DecodedXtBody {
            body_ids: Vec::new(),
        });
    }
    let neutral = ps_bytes;
    let Some(header) = stream::read(neutral, TransmitForm::Transmit) else {
        losses.push(
            VwxLossCode::SolidBodyUnreadable
                .note(format!("{label}: neutral Parasolid transmit has no header")),
        );
        return Ok(DecodedXtBody {
            body_ids: Vec::new(),
        });
    };
    let framed = PrimaryRecords::read(neutral)?.is_some_and(|records| records.is_terminated());
    if !framed {
        losses.push(VwxLossCode::SolidBodyUnreadable.note(format!(
            "{label}: Parasolid transmit node sequence does not frame to its terminator"
        )));
        return Ok(DecodedXtBody {
            body_ids: Vec::new(),
        });
    }
    let kind = match description_kind(header.description) {
        DescriptionKind::Partition => XtKind::Partition,
        DescriptionKind::Plain => XtKind::Plain,
        DescriptionKind::Deltas | DescriptionKind::Mesh | DescriptionKind::Unresolved => {
            losses.push(VwxLossCode::SolidBodyUnreadable.note(format!(
                "{label}: unsupported Parasolid transmit description"
            )));
            return Ok(DecodedXtBody {
                body_ids: Vec::new(),
            });
        }
    };

    let stream_name =
        StreamName::try_from(format!("vwx:{scope}")).map_err(CodecError::malformed)?;
    let streams = [XtStream {
        bytes: neutral,
        origin: XtOrigin {
            carrier: Carrier::new(stream_name.as_str().to_owned()),
            offset: 0,
            compressed: false,
        },
        kind,
        schema: None,
        mesh_file: None,
    }];
    let identity = VwxXtIdentity {
        scope: scope.to_owned(),
    };
    let profiles = XtProfiles::new(&identity, &ParasolidAnnotationProfile);
    let mut host = BodyHost {
        name: stream_name.clone(),
        scope: scope.to_owned(),
        admitted_entities: 0,
        retained: false,
        attributes: Vec::new(),
        unresolved_attributes: Vec::new(),
    };
    let mut xt_host = XtHost {
        profiles,
        stream_base: 0,
        container_stream: StreamHandle::new(stream_name.clone()),
        codec_format: cadmpeg_ir::codec_id!("vwx"),
        part_codec: "vwx",
        profile: &ParasolidFixedLayout,
        hooks: &mut host,
    };

    let mut decoded = match cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host)? {
        Ok(decoded) => decoded,
        Err(refused) => {
            let count = refused.given_up.len();
            given_up.extend(refused.given_up);
            losses.push(VwxLossCode::SolidBodyUnreadable.note(format!(
                "{label}: Parasolid transmit stream yielded no geometry ({count} given-up part(s))"
            )));
            return Ok(DecodedXtBody {
                body_ids: Vec::new(),
            });
        }
    };

    let completion = cadmpeg_parasolid::xt::emitted::project::site::complete_boundaries(
        ctx,
        None,
        &mut decoded,
        &CompletionPolicy(ParasolidProjectionPolicy::new(profiles)),
        &stream_name,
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
        |fact| VwxLossCode::SolidBodyPartial.note(format!("{label}: {fact}")),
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
        losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {fact}")));
    }
    for issue in &decoded.projection_issues {
        losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {issue}")));
    }
    for loss in completion_losses(&decoded.ir, &decoded.stats) {
        let text = match loss {
            XtCompletionLoss::PhasesBounded(t)
            | XtCompletionLoss::LanesUnresolved(t)
            | XtCompletionLoss::IntersectionsRejected(t) => t,
        };
        losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {text}")));
    }
    for text in completion_messages(completion) {
        losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {text}")));
    }
    for fact in &host.unresolved_attributes {
        losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {}", fact.message())));
    }

    if decoded.ir.geometry.bodies.is_empty()
        && decoded.ir.geometry.surfaces.is_empty()
        && decoded.ir.geometry.points.is_empty()
        && decoded.ir.geometry.faces.is_empty()
        && !holds_no_node(neutral)
    {
        losses.push(VwxLossCode::SolidBodyUnreadable.note(format!(
            "{label}: Parasolid transmit stream produced no bodies or geometry"
        )));
        return Ok(DecodedXtBody {
            body_ids: Vec::new(),
        });
    }

    let Some(scale) = PositiveReal::new(VWX_XT_UNIT_SCALE) else {
        return Err(CodecError::malformed("invalid Vectorworks XT scale factor"));
    };
    if let Err(reason) = scale_topology(ctx, &mut decoded.ir.geometry, scale, label, losses)? {
        losses.push(
            VwxLossCode::SolidBodyUnreadable
                .note(format!("{label}: failed to scale body to mm: {reason}")),
        );
        return Ok(DecodedXtBody {
            body_ids: Vec::new(),
        });
    }

    if let Some(transform) = placement.filter(|t| *t != Transform::identity()) {
        if let Err(reason) = apply_placement(&mut decoded.ir.geometry, transform) {
            losses.push(
                VwxLossCode::SolidBodyUnreadable
                    .note(format!("{label}: failed to place body: {reason}")),
            );
            return Ok(DecodedXtBody {
                body_ids: Vec::new(),
            });
        }
    }

    let body_ids: Vec<BodyId> = decoded
        .ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.clone())
        .collect();

    ir.geometry.append(decoded.ir.geometry);
    ir.model.attributes.append(&mut decoded.ir.model.attributes);
    source_fidelity.annotations.append(decoded.annotations)?;
    unknowns.extend(decoded.unknowns);

    Ok(DecodedXtBody { body_ids })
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

fn scale_topology(
    ctx: &DecodeContext<'_>,
    geometry: &mut Topology,
    scale: PositiveReal,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Result<(), String>, CodecError> {
    let s = scale.get();

    for point in &mut geometry.points {
        let Some(scaled) = point.position().scaled(scale) else {
            return Ok(Err("non-finite scaled point".to_owned()));
        };
        point.set_position(scaled);
    }

    // Record per-surface parameter scales before scaling surfaces.
    let mut surface_scales: BTreeMap<SurfaceId, [f64; 2]> = BTreeMap::new();
    for surface in &mut geometry.surfaces {
        let mut param_scale = [1.0, 1.0];
        match &mut surface.geometry {
            SurfaceGeometry::Solved(solved) => {
                param_scale = surface_parameter_scales(ctx, solved, s)?;
                let owned =
                    std::mem::replace(solved, SolvedSurfaceGeometry::Unknown { record: None });
                match owned.scaled_owned(ctx, scale)? {
                    Ok(next) => *solved = next,
                    Err(refusal) => return Ok(Err(format!("surface scale refused: {refusal:?}"))),
                }
            }
            SurfaceGeometry::Procedural { cache, .. } => {
                if let Some(solved) = cache {
                    param_scale = surface_parameter_scales(ctx, solved, s)?;
                    let owned =
                        std::mem::replace(solved, SolvedSurfaceGeometry::Unknown { record: None });
                    match owned.scaled_owned(ctx, scale)? {
                        Ok(next) => *solved = next,
                        Err(refusal) => {
                            return Ok(Err(format!(
                                "procedural surface cache scale refused: {refusal:?}"
                            )))
                        }
                    }
                }
            }
        }
        surface_scales.insert(surface.id.clone(), param_scale);
    }

    // Scale procedural surface definitions where supported.
    for procedural in &mut geometry.procedural_surfaces {
        if let Err(msg) = scale_procedural_surface(procedural, scale) {
            losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {msg}")));
        }
    }

    // Record per-curve parameter scales and scale curves.
    let mut curve_scales: BTreeMap<cadmpeg_ir::ids::CurveId, Option<PositiveReal>> =
        BTreeMap::new();
    for curve in &mut geometry.curves {
        let mut param_scale = None;
        match &mut curve.geometry {
            CurveGeometry::Solved(solved) => {
                param_scale = curve_parameter_scale(ctx, solved, scale)?;
                let owned =
                    std::mem::replace(solved, SolvedCurveGeometry::Unknown { record: None });
                match owned.scaled_owned(ctx, scale)? {
                    Ok(next) => *solved = next,
                    Err(refusal) => return Ok(Err(format!("curve scale refused: {refusal:?}"))),
                }
            }
            CurveGeometry::Procedural { cache, .. } => {
                if let Some(solved) = cache {
                    param_scale = curve_parameter_scale(ctx, solved, scale)?;
                    let owned =
                        std::mem::replace(solved, SolvedCurveGeometry::Unknown { record: None });
                    match owned.scaled_owned(ctx, scale)? {
                        Ok(next) => *solved = next,
                        Err(refusal) => {
                            return Ok(Err(format!(
                                "procedural curve cache scale refused: {refusal:?}"
                            )))
                        }
                    }
                }
            }
        }
        if let Some(scale_param) = param_scale {
            if let Some(ref mut range) = curve.parameter_range {
                let [lo, hi] = range.endpoints();
                let (Some(new_lo), Some(new_hi)) = (
                    cadmpeg_ir::scalar::FiniteReal::new(lo * scale_param.get()),
                    cadmpeg_ir::scalar::FiniteReal::new(hi * scale_param.get()),
                ) else {
                    return Ok(Err("non-finite scaled curve parameter range".to_owned()));
                };
                let Some(next) =
                    cadmpeg_ir::topology::IncreasingParameterInterval::from_finite_endpoints(
                        [new_lo, new_hi].into(),
                    )
                else {
                    return Ok(Err("invalid scaled curve parameter range".to_owned()));
                };
                *range = next;
            }
        }
        curve_scales.insert(curve.id.clone(), param_scale);
    }

    for procedural in &mut geometry.procedural_curves {
        if let Err(msg) = scale_procedural_curve(procedural, scale) {
            losses.push(VwxLossCode::SolidBodyPartial.note(format!("{label}: {msg}")));
        }
    }

    // Map each pcurve to its owning face surface's parameter scales.
    let shell_surface_by_face: BTreeMap<_, _> = geometry
        .faces
        .iter()
        .map(|f| (f.id.clone(), f.surface.clone()))
        .collect();
    let face_by_loop: BTreeMap<_, _> = geometry
        .loops
        .iter()
        .map(|l| (l.id.clone(), l.face.clone()))
        .collect();
    let mut pcurve_scales: BTreeMap<PcurveId, [f64; 2]> = BTreeMap::new();
    for loop_ in &geometry.loops {
        if let cadmpeg_ir::topology::LoopBoundary::Vertex { pcurves, .. } = &loop_.boundary {
            if let Some(surface_id) = shell_surface_by_face.get(&loop_.face) {
                if let Some(&scales) = surface_scales.get(surface_id) {
                    for puse in pcurves {
                        if let Err(msg) =
                            record_pcurve_scale(&mut pcurve_scales, &puse.pcurve, scales)
                        {
                            return Ok(Err(msg));
                        }
                    }
                }
            }
        }
    }
    for coedge in &geometry.coedges {
        let Some(face_id) = face_by_loop.get(&coedge.owner_loop) else {
            continue;
        };
        let Some(surface_id) = shell_surface_by_face.get(face_id) else {
            continue;
        };
        let Some(&scales) = surface_scales.get(surface_id) else {
            continue;
        };
        for puse in &coedge.pcurves {
            if let Err(msg) = record_pcurve_scale(&mut pcurve_scales, &puse.pcurve, scales) {
                return Ok(Err(msg));
            }
        }
    }
    for pcurve in &mut geometry.pcurves {
        let scales = pcurve_scales.get(&pcurve.id).copied().unwrap_or([1.0, 1.0]);
        if scales != [1.0, 1.0] {
            let dummy = PcurveGeometry::Line(
                cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                    cadmpeg_ir::math::Point2::new(0.0, 0.0),
                    cadmpeg_ir::math::Point2::new(1.0, 0.0),
                )
                .map_err(CodecError::malformed)?,
            );
            let owned = std::mem::replace(&mut pcurve.geometry, dummy);
            match owned.scaled_coordinates_owned(ctx, scales)? {
                Ok(next) => pcurve.geometry = next,
                Err(msg) => return Ok(Err(format!("pcurve scale refused: {msg}"))),
            }
        }
    }

    // Scale bounded edge ranges on line curves and entity tolerances.
    for edge in &mut geometry.edges {
        if let EdgeCarrier::Bounded(ref curve_id, ref mut interval) = edge.carrier {
            if let Some(Some(param_scale)) = curve_scales.get(curve_id) {
                let [lo, hi] = interval.endpoints();
                let (Some(new_lo), Some(new_hi)) = (
                    cadmpeg_ir::scalar::FiniteReal::new(lo * param_scale.get()),
                    cadmpeg_ir::scalar::FiniteReal::new(hi * param_scale.get()),
                ) else {
                    return Ok(Err("non-finite scaled edge interval".to_owned()));
                };
                let next = cadmpeg_ir::topology::ParameterInterval::from_finite_endpoints(
                    [new_lo, new_hi].into(),
                )
                .map_err(|_| ())
                .or(Err("invalid scaled edge interval".to_owned()));
                match next {
                    Ok(interval_next) => *interval = interval_next,
                    Err(msg) => return Ok(Err(msg)),
                }
            }
        }
        if let Err(msg) = scale_tolerance(&mut edge.tolerance, scale) {
            return Ok(Err(msg));
        }
    }
    for coedge in &mut geometry.coedges {
        if let Some(ref mut use_curve) = coedge.use_curve {
            if let Some(Some(param_scale)) = curve_scales.get(&use_curve.curve) {
                let [lo, hi] = use_curve.parameter_range.endpoints();
                let (Some(new_lo), Some(new_hi)) = (
                    cadmpeg_ir::scalar::FiniteReal::new(lo * param_scale.get()),
                    cadmpeg_ir::scalar::FiniteReal::new(hi * param_scale.get()),
                ) else {
                    return Ok(Err("non-finite scaled coedge curve range".to_owned()));
                };
                let Ok(next) = cadmpeg_ir::topology::ParameterInterval::from_finite_endpoints(
                    [new_lo, new_hi].into(),
                ) else {
                    return Ok(Err("invalid scaled coedge curve range".to_owned()));
                };
                use_curve.parameter_range = next;
            }
        }
    }
    for vertex in &mut geometry.vertices {
        if let Err(msg) = scale_tolerance(&mut vertex.tolerance, scale) {
            return Ok(Err(msg));
        }
    }
    for face in &mut geometry.faces {
        if let Err(msg) = scale_tolerance(&mut face.tolerance, scale) {
            return Ok(Err(msg));
        }
    }
    for body in &mut geometry.bodies {
        if let Some(transform) = body.transform {
            let Some(scaled) = transform.scaled_translation(scale) else {
                return Ok(Err(
                    "non-finite scaled body transform translation".to_owned()
                ));
            };
            body.transform = Some(scaled);
        }
    }

    Ok(Ok(()))
}

fn record_pcurve_scale(
    pcurve_scales: &mut BTreeMap<PcurveId, [f64; 2]>,
    pcurve_id: &PcurveId,
    scales: [f64; 2],
) -> Result<(), String> {
    use std::collections::btree_map::Entry;
    match pcurve_scales.entry(pcurve_id.clone()) {
        Entry::Vacant(slot) => {
            slot.insert(scales);
            Ok(())
        }
        Entry::Occupied(slot) => {
            if *slot.get() == scales {
                Ok(())
            } else {
                Err("pcurve shared across surfaces with conflicting parameter scales".to_owned())
            }
        }
    }
}

fn scale_tolerance(tol: &mut Option<PositiveLength>, scale: PositiveReal) -> Result<(), String> {
    if let Some(value) = tol {
        let next = PositiveLength::new(value.get() * scale.get())
            .ok_or_else(|| "non-finite or invalid scaled tolerance".to_owned())?;
        *value = next;
    }
    Ok(())
}

fn scale_procedural_surface(
    procedural: &mut ProceduralSurface,
    scale: PositiveReal,
) -> Result<(), String> {
    let mut failure = None;
    procedural
        .edit_definition(|definition| {
            let s = scale.get();
            match definition {
                ProceduralSurfaceDefinition::Extrusion(payload) => {
                    let Some(dir) = FiniteVector3::new(payload.direction().scale(s)) else {
                        failure = Some("non-finite scaled extrusion direction".to_owned());
                        return Ok(());
                    };
                    let pos = match payload.native_position() {
                        Some(p) => match p.scaled(scale) {
                            Some(scaled) => Some(scaled),
                            None => {
                                failure = Some("non-finite scaled extrusion position".to_owned());
                                return Ok(());
                            }
                        },
                        None => None,
                    };
                    payload.set_direction(dir);
                    payload.set_native_position(pos);
                }
                ProceduralSurfaceDefinition::LinearSweep(payload) => {
                    let mut d = payload.direction().get();
                    d.x *= s;
                    d.y *= s;
                    d.z *= s;
                    let Some(dir) = DirectionAboveEpsilon::new(d) else {
                        failure = Some("non-finite scaled linear sweep direction".to_owned());
                        return Ok(());
                    };
                    payload.set_direction(dir);
                }
                ProceduralSurfaceDefinition::Revolution(payload) => {
                    let mut o = payload.axis_origin().get();
                    o.x *= s;
                    o.y *= s;
                    o.z *= s;
                    let Some(origin) = FinitePoint3::new(o) else {
                        failure = Some("non-finite scaled revolution axis origin".to_owned());
                        return Ok(());
                    };
                    payload.set_axis_origin(origin);
                }
                ProceduralSurfaceDefinition::AxisRevolution(payload) => {
                    let mut o = payload.axis_origin().get();
                    o.x *= s;
                    o.y *= s;
                    o.z *= s;
                    let Some(origin) = FinitePoint3::new(o) else {
                        failure = Some("non-finite scaled axis-revolution origin".to_owned());
                        return Ok(());
                    };
                    payload.set_axis_origin(origin);
                }
                ProceduralSurfaceDefinition::Sum(payload) => {
                    let Some(bp) = FiniteVector3::new(payload.basepoint().scale(s)) else {
                        failure = Some("non-finite scaled sum basepoint".to_owned());
                        return Ok(());
                    };
                    payload.set_basepoint(bp);
                }
                _ => {
                    failure = Some("procedural surface definition left unscaled".to_owned());
                }
            }
            Ok(())
        })
        .map_err(|e: cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError| e.to_string())?;
    if let Err(err) = procedural.scale_cache_fit_tolerance(scale) {
        return Err(err.to_string());
    }
    if let Some(msg) = failure {
        return Err(msg);
    }
    Ok(())
}

fn scale_procedural_curve(
    procedural: &mut ProceduralCurve,
    scale: PositiveReal,
) -> Result<(), String> {
    let mut unsupported = None;
    procedural
        .edit_definition(|definition| {
            match definition {
                ProceduralCurveDefinition::Helix(helix) => {
                    if let Err(err) = helix.try_scale_lengths(scale.get()) {
                        unsupported = Some(err.to_owned());
                    }
                }
                ProceduralCurveDefinition::Exact { .. } => {}
                _ => {
                    unsupported = Some("procedural curve definition left unscaled".to_owned());
                }
            }
            Ok(())
        })
        .map_err(|e: cadmpeg_ir::geometry::legacy_cache::ProceduralGeometryError| e.to_string())?;
    if let Err(err) = procedural.scale_cache_fit_tolerance(scale) {
        return Err(err.to_string());
    }
    if let Some(msg) = unsupported {
        return Err(msg);
    }
    Ok(())
}

fn surface_parameter_scales(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedSurfaceGeometry,
    scale: f64,
) -> Result<[f64; 2], CodecError> {
    Ok(match geometry {
        SolvedSurfaceGeometry::Plane(_) => [scale, scale],
        SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => [1.0, scale],
        SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_) => [1.0, 1.0],
        SolvedSurfaceGeometry::Transformed(placed) => {
            let _depth = ctx.enter_nested("vwx surface parameter scale nesting")?;
            surface_parameter_scales(ctx, placed.basis(), scale)?
        }
        SolvedSurfaceGeometry::Nurbs { .. }
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => [1.0, 1.0],
    })
}

fn curve_parameter_scale(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    scale: PositiveReal,
) -> Result<Option<PositiveReal>, CodecError> {
    Ok(match geometry {
        SolvedCurveGeometry::Line(_) => Some(scale),
        SolvedCurveGeometry::Transformed(placed) => {
            let _depth = ctx.enter_nested("vwx curve parameter scale nesting")?;
            curve_parameter_scale(ctx, placed.basis(), scale)?
        }
        _ => None,
    })
}

pub(super) fn apply_placement(geometry: &mut Topology, transform: Transform) -> Result<(), String> {
    let can_bake = transform.is_proper_rigid()
        && geometry.procedural_surfaces.is_empty()
        && geometry.procedural_curves.is_empty()
        && geometry
            .bodies
            .iter()
            .all(|body| body.transform.is_none_or(|t| t == Transform::identity()));
    if !can_bake {
        let mut next_transforms = Vec::with_capacity(geometry.bodies.len());
        for body in &geometry.bodies {
            let next = match body.transform {
                Some(existing) => transform
                    .compose(existing)
                    .map_err(|e| format!("failed to compose body transform: {e:?}"))?,
                None => transform,
            };
            next_transforms.push(next);
        }
        for (body, next) in geometry.bodies.iter_mut().zip(next_transforms) {
            body.transform = Some(next);
        }
        return Ok(());
    }

    let mut all_ok = true;
    let mut new_points = Vec::with_capacity(geometry.points.len());
    for point in &geometry.points {
        match transform.apply_point(point.position().get()) {
            Some(p) => new_points.push(p),
            None => {
                all_ok = false;
                break;
            }
        }
    }
    let mut new_surfaces = Vec::with_capacity(geometry.surfaces.len());
    if all_ok {
        for surface in &geometry.surfaces {
            match &surface.geometry {
                SurfaceGeometry::Solved(solved) => match placed_surface(transform, solved) {
                    Some(placed) => new_surfaces.push(placed),
                    None => {
                        all_ok = false;
                        break;
                    }
                },
                SurfaceGeometry::Procedural { .. } => {
                    all_ok = false;
                    break;
                }
            }
        }
    }
    let mut new_curves = Vec::with_capacity(geometry.curves.len());
    if all_ok {
        for curve in &geometry.curves {
            match &curve.geometry {
                CurveGeometry::Solved(solved) => match placed_curve(transform, solved) {
                    Some(placed) => new_curves.push(placed),
                    None => {
                        all_ok = false;
                        break;
                    }
                },
                CurveGeometry::Procedural { .. } => {
                    all_ok = false;
                    break;
                }
            }
        }
    }

    if !all_ok {
        let mut next_transforms = Vec::with_capacity(geometry.bodies.len());
        for body in &geometry.bodies {
            let next = match body.transform {
                Some(existing) => transform
                    .compose(existing)
                    .map_err(|e| format!("failed to compose body transform: {e:?}"))?,
                None => transform,
            };
            next_transforms.push(next);
        }
        for (body, next) in geometry.bodies.iter_mut().zip(next_transforms) {
            body.transform = Some(next);
        }
        return Ok(());
    }

    for (point, placed) in geometry.points.iter_mut().zip(new_points) {
        point.set_position(placed);
    }
    for (surface, placed) in geometry.surfaces.iter_mut().zip(new_surfaces) {
        surface.geometry = SurfaceGeometry::Solved(placed);
    }
    for (curve, placed) in geometry.curves.iter_mut().zip(new_curves) {
        curve.geometry = CurveGeometry::Solved(placed);
    }
    for body in &mut geometry.bodies {
        body.transform = None;
    }
    Ok(())
}
