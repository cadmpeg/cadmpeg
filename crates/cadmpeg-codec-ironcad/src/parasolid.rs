// SPDX-License-Identifier: Apache-2.0
//! Parasolid kernel records of `Brep Data`.
//!
//! Each record decodes as one neutral-binary transmit through the shared XT
//! driver of `cadmpeg_parasolid`.

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::{CadIr, SourceMeta, Topology};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{AnnotationBuilder, StreamName, UnknownRecord};
use cadmpeg_parasolid::records::node_type::{ATTRIBUTE, FACE, REAL_VALUES};
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::xt::driver::{XtHost, XtHostHooks, XtSelection};
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, XtIdScope, XtIdentityKind, XtIdentityProfile, XtProfiles,
    XtScopeRole,
};
use cadmpeg_parasolid::xt::issue::{exhausted_phases, intersection_rejection_message, XtLoss};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::policy::{
    EmittedProjectionHost, IdentityCandidate, ParasolidProjectionPolicy, XtExactness, XtKeySources,
    XtProjectionSite,
};
use cadmpeg_parasolid::xt::stream::{description_kind, DescriptionKind, TransmitForm};
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;
use std::collections::{BTreeMap, BTreeSet};

use crate::loss::IronCadLossCode;

/// Identity format of the entities that the transmit decode mints.
const BUILDER_FORMAT: &str = "ironcad:";

/// Identifier of the system colour attribute definition.
const COLOUR: &[u8] = b"SDL/TYSA_COLOUR";

/// Identity prefix of the faces that the transmit decode mints.
const BUILDER_FACE: &str = "ironcad:brep:face#";

/// The B-rep arenas, loss texts, and given-up parts of one decoded transmit.
#[derive(Debug, Default)]
pub(crate) struct TransmitGeometry {
    /// Bodies, topology, and carriers in millimetres.
    pub(crate) geometry: Topology,
    /// Records that retain the transmit bytes of untyped carriers.
    pub(crate) unknowns: Vec<UnknownRecord>,
    /// The text of each withheld or assumed record of the transmit.
    pub(crate) losses: Vec<String>,
    /// The parts of the transmit the decode gives up.
    pub(crate) given_up: Vec<GivenUpPart>,
}

/// The identity profile of a decoded transmit: one `ironcad:brep` scope.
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

/// The identity and annotation profiles of a decoded transmit.
const PROFILES: XtProfiles<'static> =
    XtProfiles::new(&TransmitIdentity, &ParasolidAnnotationProfile);

/// Decodes the bodies of one native binary Parasolid record.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    bytes: View<'_>,
    stream: &str,
) -> Result<TransmitGeometry, CodecError> {
    let neutral = cadmpeg_parasolid::native::to_neutral(bytes.window())?;
    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(neutral.len()),
        "IronCAD neutral Parasolid transmit",
    )?;
    let name = cadmpeg_ir::stream_name!("ironcad:").with_suffix(stream);
    let mut decoded = transmit(ctx, &neutral, &name)?;
    let colours = face_colours(&neutral)?;
    for face in &mut decoded.geometry.faces {
        if face.color.is_some() {
            continue;
        }
        face.color = face
            .id
            .as_str()
            .strip_prefix(BUILDER_FACE)
            .and_then(|index| index.parse::<u32>().ok())
            .and_then(|index| colours.get(&index).copied());
    }
    Ok(decoded)
}

