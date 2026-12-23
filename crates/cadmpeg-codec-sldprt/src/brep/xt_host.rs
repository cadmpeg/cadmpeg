// SPDX-License-Identifier: Apache-2.0
//! The SLDPRT host of the shared XT stream driver.
//!
//! [`decode_bodies`] offers one site's partition, deltas, or plain streams to
//! [`cadmpeg_parasolid::xt::driver::decode`] under the `sldprt:brep` identity
//! scope, and binds the `SolidWorks` attribute families and node sequences
//! the rest of the codec reads.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, StreamName};
use cadmpeg_parasolid::xt::carrier::geometry_work::projections::Projections;
use cadmpeg_parasolid::xt::driver::{BlendBoundaries, XtHost, XtHostHooks, XtSelection};
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    CarrierKey, XtIdScope, XtIdentityKind, XtIdentityProfile, XtProfiles, XtScopeRole,
};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::stream::{description_kind, DescriptionKind};
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes_with_preparsed, StreamAttributes,
};
use cadmpeg_parasolid::xt::transfer::extras::extras_from_records;
use cadmpeg_parasolid::xt::transfer::group::{attach_groups, stream_groups, StreamGroups};
use cadmpeg_parasolid::xt::{XtKind, XtOrigin, XtStream};
use cadmpeg_parasolid::Carrier;

use super::site::{Brep, HostExtras, OwnedFaceColor};
use super::{attrib, entity};
use crate::parasolid::StreamHeader;
use cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves;

/// The SLDPRT identity profile of the stream driver: one `sldprt:brep` scope
/// and one kind text for each identity role. Stream pcurves take a kind apart
/// from the pcurves the boundary derivation mints.
struct DriverIdentityProfile {
    /// Whether a carrier is keyed by its record rather than its ordinal.
    by_record: bool,
}

/// The profile of a current decode: a carrier keeps its identity through a
/// write that renumbers the records of an unchanged order.
static CURRENT_IDENTITY: DriverIdentityProfile = DriverIdentityProfile { by_record: false };

/// The profile of a stored state: a record that two stored states of one site
/// hold has one carrier identity in both.
static STATE_IDENTITY: DriverIdentityProfile = DriverIdentityProfile { by_record: true };

impl XtIdentityProfile for DriverIdentityProfile {
    fn format(&self) -> &str {
        super::identity::SLDPRT_IDENTITY.format()
    }

    fn kind(&self, kind: XtIdentityKind) -> &'static str {
        match kind {
            XtIdentityKind::Coedge => "coedge",
            XtIdentityKind::NurbsPcurve | XtIdentityKind::Pcurve => "stream-pcurve",
            other => other.parasolid_name(),
        }
    }

    fn scope(&self, role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        super::identity::SLDPRT_IDENTITY.scope(role)
    }

    fn stream_name(&self, ordinal: usize, kind_label: &str) -> Result<StreamName, CodecError> {
        super::identity::SLDPRT_IDENTITY.stream_name(ordinal, kind_label)
    }

    fn carrier_key(&self, ordinal: usize, xmt: Option<u32>) -> CarrierKey {
        match (self.by_record, xmt) {
            (false, _) => CarrierKey::Ordinal(ordinal),
            (true, Some(xmt)) => CarrierKey::Record(xmt),
            (true, None) => CarrierKey::Unrecorded(ordinal),
        }
    }
}

/// The SLDPRT identity and annotation profiles of the stream driver for a
/// `read` decode.
fn profiles(read: SiteRead) -> XtProfiles<'static> {
    let identity = match read {
        SiteRead::StoredState => &STATE_IDENTITY,
        SiteRead::Current => &CURRENT_IDENTITY,
    };
    XtProfiles::new(identity, &super::identity::SLDPRT_ANNOTATION)
}

/// The stream form a SLDPRT transmit description names.
fn stream_kind(header: &StreamHeader) -> XtKind {
    match description_kind(header.description.as_bytes()) {
        DescriptionKind::Partition => XtKind::Partition,
        DescriptionKind::Deltas => XtKind::Deltas,
        DescriptionKind::Plain => XtKind::Plain,
        DescriptionKind::Mesh | DescriptionKind::Unresolved => XtKind::Unresolved,
    }
}

/// One body stream of a site: its bytes, its header, and the name of the
/// stream alone that its given-up parts name.
/// One Parasolid body stream (`bytes`, `header`, site `stream`) and any
/// immediately following `: MESH FILE` stream payload for received mesh facets.
#[derive(Clone)]
pub(crate) struct BodyStream<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) header: &'a StreamHeader,
    pub(crate) stream: StreamName,
    pub(crate) mesh_file: Option<&'a [u8]>,
}

impl<'a> BodyStream<'a> {
    /// Wrap one Parasolid body stream without an attached `: MESH FILE`.
    pub(crate) fn new(bytes: &'a [u8], header: &'a StreamHeader, stream: StreamName) -> Self {
        Self {
            bytes,
            header,
            stream,
            mesh_file: None,
        }
    }

    /// Attach the `: MESH FILE` stream payload whose `PSM_MESH` records supply
    /// received `MESH` faces in this stream.
    pub(crate) fn with_mesh_file(mut self, mesh_file: Option<&'a [u8]>) -> Self {
        self.mesh_file = mesh_file;
        self
    }
}

