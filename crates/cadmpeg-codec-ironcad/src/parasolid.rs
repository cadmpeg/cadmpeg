// SPDX-License-Identifier: Apache-2.0
//! Parasolid kernel records of `Brep Data`.
//!
//! Each record decodes as one neutral-binary transmit through the shared XT
//! driver of `cadmpeg_parasolid`.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::attributes::SourceAttribute;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{AnnotationBuilder, StreamName, UnknownRecord};
use cadmpeg_parasolid::records::transcode::TransmitStop;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::stream::{description_kind, DescriptionKind, TransmitForm};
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
use cadmpeg_parasolid::Carrier;
use std::collections::BTreeMap;

use crate::loss::IronCadLossCode;

const BUILDER_FORMAT: &str = "ironcad:";

#[derive(Debug, Default)]
pub(crate) struct TransmitGeometry {
    pub(crate) geometry: Topology,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) attributes: Vec<SourceAttribute>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
    pub(crate) framed_with_nodes: bool,
}

struct TransmitIdentity;

impl XtIdentityProfile for TransmitIdentity {
    fn format(&self) -> &'static str {
        "ironcad"
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        kind.parasolid_name()
    }

    fn scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        XtIdScope::new("ironcad", "brep")
    }

    fn stream_name(&self, ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        StreamName::try_from(format!("ironcad:parasolid#{ordinal}:{kind_label}"))
            .map_err(CodecError::malformed)
    }
}

const PROFILES: XtProfiles<'static> =
    XtProfiles::new(&TransmitIdentity, &ParasolidAnnotationProfile);

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: View<'_>,
    stream: &str,
) -> Result<TransmitGeometry, CodecError> {
    let native = cadmpeg_parasolid::native::read(bytes.window())?;
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(native.binary.len()),
        "IronCAD neutral Parasolid transmit",
    )?;
    let mut user_field_loss = native.nonzero_user_fields.then(|| {
        IronCadLossCode::ParasolidBodyPartial.note(
            cadmpeg_parasolid::records::PrimaryReadLosses::user_field_clause(
                native.user_field_words,
            ),
        )
    });
    let name = cadmpeg_ir::stream_name!("ironcad:").with_suffix(stream);
    let mut geometry = transmit(ctx, &native.binary, &name, native.stop)?;
    if let Some(loss) = user_field_loss.take() {
        geometry.losses.push(loss);
    }
    Ok(geometry)
}