/// Decodes the bodies of one neutral-binary transmit (`parasolid.md` §1)
/// through the shared XT driver, with the provenance stream `name`.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the transmit header is absent, when
/// the node sequence does not frame to its terminator, or when the header
/// names neither a partition nor a created transmit file; the driver's
/// resource and semantic refusals otherwise.
fn transmit(
    ctx: &DecodeContext<'_>,
    neutral: &[u8],
    name: &StreamName,
) -> Result<TransmitGeometry, CodecError> {
    let header = cadmpeg_parasolid::xt::stream::read(neutral, TransmitForm::Transmit)
        .ok_or_else(|| CodecError::malformed("neutral Parasolid transmit has no header"))?;
    let frames = PrimaryRecords::read(neutral)?.is_some_and(|records| records.is_terminated());
    if !frames {
        return Err(CodecError::malformed(
            "Parasolid transmit node sequence does not frame to its terminator",
        ));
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
    let mut decoded = match cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host)? {
        Ok(decoded) => decoded,
        Err(refused) => {
            return Ok(TransmitGeometry {
                given_up: refused.given_up,
                ..TransmitGeometry::default()
            })
        }
    };
    let completion = cadmpeg_parasolid::xt::emitted::project::site::complete_boundaries(
        ctx,
        None,
        &mut decoded,
        &CompletionPolicy(ParasolidProjectionPolicy::new(PROFILES)),
        name,
        &mut Admission(ctx),
    )?;
    cadmpeg_parasolid::xt::carrier::blend::state_blend_supports_in_rail_order(
        ctx,
        &mut decoded.ir,
        &decoded.completed_rail_orders,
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
            .filter(|fact| fact.states_loss() && !colour_list(fact))
            .map(ToString::to_string),
    );
    losses.extend(decoded.projection_issues.iter().map(ToString::to_string));
    losses.extend(
        facts
            .native
            .iter()
            .chain(&facts.transfer)
            .filter(|fact| fact.states_loss())
            .map(ToString::to_string),
    );
    let stopped = exhausted_phases(
        &decoded.stats.completion,
        decoded.stats.adaptive_geometry_exhausted,
    );
    if !stopped.is_empty() {
        losses.push(format!(
            "{} stopped at the work limit before every carrier completed",
            stopped.join(", ")
        ));
    }
    losses.extend(intersection_rejection_message(
        decoded.stats.counts.intersection_rejections,
    ));
    losses.extend(completion_messages(completion));
    Ok(TransmitGeometry {
        geometry: decoded.ir.geometry,
        unknowns: decoded.unknowns,
        losses,
        given_up,
    })
}

/// The projection policy of the boundary completion: the shared policy, with
/// the host-composed keys of the derived seams, pcurves and closed-edge
/// points.
struct CompletionPolicy(ParasolidProjectionPolicy<'static>);

impl EmittedProjectionHost for CompletionPolicy {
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

/// Charges each derived entity against the decode budget.
struct Admission<'a, 'ctx>(&'a DecodeContext<'ctx>);

impl cadmpeg_parasolid::xt::emitted::project::EdgeAdmission for Admission<'_, '_> {
    fn admit_entity(&mut self) -> Result<(), CodecError> {
        self.0.charge_entities(1, "admit IronCAD B-rep entity")?;
        Ok(())
    }
}

/// What the boundary completion of a transmit approximated or refused.
fn completion_messages(
    completion: cadmpeg_parasolid::xt::emitted::project::site::BoundaryCompletion,
) -> Vec<String> {
    let mut messages = Vec::new();
    if completion.refined > 0 {
        messages.push(format!(
            "{} surface-intersection chart(s) carry a cubic cache refined onto the intersection of their supports",
            completion.refined
        ));
    }
    messages.extend(completion.blends.issues.iter().map(|issue| {
        use cadmpeg_parasolid::xt::emitted::project::site::BlendCacheIssue;
        match issue {
            BlendCacheIssue::Approximate {
                face, radius, miss, ..
            } => format!(
                "{face}: the cache of the rolling-ball blend of radius {radius} mm misses the face's boundary by {miss} mm; the face keeps the cache"
            ),
            BlendCacheIssue::Unsolved { face, radius, .. } => format!(
                "{face}: the rolling-ball blend of radius {radius} mm has no solved cache"
            ),
        }
    }));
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

/// Whether `fact` names the `LIST` or `POINTER_LIS_BLOCK` nodes that hold the
/// attribute lists, which [`face_colours`] reads.
fn colour_list(fact: &XtLoss) -> bool {
    use cadmpeg_parasolid::records::node_type::name;
    matches!(
        fact,
        XtLoss::PrimaryFamilyUnread { kind, .. }
            if matches!(name(*kind), Some("LIST" | "POINTER_LIS_BLOCK"))
    )
}

/// The host state of one transmit decode.
struct TransmitHost {
    /// Provenance stream of the decoded entities.
    name: StreamName,
    /// Entity count already charged against the decode budget.
    admitted_entities: u64,
    /// Whether an unknown record already retains the transmit bytes.
    retained: bool,
}

impl XtHostHooks for TransmitHost {
    fn completes_boundaries(&self) -> bool {
        true
    }

    fn ring_partners(&self) -> cadmpeg_parasolid::xt::project::RingPartners {
        cadmpeg_parasolid::xt::project::RingPartners::Required
    }

    fn select_streams(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _parsed: &ParsedStreams<'_>,
        _body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    ) -> Result<Option<XtSelection>, CodecError> {
        Ok(None)
    }

    fn source_meta(&mut self, _parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        Ok(SourceMeta::classified(
            crate::dialect::layers(),
            BTreeMap::new(),
        ))
    }

    fn admit_entities(&mut self, ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<(), CodecError> {
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut self.admitted_entities,
            "admit IronCAD Parasolid entities",
        )
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        Ok(())
    }

    fn apply_body_selection(&mut self, _ir: &mut CadIr) -> Result<(), CodecError> {
        Ok(())
    }

    fn attach_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _ir: &mut CadIr,
        _annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        Ok(())
    }

    fn retained_stream_classes(&self) -> &'static [cadmpeg_core::decode::ArenaClass] {
        &[cadmpeg_core::decode::ArenaClass::Model]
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
            "retain IronCAD Parasolid transmit bytes",
        )?;
        unknown.retain_data(stream.bytes.to_vec());
        self.retained = true;
        Ok(())
    }

    fn stream_name(&self, _stream_index: usize, _stream: &XtStream<'_>) -> Option<StreamName> {
        Some(self.name.clone())
    }
}