/// Decode one site's body streams through the shared XT driver.
///
/// # Errors
///
/// Propagates the driver's resource and semantic refusals.
pub(crate) fn decode_bodies(
    ctx: &DecodeContext<'_>,
    bodies: &[BodyStream<'_>],
    stream: &StreamName,
) -> Result<Brep, CodecError> {
    decode_bodies_with_solves(ctx, bodies, stream, None)
}

/// Outcome of decoding a written state transmit after a single reframing check.
pub(crate) enum WrittenDecode {
    /// Reframing succeeded; inner holds the decoded B-rep or non-fatal failure reason.
    Decoded(Result<Box<Brep>, String>),
    /// Reframing the written transmit failed.
    Reframe,
}

/// Decode a written state transmit and drop `written` as soon as the XT
/// driver has built its owned IR and given-up parts, freeing the raw transmit
/// buffer before boundary completion and support projection.
pub(crate) fn decode_written_with_solves(
    ctx: &DecodeContext<'_>,
    written: cadmpeg_parasolid::deltas::replay::Written,
    stream: &StreamName,
    solves: &ReplaySolves,
) -> Result<WrittenDecode, CodecError> {
    solves.with_projections(|| {
        let prefix = {
            let Ok(records) = written.records() else {
                return Ok(WrittenDecode::Reframe);
            };
            let header = match crate::parasolid::stream_header(records.source()) {
                Ok(Some(header)) => header,
                Ok(None) => {
                    return Ok(WrittenDecode::Decoded(Err(
                        "the state transmit has no header".to_owned(),
                    )))
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => return Ok(WrittenDecode::Decoded(Err(error.to_string()))),
            };
            let bodies = [BodyStream::new(records.source(), &header, stream.clone())];
            match decode_site_prefix(ctx, &bodies, stream, Some(solves), Some(records), false) {
                Ok(prefix) => prefix,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => return Ok(WrittenDecode::Decoded(Err(error.to_string()))),
            }
        };
        drop(written);
        match prefix {
            Ok(prefix) => match decode_site_suffix(ctx, stream, Some(solves), prefix) {
                Ok(brep) => Ok(WrittenDecode::Decoded(Ok(Box::new(brep)))),
                Err(error @ CodecError::ResourceLimit(_)) => Err(error),
                Err(error) => Ok(WrittenDecode::Decoded(Err(error.to_string()))),
            },
            Err(refused) => Ok(WrittenDecode::Decoded(Ok(Box::new(refused)))),
        }
    })
}

/// Share repeated support projections within this site. Only a site with
/// saved states keeps its solves for replay.
///
/// # Errors
///
/// Propagates the driver's resource and semantic refusals.
pub(crate) fn decode_bodies_for_sketch(
    ctx: &DecodeContext<'_>,
    body: &BodyStream<'_>,
    stream: &StreamName,
) -> Result<Brep, CodecError> {
    let bodies = std::slice::from_ref(body);
    Arc::new(Projections::default()).scope(|| {
        let prefix = match decode_site_prefix(ctx, bodies, stream, None, None, true)? {
            Ok(prefix) => prefix,
            Err(brep) => return Ok(brep),
        };
        if crate::resolved_features::sketch_projection::kernel_snapshot_kind(
            body.header,
            &prefix.decode.ir.geometry.bodies,
            prefix.extras.stats.synthetic_body_grouping,
        )
        .is_some()
        {
            return Ok(Brep::from_site(prefix.decode, prefix.extras, None));
        }
        decode_site_suffix(ctx, stream, None, prefix)
    })
}

pub(crate) fn decode_bodies_with_solves(
    ctx: &DecodeContext<'_>,
    bodies: &[BodyStream<'_>],
    stream: &StreamName,
    solves: Option<&ReplaySolves>,
) -> Result<Brep, CodecError> {
    let decode = || decode_site(ctx, bodies, stream, solves, None);
    match solves {
        Some(solves) => solves.with_projections(decode),
        None => Arc::new(Projections::default()).scope(decode),
    }
}

/// What one decode of a site's streams reads.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SiteRead {
    /// The site's current records, with their attributes and groups, and
    /// the intersection pcurves and support-UV lanes the decode derives.
    #[default]
    Current,
    /// A stored state that the replay of a site writes: its records keep no
    /// attribute or group, and it derives no intersection pcurve or
    /// support-UV lane that its stream does not store.
    StoredState,
}

struct DecodedSitePrefix {
    decode: cadmpeg_parasolid::xt::XtDecode,
    extras: HostExtras,
    notes: Vec<LossNote>,
    attribute_annotations: Option<AnnotationBuilder>,
    facts: entity::Facts,
    face_heads: BTreeMap<u32, BTreeSet<u32>>,
}

/// Framed records select the stored-state identity and projection rules.
/// Current sites supply their body streams directly.
fn decode_site<'a>(
    ctx: &DecodeContext<'_>,
    bodies: &[BodyStream<'a>],
    stream: &StreamName,
    solves: Option<&ReplaySolves>,
    records: Option<cadmpeg_parasolid::records::PrimaryRecords<'a>>,
) -> Result<Brep, CodecError> {
    match decode_site_prefix(ctx, bodies, stream, solves, records, false)? {
        Ok(prefix) => decode_site_suffix(ctx, stream, solves, prefix),
        Err(refused) => Ok(refused),
    }
}

fn decode_site_prefix<'a>(
    ctx: &DecodeContext<'_>,
    bodies: &[BodyStream<'a>],
    stream: &StreamName,
    solves: Option<&ReplaySolves>,
    records: Option<cadmpeg_parasolid::records::PrimaryRecords<'a>>,
    sketch_snapshot: bool,
) -> Result<Result<DecodedSitePrefix, Brep>, CodecError> {
    let read = if records.is_some() {
        SiteRead::StoredState
    } else {
        SiteRead::Current
    };
    for body in bodies {
        crate::parasolid::header_body(body.bytes, body.header)?;
    }
    let streams: Vec<XtStream<'_>> = bodies
        .iter()
        .map(|body| XtStream {
            bytes: body.bytes,
            origin: XtOrigin {
                carrier: Carrier::new(stream.as_str().to_owned()),
                offset: 0,
                compressed: false,
            },
            kind: stream_kind(body.header),
            schema: Some(&body.header.schema),
            mesh_file: body.mesh_file,
        })
        .collect();
    let mut host = SldprtXtHost {
        section: Some(stream.clone()),
        read,
        inputs: bodies
            .iter()
            .map(|body| StreamInput {
                body_offset: body.header.body_offset,
                deltas: crate::parasolid::is_deltas_stream(body.header),
                part_stream: body.stream.clone(),
            })
            .collect(),
        solves: solves.cloned(),
        sketch_header: sketch_snapshot
            .then(|| bodies.first().map(|b| b.header.clone()))
            .flatten(),
        ..SldprtXtHost::default()
    };
    let mut xt_host = XtHost {
        profiles: profiles(read),
        stream_base: 0,
        container_stream: StreamHandle::new(stream.clone()),
        codec_format: cadmpeg_ir::codec_id!("sldprt"),
        part_codec: "sldprt",
        profile: &ParasolidFixedLayout,
        hooks: &mut host,
    };
    let result = match records {
        Some(records) => {
            cadmpeg_parasolid::xt::driver::decode_partition(ctx, &streams[0], records, &mut xt_host)
        }
        None => cadmpeg_parasolid::xt::driver::decode(ctx, &streams, &mut xt_host),
    };
    let decode = match result? {
        Ok(decode) => decode,
        Err(refused) => {
            if host.extras.stats.source_entity_records == 0 {
                host.extras.stats.source_entity_records = bodies
                    .iter()
                    .map(|body| {
                        let records =
                            cadmpeg_parasolid::xt::emitted::topology::nodes::sequence(body.bytes);
                        stream_entity_facts(body.bytes, body.header.body_offset, records.as_ref())
                            .entity_count
                    })
                    .sum();
            }
            return Ok(Err(Brep {
                given_up: refused.given_up,
                ..Brep::from_site(empty_decode(), host.extras, None)
            }));
        }
    };
    let mut decode = decode;
    decode.ir.source = None;
    let mut extras = host.extras;
    let mut given_up = std::mem::take(&mut decode.given_up);
    extras.losses.extend(decode.give_up_parts(
        ctx,
        |index| streams.get(index).map(|stream| stream.bytes),
        |fact| {
            super::xt_loss::xt_loss(fact).unwrap_or_else(|| {
                crate::loss::SldprtLossCode::TopologyNotTransferred
                    .note("the record has no neutral transfer")
            })
        },
        &mut given_up,
    )?);
    decode.given_up = given_up;
    Ok(Ok(DecodedSitePrefix {
        decode,
        extras,
        notes: host.notes,
        attribute_annotations: host.attribute_annotations,
        facts: host.facts,
        face_heads: host.face_heads,
    }))
}

fn decode_site_suffix(
    ctx: &DecodeContext<'_>,
    stream: &StreamName,
    solves: Option<&ReplaySolves>,
    prefix: DecodedSitePrefix,
) -> Result<Brep, CodecError> {
    let DecodedSitePrefix {
        mut decode,
        mut extras,
        mut notes,
        mut attribute_annotations,
        facts,
        face_heads,
    } = prefix;
    let body_linear_precision = held_body_linear_precision(&decode);
    release_retained_streams(&mut decode);
    prune_unreferenced_carriers(ctx, &mut decode, &mut extras)?;
    derive_boundaries(ctx, solves, &mut decode, stream, &mut extras)?;
    cadmpeg_parasolid::xt::project::retain_live_annotations(
        &decode.ir,
        &decode.unknowns,
        &mut decode.annotations,
    );
    let cleared =
        cadmpeg_parasolid::xt::emitted::project::site::clear_off_contract_support_pcurves_with_solves(
            ctx,
            &mut decode.ir,
            solves,
        )?;
    if cleared > 0 {
        extras.losses.push(crate::loss::SldprtLossCode::GeometryPcurveNotTransferred.note(format!(
            "{cleared} intersection support pcurve(s) whose ends miss the solved curve are not transferred."
        )));
    }
    cadmpeg_parasolid::xt::carrier::blend::state_blend_supports_in_rail_order_with_solves(
        ctx,
        &mut decode.ir,
        &decode.completed_rail_orders,
        solves,
    )?;
    select_spindle_sheets(ctx, &mut decode.ir, &mut extras.losses)?;
    let primary_facts = &decode.losses;
    extras.losses.extend(
        primary_facts
            .primary
            .iter()
            .filter_map(super::xt_loss::xt_loss),
    );
    extras.losses.extend(
        decode
            .projection_issues
            .iter()
            .map(super::xt_loss::project_issue_loss),
    );
    extras.losses.extend(
        primary_facts
            .native
            .iter()
            .chain(&primary_facts.transfer)
            .filter_map(super::xt_loss::xt_loss),
    );
    extras.losses.append(&mut notes);
    extras
        .losses
        .extend(super::xt_loss::budget_loss(&decode.stats));
    extras
        .losses
        .extend(super::xt_loss::intersection_rejection_loss(&decode.stats));
    if let Some(annotations) = attribute_annotations.take() {
        decode.annotations.append(annotations.build())?;
    }
    count_untyped_carriers(&decode.ir.geometry, &mut extras);
    bind_entity_facts(
        &decode.ir.geometry,
        &mut extras,
        (facts, &face_heads),
        stream,
    );
    Ok(Brep::from_site(decode, extras, body_linear_precision))
}

fn select_spindle_sheets(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::torus_sheet::spindle_sheet_selections;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::ProceduralSurfaceId;

    for selection in spindle_sheet_selections(ir, ctx)? {
        let surface = selection.surface;
        let sheet = match selection.sheet {
            Ok(sheet) => sheet,
            Err(reason) => {
                losses.push(
                    crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved.note(format!(
                        "torus surface {surface} carries no sheet selection: {reason}"
                    )),
                );
                continue;
            }
        };
        let id = ProceduralSurfaceId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "brep", "torus-sheet"),
            u64_from_index(ir.geometry.procedural_surfaces.len()),
        );
        let procedural = ProceduralSurface::new(
            id,
            ProceduralSurfaceDefinition::DegenerateTorus {
                select_outer: sheet.select_outer(),
            },
            None,
        );
        if let Err(error) = ir
            .geometry
            .add_procedural_surfaces(vec![(surface.clone(), procedural)])?
        {
            losses.push(
                crate::loss::SldprtLossCode::SurfaceTorusSheetUnresolved.note(format!(
                    "torus surface {surface}: sheet selection was refused: {error}"
                )),
            );
        } else if let Some(reason) = selection.assumption {
            losses.push(
                crate::loss::SldprtLossCode::SurfaceTorusSheetAssumed.note(format!(
                    "torus surface {surface} is assumed to be the nearer, {} sheet: {reason}",
                    sheet.name()
                )),
            );
        }
    }
    Ok(())
}