/// Decodes the bodies of one neutral-binary transmit (`parasolid.md` §1)
/// through the shared XT driver, with the provenance stream `name`.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the transmit header is absent, when
/// the node sequence does not frame to its terminator without decoded nodes,
/// or when the header names neither a partition nor a created transmit file;
/// the driver's resource and semantic refusals otherwise.
fn transmit(
    ctx: &DecodeContext<'_>,
    neutral: &[u8],
    name: &StreamName,
    stop: Option<TransmitStop>,
) -> Result<TransmitGeometry, CodecError> {
    let header = cadmpeg_parasolid::stream::read(neutral, TransmitForm::Transmit)
        .ok_or_else(|| CodecError::malformed("neutral Parasolid transmit has no header"))?;
    let records = PrimaryRecords::read(neutral)?;
    let has_framed_nodes = records
        .as_ref()
        .is_some_and(|records| !records.records().is_empty());
    let terminated = records.as_ref().is_some_and(PrimaryRecords::is_terminated);
    if !terminated {
        if let Some(stop) = stop {
            if !has_framed_nodes {
                return Err(CodecError::malformed(format_args!(
                    "Parasolid native transmit stopped at byte {} before any complete node was read: {}",
                    stop.offset, stop.reason
                )));
            }
        } else {
            return Err(CodecError::malformed(
                "Parasolid transmit node sequence does not frame to its terminator",
            ));
        }
    }
    let kind = match description_kind(header.description) {
        DescriptionKind::Partition => XtKind::Partition,
        DescriptionKind::Plain => XtKind::Plain,
        DescriptionKind::Deltas | DescriptionKind::Mesh | DescriptionKind::Unresolved => {
            return Err(CodecError::malformed(
                "Parasolid record header names neither a partition nor a created transmit file",
            ))
        }
    };
    let streams = [XtStream {
        bytes: neutral,
        origin: XtOrigin {
            carrier: Carrier::new(name.as_str().to_owned()),
            offset: 0,
            compressed: false,
        },
        kind,
        schema: None,
        mesh_file: None,
    }];
    let mut host = TransmitHost {
        name: name.clone(),
        admitted_entities: 0,
        retained: false,
        attributes: Vec::new(),
        unresolved: Vec::new(),
    };
    let mut xt_host = XtHost {
        profiles: PROFILES,
        stream_base: 0,
        container_stream: StreamHandle::new(name.clone()),
        codec_format: cadmpeg_ir::codec_id!("ironcad"),
        part_codec: "ironcad",
        profile: &ParasolidFixedLayout,
        hooks: &mut host,
    };
    let has_nodes = !cadmpeg_parasolid::stream::holds_no_node(neutral);
    let stop_loss = stop.map(|stop| {
        IronCadLossCode::ParasolidBodyPartial.note(format!(
            "Parasolid native transmit stopped at byte {}: {}",
            stop.offset, stop.reason
        ))
    });
    let mut decoded = match cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host)? {
        Ok(decoded) => decoded,
        Err(refused) => {
            return Ok(TransmitGeometry {
                given_up: refused.given_up,
                losses: stop_loss.into_iter().collect(),
                framed_with_nodes: has_nodes,
                ..TransmitGeometry::default()
            })
        }
    };
    let (mut carrier_losses, completion_messages) = decoded.complete_embedded_boundaries(
        ctx,
        PROFILES,
        name,
        "admit IronCAD B-rep entity",
        &cadmpeg_ir::identity_namespace!("ironcad", "brep", "torus-sheet"),
        |loss| match loss {
            cadmpeg_parasolid::xt::driver::CarrierLoss::SupportPcurvesCleared(msg) => {
                IronCadLossCode::ParasolidBodyPartial.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetUnresolved(msg) => {
                IronCadLossCode::SurfaceTorusSheetUnresolved.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetAssumed(msg) => {
                IronCadLossCode::SurfaceTorusSheetAssumed.note(msg)
            }
        },
    )?;
    let mut given_up = std::mem::take(&mut decoded.given_up);
    let mut losses: Vec<String> = decoded
        .give_up_parts(
            ctx,
            |index| streams.get(index).map(|stream| stream.bytes),
            |fact| IronCadLossCode::ParasolidBodyPartial.note(fact.to_string()),
            &mut given_up,
        )?
        .into_iter()
        .map(|loss| loss.message)
        .collect();
    let facts = &decoded.losses;
    losses.extend(
        facts
            .primary
            .iter()
            .filter(|fact| {
                !(stop_loss.is_some()
                    && matches!(
                        fact,
                        cadmpeg_parasolid::xt::issue::XtLoss::PrimaryFramingStopped { .. }
                    ))
            })
            .map(ToString::to_string),
    );
    losses.extend(decoded.projection_issues.iter().map(ToString::to_string));
    losses.extend(
        facts
            .native
            .iter()
            .chain(&facts.transfer)
            .map(ToString::to_string),
    );
    losses
        .extend(completion_losses(&decoded.ir, &decoded.stats).map(XtCompletionLoss::into_message));
    losses.extend(completion_messages);
    let partial = losses
        .into_iter()
        .map(|text| IronCadLossCode::ParasolidBodyPartial.note(text));
    let unresolved = host
        .unresolved
        .iter()
        .map(|fact| IronCadLossCode::ParasolidAttributeUnresolved.note(fact.message()));
    Ok(TransmitGeometry {
        geometry: decoded.ir.geometry,
        unknowns: decoded.unknowns,
        attributes: decoded.ir.model.attributes,
        losses: stop_loss
            .into_iter()
            .chain(partial)
            .chain(carrier_losses.drain(..))
            .chain(unresolved)
            .collect(),
        given_up,
        framed_with_nodes: has_nodes,
    })
}

struct TransmitHost {
    name: StreamName,
    admitted_entities: u64,
    retained: bool,
    attributes: Vec<StreamAttributes>,
    unresolved: Vec<AttributeUnresolved>,
}

impl XtHostHooks for TransmitHost {
    fn completes_boundaries(&self) -> bool {
        true
    }

    fn ring_partners(&self) -> cadmpeg_parasolid::xt::project::RingPartners {
        cadmpeg_parasolid::xt::project::RingPartners::Required
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(SourceMeta::classified(
            crate::dialect::layers(),
            BTreeMap::new(),
        ))
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (
            &mut self.admitted_entities,
            "admit IronCAD Parasolid entities",
        )
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        for (index, stream) in parsed.iter() {
            let facts = attribute_facts_with_primary(stream.source, parsed.primary(index))?;
            self.attributes
                .push(stream_attributes(&stream.graph, index, facts));
        }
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
        let unresolved = attach_attributes(
            ir,
            annotations,
            PROFILES,
            &BTreeMap::from([(0, "s0".to_owned())]),
            std::mem::take(&mut self.attributes),
            &BTreeMap::new(),
        )?;
        self.unresolved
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
            "retain IronCAD Parasolid transmit bytes",
            unknown,
        )
    }

    fn stream_name(&self, _stream_index: usize, _stream: &XtStream<'_>) -> Option<StreamName> {
        Some(self.name.clone())
    }
}

pub(crate) fn qualify(
    ctx: &DecodeContext<'_>,
    decoded: TransmitGeometry,
    namespace: Option<&str>,
) -> Result<TransmitGeometry, CodecError> {
    let prefix = identity_prefix(namespace);
    let mut map = IdentityMap::new(|source: &str| {
        let suffix = source.strip_prefix(BUILDER_FORMAT).unwrap_or(source);
        Ok(format!("{prefix}{suffix}"))
    });
    let TransmitGeometry {
        geometry,
        unknowns,
        attributes,
        losses,
        mut given_up,
        framed_with_nodes,
    } = decoded;
    let geometry = geometry.rewrite_identities(ctx, &mut map)?;
    let attributes = attributes.rewrite_identities(ctx, &mut map)?;
    let mut unknowns = unknowns.rewrite_identities(ctx, &mut map)?;
    map.finish()?;
    for link in unknowns.iter_mut().flat_map(UnknownRecord::links_mut) {
        if let Some(suffix) = link.strip_prefix(BUILDER_FORMAT) {
            *link = format!("{prefix}{suffix}");
        }
    }
    for part in &mut given_up {
        part.rename_released(ctx, |id| match id.strip_prefix(BUILDER_FORMAT) {
            Some(suffix) => format!("{prefix}{suffix}"),
            None => id.to_owned(),
        })?;
    }
    Ok(TransmitGeometry {
        geometry,
        unknowns,
        attributes,
        losses,
        given_up,
        framed_with_nodes,
    })
}

pub(crate) fn identity_prefix(namespace: Option<&str>) -> String {
    match namespace {
        Some(namespace) => format!("ironcad:brep/{namespace}/"),
        None => "ironcad:".to_owned(),
    }
}

pub(crate) fn rewrite_message(message: &str, prefix: &str) -> String {
    message.replace(BUILDER_FORMAT, prefix)
}

#[cfg(test)]
mod tests;