/// The colour of each FACE node whose attribute chain holds a
/// `SDL/TYSA_COLOUR` attribute (`parasolid.md` §6), keyed by node index.
fn face_colours(neutral: &[u8]) -> Result<BTreeMap<u32, Color>, CodecError> {
    let Some(primary) = PrimaryRecords::read(neutral)? else {
        return Ok(BTreeMap::new());
    };
    let nodes: BTreeMap<u32, Node<'_>> = primary.nodes().map(|node| (node.index(), node)).collect();
    let mut colours = BTreeMap::new();
    for face in nodes.values().filter(|node| node.kind() == FACE) {
        let mut next = face.pointer("attributes_features");
        let mut visited = BTreeSet::new();
        while let Some(index) = next.filter(|index| visited.insert(*index)) {
            let Some(attribute) = nodes.get(&index).filter(|node| node.kind() == ATTRIBUTE) else {
                break;
            };
            if let Some(colour) = colour(&nodes, attribute) {
                colours.insert(face.index(), colour);
                break;
            }
            next = attribute.pointer("next");
        }
    }
    Ok(colours)
}

/// The RGB colour of `attribute` when its definition is the system colour.
fn colour(nodes: &BTreeMap<u32, Node<'_>>, attribute: &Node<'_>) -> Option<Color> {
    let definition = nodes.get(&attribute.pointer("definition")?)?;
    let identifier = nodes.get(&definition.pointer("identifier")?)?;
    if identifier.chars("string")?.as_slice() != COLOUR {
        return None;
    }
    let field = attribute.pointer_list("fields")?;
    let values = nodes
        .get(field.first()?)
        .filter(|node| node.kind() == REAL_VALUES)?
        .reals("values")?;
    let [r, g, b] = values.as_slice() else {
        return None;
    };
    Color::new(*r, *g, *b, 1.0)
}

/// Moves every identity of `decoded` into the `ironcad` namespace, under
/// `namespace` when the scene holds more than one part result.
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
        losses,
        mut given_up,
    } = decoded;
    let geometry = geometry.rewrite_identities(ctx, &mut map)?;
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
        losses,
        given_up,
    })
}

/// The identity prefix that replaces the builder's format, under `namespace`
/// when the scene holds more than one part result.
pub(crate) fn identity_prefix(namespace: Option<&str>) -> String {
    match namespace {
        Some(namespace) => format!("ironcad:brep/{namespace}/"),
        None => "ironcad:".to_owned(),
    }
}

/// `message` with each builder identity prefix replaced by `prefix`.
pub(crate) fn rewrite_message(message: &str, prefix: &str) -> String {
    message.replace(BUILDER_FORMAT, prefix)
}