/// The largest linear precision the site's held bodies state, where one of
/// them states one: the driver states the part tolerance from them and a
/// resolution fact for each body that states none.
fn held_body_linear_precision(
    decode: &cadmpeg_parasolid::xt::XtDecode,
) -> Option<cadmpeg_ir::scalar::PositiveLength> {
    use cadmpeg_parasolid::xt::issue::XtLoss;
    let unusable = decode
        .losses
        .native
        .iter()
        .filter(|fact| {
            matches!(
                fact,
                XtLoss::BodyResolutionInvalid { .. } | XtLoss::BodyResolutionUnread { .. }
            )
        })
        .count();
    (decode.ir.geometry.bodies.len() > unusable).then_some(decode.ir.tolerances.linear)
}

/// The result of a decode that read no stream.
fn empty_decode() -> cadmpeg_parasolid::xt::XtDecode {
    cadmpeg_parasolid::xt::XtDecode {
        ir: CadIr::empty(),
        annotations: cadmpeg_ir::Annotations::default(),
        unknowns: Vec::new(),
        untyped: Vec::new(),
        remainder: Vec::new(),
        projection_issues: Vec::new(),
        losses: cadmpeg_parasolid::xt::driver::XtLossFacts::default(),
        stats: cadmpeg_parasolid::xt::driver::XtStats::default(),
        given_up: Vec::new(),
        parts: None,
        chart_edges: std::collections::BTreeMap::new(),
        blend_boundaries: BlendBoundaries::default(),
        bounded_charts: std::collections::BTreeMap::new(),
        completed_rail_orders: cadmpeg_parasolid::xt::carrier::blend::CompletedRailOrders::default(
        ),
    }
}

/// Drop the carriers that no emitted face, edge, or construction uses, and
/// state one loss for them.
///
/// # Errors
///
/// Propagates the nesting refusal of the reference walk.
fn prune_unreferenced_carriers(
    ctx: &DecodeContext<'_>,
    decode: &mut cadmpeg_parasolid::xt::XtDecode,
    extras: &mut HostExtras,
) -> Result<(), CodecError> {
    use cadmpeg_parasolid::xt::project::{prune_unreferenced_carriers, retain_live_annotations};
    let pruned = prune_unreferenced_carriers(ctx, &mut decode.ir, &decode.unknowns)?;
    if pruned.surfaces == 0 && pruned.curves == 0 {
        return Ok(());
    }
    retain_live_annotations(&decode.ir, &decode.unknowns, &mut decode.annotations);
    extras.losses.push(
        crate::loss::SldprtLossCode::GeometryCarrierNotTransferred.note(format!(
            "{} surface carrier(s) and {} curve carrier(s) that no emitted face, edge, or \
             construction references are not transferred.",
            pruned.surfaces, pruned.curves
        )),
    );
    Ok(())
}

/// Count the faces and edges whose support carrier stays opaque.
fn count_untyped_carriers(model: &cadmpeg_ir::document::Topology, extras: &mut HostExtras) {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    let opaque_surfaces: BTreeSet<&str> = model
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
        .map(|surface| surface.id.as_str())
        .collect();
    let opaque_curves: BTreeSet<&str> = model
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            )
        })
        .map(|curve| curve.id.as_str())
        .collect();
    let faces = model
        .faces
        .iter()
        .filter(|face| opaque_surfaces.contains(face.surface.as_str()))
        .count();
    let edges = model
        .edges
        .iter()
        .filter(|edge| {
            edge.curve()
                .is_some_and(|curve| opaque_curves.contains(curve.as_str()))
        })
        .count();
    extras.stats.unknown_surface_faces += faces;
    extras.stats.unknown_curve_edges += edges;
}

/// The header facts of one offered stream.
struct StreamInput {
    /// Offset of the node sequence after the transmit header.
    body_offset: usize,
    /// The stream is a deltas overlay.
    deltas: bool,
    /// The name of the stream alone that its given-up parts name.
    part_stream: StreamName,
}

/// The SLDPRT host state one shared decode reads and fills.
#[derive(Default)]
struct SldprtXtHost {
    /// The container section every offered stream belongs to.
    section: Option<StreamName>,
    /// What the decode reads of the streams.
    read: SiteRead,
    inputs: Vec<StreamInput>,
    facts: entity::Facts,
    /// The faces whose attribute chain starts at each node, by chain head.
    face_heads: BTreeMap<u32, BTreeSet<u32>>,
    admitted_entities: u64,
    attributes: Vec<StreamAttributes>,
    groups: Vec<StreamGroups>,
    attribute_annotations: Option<AnnotationBuilder>,
    notes: Vec<LossNote>,
    extras: HostExtras,
    solves: Option<ReplaySolves>,
    sketch_header: Option<crate::parasolid::StreamHeader>,
}

impl XtHostHooks for SldprtXtHost {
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
            cadmpeg_core::dialect::DialectLayers::of(
                cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                    "sldprt:unknown"
                )),
            ),
            BTreeMap::new(),
        ))
    }

    fn admit_entities(&mut self, ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<(), CodecError> {
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut self.admitted_entities,
            "admit SLDPRT B-rep entity",
        )
    }

    fn extract_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        let mut preparse = if self.read == SiteRead::Current {
            let sources: Vec<(usize, &[u8])> = parsed
                .iter()
                .map(|(index, stream)| (index, stream.source))
                .collect();
            if sources.len() > 1 {
                let parse_one = |pos: usize| {
                    let (_, bytes) = sources[pos];
                    Ok::<_, CodecError>((
                        cadmpeg_parasolid::xt::attribute::attribute_facts(bytes)?,
                        cadmpeg_parasolid::xt::attribute::omitted_entity_51_xmts(bytes),
                    ))
                };
                let ordered = cadmpeg_core::parallelism::Schedule {
                    serial_span: std::time::Duration::ZERO,
                    ..cadmpeg_core::parallelism::Schedule::default()
                }
                .ordered(
                    sources.len(),
                    parse_one,
                    || Some(()),
                    |(), pos| parse_one(pos),
                );
                ordered
                    .serial
                    .into_iter()
                    .chain(ordered.parallel)
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        preparse.reverse();
        for (index, stream) in parsed.iter() {
            let graph = &stream.graph;
            self.extras.stats.source_entity_records += graph.nodes().count();
            if self.read == SiteRead::StoredState {
                if let Some(input) = self.inputs.get(index).filter(|input| !input.deltas) {
                    let facts = stream_identity_facts(
                        stream.source,
                        input.body_offset,
                        parsed.primary(index),
                    );
                    super::site::append_entity_facts(&mut self.facts, facts);
                }
                continue;
            }
            for (kind, target) in [
                (NodeKind::Face, &mut self.extras.face_bridge_sequences),
                (NodeKind::Edge, &mut self.extras.edge_use_sequences),
                (NodeKind::Vertex, &mut self.extras.vertex_use_sequences),
            ] {
                target.extend(
                    graph
                        .of_kind(kind)
                        .filter_map(|node| Some((node.node_id()?, node.xmt()))),
                );
            }
            for face in graph.of_kind(NodeKind::Face) {
                let head = face
                    .attribute_field_offset()
                    .and_then(|mut at| cadmpeg_parasolid::pointer::read_at(stream.source, &mut at));
                if let Some(head) = head.filter(|head| *head > 1) {
                    self.face_heads.entry(head).or_default().insert(face.xmt());
                }
            }
            if let Some(input) = self.inputs.get(index).filter(|input| !input.deltas) {
                let mut facts =
                    stream_entity_facts(stream.source, input.body_offset, parsed.primary(index));
                for color in &mut facts.face_colors {
                    color.stream_order = index;
                }
                super::site::append_entity_facts(&mut self.facts, facts);
            }
            if self.read != SiteRead::Current {
                continue;
            }
            let extras = parsed
                .primary(index)
                .map(extras_from_records)
                .unwrap_or_default();
            if !extras.groups.is_empty() {
                self.groups.push(stream_groups(graph, index, &extras));
            }
            let (facts, omitted) = match preparse.pop() {
                Some(pre) => pre,
                None => (
                    cadmpeg_parasolid::xt::attribute::attribute_facts_with_primary(
                        stream.source,
                        parsed.primary(index).filter(|r| r.is_terminated()),
                    )?,
                    cadmpeg_parasolid::xt::attribute::omitted_entity_51_xmts(stream.source),
                ),
            };
            self.attributes.push(stream_attributes_with_preparsed(
                graph, index, facts, &omitted,
            )?);
        }
        if self.read == SiteRead::Current {
            for sequences in [
                &mut self.extras.face_bridge_sequences,
                &mut self.extras.edge_use_sequences,
                &mut self.extras.vertex_use_sequences,
            ] {
                sequences.sort_unstable();
                sequences.dedup();
            }
        }
        Ok(())
    }

    fn stream_name(
        &self,
        _stream_index: usize,
        _stream: &XtStream<'_>,
    ) -> Option<cadmpeg_ir::StreamName> {
        self.section.clone()
    }

    fn part_stream_name(
        &self,
        stream_index: usize,
        _stream: &XtStream<'_>,
    ) -> Option<cadmpeg_ir::StreamName> {
        Some(self.inputs.get(stream_index)?.part_stream.clone())
    }

    fn ring_partners(&self) -> cadmpeg_parasolid::xt::project::RingPartners {
        cadmpeg_parasolid::xt::project::RingPartners::Required
    }

    fn dummy_fin_end(&self) -> cadmpeg_parasolid::xt::topology::DummyFinEnd {
        cadmpeg_parasolid::xt::topology::DummyFinEnd::VertexFinRing
    }

    fn unpaired_fin_link(&self) -> cadmpeg_parasolid::xt::topology::UnpairedFinLink {
        cadmpeg_parasolid::xt::topology::UnpairedFinLink::BackwardRing
    }

    fn absent_limit(&self) -> cadmpeg_parasolid::xt::carrier::intersection::AbsentLimit {
        cadmpeg_parasolid::xt::carrier::intersection::AbsentLimit::ChartEnd
    }

    fn completes_boundaries(&self) -> bool {
        true
    }

    fn chart_edge_tolerance(&self) -> bool {
        true
    }

    fn shell_roles_unresolved(
        &mut self,
        region: &cadmpeg_ir::ids::RegionId,
        proven: &[(
            cadmpeg_ir::ids::ShellId,
            cadmpeg_parasolid::xt::topology::shell_roles::ShellRole,
        )],
    ) {
        use cadmpeg_parasolid::xt::topology::shell_roles::ShellRole;
        let proven = proven
            .iter()
            .map(|(shell, role)| {
                let role = match role {
                    ShellRole::Exterior => "exterior",
                    ShellRole::Cavity => "cavity",
                };
                format!("{shell} {role}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let proven = if proven.is_empty() {
            "no shell role".to_owned()
        } else {
            proven
        };
        self.notes.push(
            crate::loss::SldprtLossCode::TopologyShellRoleUnstated.note(format!(
                "{region} keeps its shells in source order with unresolved roles. Stored face chains prove {proven}."
            )),
        );
    }

    fn requires_stored_ownership(&self) -> bool {
        true
    }

    fn keeps_loops_before_chain_cut(&self) -> bool {
        true
    }

    fn body_hierarchy_derived(&mut self, source: cadmpeg_parasolid::xt::project::DerivedBodyKind) {
        use cadmpeg_parasolid::xt::project::DerivedBodyKind;
        let stats = &mut self.extras.stats;
        stats.synthetic_body_grouping = true;
        match source {
            DerivedBodyKind::Agreed(_) => stats.derived_kind.agreed = true,
            DerivedBodyKind::Disagree => stats.derived_kind.disagree = true,
            DerivedBodyKind::Absent => stats.derived_kind.absent = true,
        }
    }

    fn derive_intersection_lanes(&self) -> bool {
        self.read != SiteRead::StoredState
    }

    fn record_provenance(&self) -> bool {
        self.read != SiteRead::StoredState
    }

    fn skip_lane_completion_for_bodies(&self, bodies: &[cadmpeg_ir::topology::Body]) -> bool {
        self.sketch_header.as_ref().is_some_and(|header| {
            crate::resolved_features::sketch_projection::kernel_snapshot_kind(
                header,
                bodies,
                self.extras.stats.synthetic_body_grouping,
            )
            .is_some()
        })
    }

    fn apply_body_selection(&mut self, _ir: &mut CadIr) -> Result<(), CodecError> {
        Ok(())
    }

    fn attach_native(
        &mut self,
        _ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        _annotations: &mut AnnotationBuilder,
        _unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        let labels: BTreeMap<usize, String> = self
            .attributes
            .iter()
            .map(|stream| stream.ordinal)
            .chain(self.groups.iter().map(|stream| stream.ordinal))
            .filter(|ordinal| *ordinal > 0)
            .map(|ordinal| (ordinal, format!("s{ordinal}")))
            .collect();
        let decomposed = BTreeMap::new();
        attach_groups(
            ir,
            profiles(self.read),
            &labels,
            std::mem::take(&mut self.groups),
            &decomposed,
        )?;
        let annotations = self
            .attribute_annotations
            .get_or_insert_with(AnnotationBuilder::new);
        let unresolved = attach_attributes(
            ir,
            annotations,
            profiles(self.read),
            &labels,
            std::mem::take(&mut self.attributes),
            &decomposed,
        )?;
        self.notes.extend(unresolved.iter().map(|(_, fact)| {
            crate::loss::SldprtLossCode::MetadataAttributeUnresolved
                .note(super::xt_loss::attribute_fact_message(fact))
        }));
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
        if unknown.data().is_some() {
            return Ok(());
        }
        ctx.retain_bytes(
            u64_from_index(stream.bytes.len()),
            "retain SLDPRT Parasolid stream bytes",
        )?;
        unknown.retain_data(stream.bytes.to_vec());
        Ok(())
    }

    fn fit_workers(
        &self,
        requested: usize,
    ) -> Option<cadmpeg_parasolid::xt::emitted::replay_solves::FitWorkers<'_>> {
        self.solves
            .as_ref()
            .map(|solves| solves.fit_workers(requested))
    }

    fn replay_solves(
        &self,
    ) -> Option<&cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves> {
        self.solves.as_ref()
    }
}

/// Leave opaque carriers unbound and drop the driver's whole-stream records.
///
/// The container section retains the stream bytes, and the caller binds every
/// unbound opaque carrier to that section record.
fn release_retained_streams(decode: &mut cadmpeg_parasolid::xt::XtDecode) {
    let retained: std::collections::HashSet<&str, cadmpeg_ir::index::FastBuildHasher> = decode
        .unknowns
        .iter()
        .map(|record| record.id().as_str())
        .collect();
    for surface in &mut decode.ir.geometry.surfaces {
        if let Some(record) = super::site::surface_opaque_record(&mut surface.geometry) {
            *record = None;
        }
    }
    for curve in &mut decode.ir.geometry.curves {
        if let Some(record) = super::site::curve_opaque_record(&mut curve.geometry) {
            *record = None;
        }
    }
    for procedural in &mut decode.ir.geometry.procedural_curves {
        procedural.edit_definition(|definition| {
            if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Unknown {
                record,
                ..
            } = definition
            {
                *record = None;
            }
        });
    }
    for procedural in &mut decode.ir.geometry.procedural_surfaces {
        procedural.edit_definition(|definition| {
            if let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Unknown { record, .. } =
                definition
            {
                *record = None;
            }
        });
    }
    decode.untyped.clear();
    decode
        .annotations
        .retain_provenance(|id| !retained.contains(id));
    let mut annotations = AnnotationBuilder::resume(std::mem::take(&mut decode.annotations));
    annotations.retain_exactness(|id| !retained.contains(id));
    decode.annotations = annotations.build();
    drop(retained);
    decode.unknowns.clear();
}

/// Face and body persistent-identity payloads of one stored-state stream.
fn stream_identity_facts(
    payload: &[u8],
    body_offset: usize,
    records: Option<&cadmpeg_parasolid::records::PrimaryRecords<'_>>,
) -> entity::Facts {
    let body = payload.get(body_offset..).unwrap_or_default();
    let records = records.filter(|records| records.is_terminated());
    let attributes = records
        .and_then(attrib::Records::from_nodes)
        .unwrap_or_else(|| attrib::Records::scan(body));
    entity::Facts {
        face_payloads: attrib::face_payloads(&attributes),
        body_payloads: attrib::body_payloads(&attributes),
        ..entity::Facts::default()
    }
}

/// The `SolidWorks` attribute facts of one partition or plain stream.
fn stream_entity_facts(
    payload: &[u8],
    body_offset: usize,
    records: Option<&cadmpeg_parasolid::records::PrimaryRecords<'_>>,
) -> entity::Facts {
    let body = payload.get(body_offset..).unwrap_or_default();
    let records = records.filter(|records| records.is_terminated());
    let attributes = records
        .and_then(attrib::Records::from_nodes)
        .unwrap_or_else(|| attrib::Records::scan(body));
    let entities =
        records.and_then(|records| entity::NodeEntities::from_nodes(records, body_offset));
    entity::metadata(body, false, &attributes, entities)
}

/// Bind the site's colour, identity, key, and modifier facts to the decoded
/// faces and bodies.
fn bind_entity_facts(
    model: &cadmpeg_ir::document::Topology,
    extras: &mut HostExtras,
    (mut facts, face_heads): (entity::Facts, &BTreeMap<u32, BTreeSet<u32>>),
    stream: &StreamName,
) {
    extras.body_modifiers =
        super::site::unique_body_modifiers(std::mem::take(&mut facts.body_modifiers));
    let (face_colors, conflicting) = super::site::unique_face_colors(
        std::mem::take(&mut facts.face_colors),
        std::mem::take(&mut facts.face_color_versions),
    );
    extras.stats.unresolved_face_colors = facts.unresolved_face_colors + conflicting;
    extras.face_colors = face_colors
        .into_iter()
        .map(|value| OwnedFaceColor {
            value,
            source_stream: stream.clone(),
            site_key: None,
        })
        .collect();
    let face_by_attr: std::collections::HashMap<u32, u32> = if extras.face_colors.is_empty() {
        std::collections::HashMap::new()
    } else {
        let mut map: std::collections::HashMap<u32, u32> = model
            .faces
            .iter()
            .filter_map(|face| {
                let attr = face
                    .id
                    .as_str()
                    .strip_prefix("sldprt:brep:face#")?
                    .parse()
                    .ok()?;
                Some((attr, attr))
            })
            .collect();
        for (head, faces) in face_heads {
            if let ([face], false) = (
                faces.iter().copied().collect::<Vec<_>>().as_slice(),
                map.contains_key(head),
            ) {
                map.insert(*head, *face);
            }
        }
        map
    };
    super::site::bind_face_facts(&model.faces, extras, &mut facts, &face_by_attr);
    super::site::bind_body_facts(&model.bodies, extras, &mut facts);
}

/// Charges each derived entity against the decode budget.
struct Admission<'a, 'ctx>(&'a DecodeContext<'ctx>);

impl cadmpeg_parasolid::xt::emitted::project::EdgeAdmission for Admission<'_, '_> {
    fn admit_entity(&mut self) -> Result<(), CodecError> {
        super::site::admit_brep_entity(self.0)
    }
}

/// Complete the boundary of the decoded model
/// ([`cadmpeg_parasolid::xt::emitted::project::site::complete_boundaries`])
/// and state what the completion approximated or refused.
///
/// # Errors
///
/// Propagates the budget refusal and the derived-identity refusals.
fn derive_boundaries(
    ctx: &DecodeContext<'_>,
    solves: Option<&ReplaySolves>,
    decode: &mut cadmpeg_parasolid::xt::XtDecode,
    stream: &StreamName,
    extras: &mut HostExtras,
) -> Result<(), CodecError> {
    let completion = cadmpeg_parasolid::xt::emitted::project::site::complete_boundaries(
        ctx,
        solves,
        decode,
        &super::identity::SldprtProjectionPolicy,
        stream,
        &mut Admission(ctx),
    )?;
    let cadmpeg_parasolid::xt::emitted::project::site::BoundaryCompletion {
        blends,
        derived,
        approximations,
        ..
    } = completion;
    let model = &decode.ir.geometry;
    extras
        .losses
        .extend(blends.issues.iter().map(blend_cache_loss));
    if blends.dropped.support > 0 {
        extras.losses.push(crate::loss::SldprtLossCode::GeometryPcurveNotTransferred.note(format!(
            "{} intersection support pcurve(s) on a newly cached blend do not move to the cache parameters and are not transferred.",
            blends.dropped.support
        )));
    }
    if blends.dropped.coedges > 0 {
        extras.losses.push(crate::loss::SldprtLossCode::GeometryPcurveNotTransferred.note(format!(
            "{} coedge(s) of a face on a newly cached blend give up a pcurve that does not move to the cache parameters by inversion of the edge curve.",
            blends.dropped.coedges
        )));
    }
    extras.stats.ambiguous_pcurve_parameters += derived.ambiguous_pcurve_parameters;
    extras.stats.off_surface_nurbs_pcurves += derived.off_surface_nurbs_pcurves;
    for record in derived.refusals {
        extras.losses.push(crate::loss::spline_lane_refusal(record));
    }
    extras.stats.tolerant_edges_without_curve += model
        .edges
        .iter()
        .filter(|edge| edge.tolerance.is_some() && edge.curve().is_none())
        .count();
    extras.approximations.measure_model(model, solves)?;
    for event in chart_approximations(&model.curves, &model.procedural_curves) {
        extras.approximations.record(event);
    }
    for event in approximations {
        extras.approximations.record(event);
    }
    extras.losses.extend(extras.approximations.take_notes());
    Ok(())
}

/// One approximation event for each surface-intersection curve whose carrier
/// is its stored chart cache (`sldprt.md` §7.3), with the fit tolerance of that
/// cache.
fn chart_approximations(
    curves: &[cadmpeg_ir::geometry::Curve],
    procedural_curves: &[cadmpeg_ir::geometry::ProceduralCurve],
) -> Vec<cadmpeg_parasolid::xt::emitted::project::ApproximationEvent> {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_parasolid::xt::emitted::project::ApproximationEvent;
    let charted: std::collections::HashSet<&str, cadmpeg_ir::index::FastBuildHasher> = curves
        .iter()
        .filter_map(|curve| match &curve.geometry {
            CurveGeometry::Procedural {
                construction,
                cache: Some(_),
            } => Some(construction.as_str()),
            _ => None,
        })
        .collect();
    procedural_curves
        .iter()
        .filter(|procedural| charted.contains(procedural.id.as_str()))
        .filter(|procedural| {
            matches!(
                procedural.definition(),
                ProceduralCurveDefinition::Intersection { .. }
            )
        })
        .map(|procedural| {
            ApproximationEvent::Intersection(
                procedural
                    .definition()
                    .stated_cache_fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            )
        })
        .collect()
}

/// The loss of what the blend cache completion states about one face.
fn blend_cache_loss(
    issue: &cadmpeg_parasolid::xt::emitted::project::site::BlendCacheIssue,
) -> LossNote {
    use cadmpeg_parasolid::xt::emitted::project::site::BlendCacheIssue;
    match issue {
        BlendCacheIssue::Approximate {
            face,
            radius,
            miss,
            at_vertex,
            allowed,
        } => {
            let at = if *at_vertex {
                "a face vertex"
            } else {
                "a point sampled on the face's edges"
            };
            crate::loss::SldprtLossCode::GeometryCarrierApproximated.note(format!(
                "{face}: the cache of the rolling-ball blend of radius {radius} mm misses {at} by \
                 {miss} mm, more than the {allowed} mm boundary check tolerance; the face keeps the cache and its procedural construction."
            ))
        }
        BlendCacheIssue::Unsolved { face, radius, why } => {
            let why = blend_unsolved_reason(why);
            crate::loss::SldprtLossCode::GeometryBlendCacheUnsolved.note(format!(
                "{face}: the rolling-ball blend of radius {radius} mm has no solved cache and \
                 keeps its construction alone; section solve: {why}"
            ))
        }
    }
}

/// Why the section solve, and the rolling-ball fit after it, give a blend
/// face no cache.
fn blend_unsolved_reason(
    why: &cadmpeg_parasolid::xt::emitted::project::site::BlendUnsolved,
) -> String {
    use cadmpeg_parasolid::xt::emitted::project::site::BlendUnsolved;
    match why {
        BlendUnsolved::SupportUnresolved(side) => {
            format!("support {side} is not a solved surface or a linear sweep that a face carries")
        }
        BlendUnsolved::NoSpine => "the blend states no spine curve".to_owned(),
        BlendUnsolved::NoCache => "no section solve converges".to_owned(),
        BlendUnsolved::RollingFit { sections, rolling } => format!(
            "{}; rolling-ball fit: {rolling}",
            blend_unsolved_reason(sections)
        ),
        BlendUnsolved::VerticesOffSpine => {
            "the face's vertices do not invert onto the spine".to_owned()
        }
        BlendUnsolved::Missed { miss, allowed } => format!(
            "its cache misses a face vertex by {miss} mm, more than the {allowed} mm a quarter \
             of the radius allows"
        ),
    }
}

#[cfg(test)]
mod tests;
