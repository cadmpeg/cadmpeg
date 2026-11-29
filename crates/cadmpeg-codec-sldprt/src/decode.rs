// SPDX-License-Identifier: Apache-2.0
//! High-level `.sldprt` decoding.
//!
//! [`decode`] scans the outer [`crate::container`], groups related Parasolid
//! `partition` and `deltas` streams, and preserves the native active site when
//! one is identified. Other sites are merged with qualified identities; when
//! no active site is identified, every site is merged with qualified
//! identities. It then adds appearances, display meshes, document attributes,
//! feature history, feature-input lanes, provenance, and retained source data.
//!
//! The returned [`Decoded`] carries the IR and its diagnostics body; the sealed
//! codec wrapper stamps the identity the IR source authored onto the report.
//! Untyped surface and curve carriers become opaque geometry linked to the
//! retained Parasolid source record. If no body stream yields geometry, decoding returns a
//! metadata-only IR and blocking loss notes. `DecodeDepth::Container` reads
//! the container only: the document states the source metadata, the active
//! site, and the source image, and no model record.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::io::SeekFrom;

use cadmpeg_core::decode::{
    u64_from_index, ArenaClass, DecodeArena, DecodeContext, DecodeDepth, View,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::features::boundary_fill::BoundaryFillCell;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{AppearanceId, ProductDefinitionId, UnknownId};

use crate::loss::SldprtLossCode;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

mod digest_partition;
pub(crate) mod replayed_states;
mod retention;
pub(crate) mod retired_states;

use crate::container::configuration_index;
use crate::container::contains_ascii_case_insensitive;

use crate::brep::feature_source::FeatureSourceId;
use crate::brep::graph::{decode_bodies, Brep};
use crate::container::{self, ActiveParasolidSite, ContainerScan};
use crate::parasolid::StreamHeader;
use crate::records::ObjectId;
use crate::resolved_features::scalars::FeatureObjectNames;
use cadmpeg_ir::geometry::SolvedCurveGeometry;

struct DecodedBrep {
    /// Representative stream header whose body is common to every merged site.
    /// This can be present for an unresolved merge without selecting a site.
    metadata_header: Option<StreamHeader>,
    brep: Brep,
    configuration_bodies: Vec<(usize, Vec<cadmpeg_ir::ids::BodyId>)>,
    /// The configurations whose partition the decode gave up.
    given_up_partitions: BTreeSet<usize>,
}

impl crate::SldprtCodec {
    /// Decode the source, then collect the exact-read ledger of every active
    /// Parasolid body stream.
    ///
    /// The decode runs first through the standard path, so its result,
    /// admission, and stream selection match the standard decode exactly.
    /// Ledger collection then rewinds the reader and scans the
    /// container again in a fresh session, so the decode session budget is
    /// untouched. Ledger collection consumes its own session budget; a ledger
    /// refusal fails the combined call without changing what the standard
    /// path decodes.
    pub fn decode_with_exact_read_ledger(
        &self,
        reader: &mut dyn cadmpeg_core::ReadSeek,
        options: &cadmpeg_ir::DecodeOptions,
    ) -> Result<
        (
            cadmpeg_ir::codec::DecodeResult,
            Vec<crate::exact_ledger::ExactReadLedger>,
        ),
        cadmpeg_ir::codec::DecodeFailure,
    > {
        use cadmpeg_ir::Codec as _;
        let result = self.decode(reader, options)?;
        reader
            .seek(SeekFrom::Start(0))
            .map_err(cadmpeg_core::CodecError::from)?;
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::read_root(reader, &arena, &options.policy, options.depth)?;
        let scan = container::scan(&ctx, root)?;
        let streams = active_body_streams(&scan);
        let mut sites: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, stream) in streams.iter().enumerate() {
            sites.entry(stream.site_key()).or_default().push(index);
        }
        let mut site_spans = vec![None; streams.len()];
        for indices in sites.values() {
            let bodies = indices
                .iter()
                .map(|index| (streams[*index].payload, streams[*index].header))
                .collect::<Vec<_>>();
            let scanned = crate::brep::read_ledger::site_scanned(&ctx, &bodies)?;
            for ((index, nodes), scanned) in indices
                .iter()
                .zip(crate::brep::read_ledger::node_spans(&bodies))
                .zip(scanned)
            {
                site_spans[*index] = nodes.or(scanned);
            }
        }
        let mut ledgers = Vec::new();
        for (stream, spans) in streams.iter().zip(site_spans) {
            let body = crate::brep::graph::header_body(stream.payload, stream.header)?;
            let site = stream.site_key();
            let spans = spans
                .unwrap_or_else(|| crate::brep::read_ledger::scanned(body, stream.header, false));
            ledgers.push(crate::exact_ledger::ExactReadLedger::from_raw(
                &site, body, spans,
            ));
        }
        for (site, stream) in all_local_body_streams(&scan) {
            let body = crate::brep::graph::header_body(stream.payload, stream.header)?;
            let spans = crate::brep::read_ledger::node_spans(&[(stream.payload, stream.header)])
                .pop()
                .flatten();
            ledgers.push(match spans {
                Some(spans) => crate::exact_ledger::ExactReadLedger::from_raw(&site, body, spans),
                None => crate::exact_ledger::ExactReadLedger::from_raw(
                    &site,
                    body,
                    crate::brep::read_ledger::scanned(body, stream.header, true),
                ),
            });
        }
        ctx.finish_session()?;
        Ok((result, ledgers))
    }
}

struct EvaluatedFeatureState<'a> {
    feature: &'a cadmpeg_ir::features::Feature,
    dependencies:
        &'a cadmpeg_ir::features::selections::DistinctMembers<cadmpeg_ir::features::FeatureId>,
    outputs: &'a [cadmpeg_ir::ids::BodyId],
    definition: &'a cadmpeg_ir::features::FeatureDefinition,
}

/// Return whether a native definition represents an operation that needs a
/// neutral definition, rather than a metadata-only tree node.
///
/// Some localized feature-manager records have no neutral tree-node role. The
/// native definition preserves those records, but they do not describe a
/// modeling operation. Operation evidence is carried by the state edges,
/// source content, or source properties; without it, a native record is only
/// a retained tree item and must not create an operation-completeness loss.
fn native_feature_has_operation_evidence(state: &EvaluatedFeatureState<'_>) -> bool {
    matches!(
        state.definition,
        cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Native { .. }
        )
    ) && (!state.dependencies.is_empty()
        || !state.outputs.is_empty()
        || !state.feature.source_content.is_empty()
        || !state.feature.source_properties.is_empty())
}

/// Decode one seekable `.sldprt` or `.sldasm` stream into IR and diagnostics.
///
/// The function reads and retains the complete source image. Container framing
/// or I/O failures return [`CodecError`]; unsupported model records are reported
/// through the decode body when a partial result can be represented.
pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    decode_inner(ctx, root, true)
}

/// Decodes a written SLDPRT byte slice under `limits` for read-back
/// comparison, skipping local-digest and canonical-JSON digest calculation
/// that read-back ignores.
pub(crate) fn decode_for_read_back(
    bytes: &[u8],
    limits: cadmpeg_core::decode::ResourceLimits,
) -> Result<cadmpeg_ir::codec::DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
    let options = cadmpeg_ir::codec::DecodeOptions {
        policy: cadmpeg_core::decode::DecodePolicy { limits },
        ..cadmpeg_ir::codec::DecodeOptions::default()
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut cursor = std::io::Cursor::new(bytes);
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::read_root(
        &mut cursor,
        &arena,
        &options.policy,
        options.depth,
    )?;
    let result = decode_inner(&ctx, root, false)
        .map_err(Into::into)
        .and_then(|decoded| {
            cadmpeg_ir::codec::DecodeResult::from_decoded_without_digests(
                &ctx,
                decoded,
                <crate::SldprtCodec as cadmpeg_ir::codec::CodecBackend>::FORMAT,
                &options.strictness,
            )
        });
    ctx.finish_session()?;
    result
}

fn decode_inner(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    stamp_digests: bool,
) -> Result<Decoded, CodecError> {
    let mut scan = container::scan(ctx, root)?;
    decode_scanned(ctx, ScannedPart::Owned(&mut scan), stamp_digests)
}

pub(crate) fn decode_retained(
    ctx: &DecodeContext<'_>,
    source: &crate::writer::RetainedImage<'_>,
) -> Result<Decoded, CodecError> {
    decode_scanned(ctx, ScannedPart::Retained(source), false)
}

enum ScannedPart<'s, 'a> {
    Owned(&'s mut ContainerScan<'a>),
    Retained(&'s crate::writer::RetainedImage<'a>),
}

impl<'a> std::ops::Deref for ScannedPart<'_, 'a> {
    type Target = ContainerScan<'a>;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Owned(scan) => scan,
            Self::Retained(source) => &source.scan,
        }
    }
}

impl ScannedPart<'_, '_> {
    fn property_reads(&self) -> Option<&crate::metadata::PropertyReads> {
        match self {
            Self::Owned(_) => None,
            Self::Retained(source) => Some(&source.properties),
        }
    }
}

fn decode_scanned(
    ctx: &DecodeContext<'_>,
    scan: ScannedPart<'_, '_>,
    stamp_digests: bool,
) -> Result<Decoded, CodecError> {
    let assembly = crate::assembly::read(ctx, &scan)?;
    let placed_virtual = assembly
        .as_ref()
        .map(crate::assembly::AssemblyProjection::virtual_site_keys)
        .unwrap_or_default();
    let part = assembly.is_none();
    let mut decoded = decode_scan(ctx, scan, &placed_virtual, part)?;
    if let Some(assembly) = assembly {
        assembly.apply(ctx, &mut decoded)?;
    }
    // The root is stated once, after the assembly projection has added its
    // definitions, so an assembly states its own root and no bare part root.
    // A scoped root lists only the bodies of its current states and its
    // unproduced bodies. In a part with a timeline, a body of a configuration
    // that is not active and whose state the design does not state stays in
    // the geometry unlisted, as a scoped CATIA or Rhino root leaves its own
    // (interim, errata A1). A part whose tree holds no feature lists such a
    // body with its scope's unproduced bodies (interim).
    // Local digests are stamped after the root is complete.
    let current = if ctx.depth() == DecodeDepth::Geometry && part {
        decoded
            .ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.is_root())
            .map(|definition| definition.bodies.iter().cloned().collect())
    } else {
        (!decoded.ir.design.scopes.is_empty()).then(|| {
            decoded
                .ir
                .design
                .scopes
                .iter()
                .flat_map(|scope| {
                    scope
                        .current
                        .iter()
                        .flat_map(|state| &state.bodies)
                        .chain(&scope.unproduced)
                })
                .cloned()
                .collect::<std::collections::HashSet<_>>()
        })
    };
    if let Some(root) = decoded.ir.state_root_definition(
        ctx,
        root_definition_id(),
        cadmpeg_ir::products::ExternalDocument::default(),
    )? {
        if let Some(current) = &current {
            root.bodies.retain(|body| current.contains(body));
        }
        let root = root.id.clone();
        decoded.ir.display_unresolved_meshes(&root);
    }
    if stamp_digests {
        stamp_local_digests(ctx, &mut decoded.ir)?;
    }
    crate::codec_digests::move_to_sidecar(&mut decoded)?;
    Ok(decoded)
}

/// Decode the part content of one scanned document. `placed_virtual` holds
/// the site keys of the virtual component sections the assembly places;
/// `part` states that the document is a part, whose design the decode states.
fn decode_scan(
    ctx: &DecodeContext<'_>,
    mut scan: ScannedPart<'_, '_>,
    placed_virtual: &BTreeSet<String>,
    part: bool,
) -> Result<Decoded, CodecError> {
    let decode_digest = Sha256Digest::digest(scan.source_image);
    let mut given_up = scan.given_up.clone();
    let parasolid_owner_unread = given_up.iter().any(|part| {
        matches!(
            part.kind(),
            container::PARASOLID_STREAMS_PART
                | container::COMPOUND_STREAM_PART
                | container::NATIVE_BLOCK_PART
                | container::WRAPPED_MEMBER_PART
        )
    });
    let classification = crate::dialect::classify_layers(&scan)?;
    let form_padding = classification.host().form_code_padding();
    // Marker identities are admitted during scanning. Compound stream identities
    // are admitted here before B-rep and IR construction.
    let container_entities = u64_from_index(scan.compound_streams.len());
    ctx.charge_entities(container_entities, "admit SLDPRT container entities")?;
    let mut admitted_entities = 0_u64;

    if ctx.container_only() {
        let (ir, annotations, unknowns, mut retention) =
            build_container_ir(ctx, &scan, &classification)?;
        let site_given_up = parasolid_site_given_up(&given_up);
        retention.give_up(given_up);
        let mut report = build_container_report(
            ctx,
            &scan,
            &classification,
            container::notes(&scan),
            0,
            parasolid_owner_unread,
            site_given_up,
        )?;
        report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {};
        return decode_result(
            ctx,
            decode_digest,
            ir,
            report,
            annotations,
            unknowns,
            retention,
        );
    }

    let streams = active_body_streams(&scan);
    let mut brep_fallback_losses = Vec::new();
    if !streams.is_empty() || !placed_virtual.is_empty() {
        ctx.charge_entities(u64_from_index(streams.len()), "admit SLDPRT body streams")?;
        if let Some((decoded, mut report)) = try_decode_brep(
            ctx,
            &scan,
            &streams,
            placed_virtual,
            &classification,
            &mut brep_fallback_losses,
            &mut given_up,
        )? {
            let (ir, annotations, unknowns, mut retention, mut pmi_losses) = build_geometry_ir(
                ctx,
                &mut scan,
                &classification,
                decoded,
                form_padding,
                &mut admitted_entities,
                part,
            )?;
            retention.give_up(given_up);
            report.losses.append(&mut pmi_losses);
            append_tessellation_losses(&ir, &mut report);
            if ctx.depth() != DecodeDepth::Geometry {
                append_design_losses(ctx, &ir, &mut report)?;
            }
            return decode_result(
                ctx,
                decode_digest,
                ir,
                report,
                annotations,
                unknowns,
                retention,
            );
        }
    }
    let (ir, annotations, unknowns, mut retention, mut pmi_losses) = build_metadata_ir(
        ctx,
        &scan,
        &classification,
        form_padding,
        &mut admitted_entities,
        part,
        &given_up,
    )?;
    let site_given_up = parasolid_site_given_up(&given_up);
    retention.give_up(given_up);
    let display_meshes = ir.model.tessellations.len();
    let mut report = build_container_report(
        ctx,
        &scan,
        &classification,
        container::notes(&scan),
        display_meshes,
        parasolid_owner_unread,
        site_given_up,
    )?;
    report.losses.append(&mut brep_fallback_losses);
    report.losses.append(&mut pmi_losses);
    append_tessellation_losses(&ir, &mut report);
    if ctx.depth() != DecodeDepth::Geometry {
        append_design_losses(ctx, &ir, &mut report)?;
    }
    decode_result(
        ctx,
        decode_digest,
        ir,
        report,
        annotations,
        unknowns,
        retention,
    )
}

/// IR, annotations, retained records with their untyped marks, and losses
/// that one decode route built.
type BuiltIr = (
    CadIr,
    Annotations,
    Vec<UnknownRecord>,
    retention::Retention,
    Vec<cadmpeg_ir::report::loss::LossNote>,
);

fn append_tessellation_losses(ir: &CadIr, report: &mut DecodeBody) {
    let unresolved = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| mesh.of.faces().is_empty())
        .count();
    if unresolved > 0 {
        report.losses.push(
            SldprtLossCode::TessellationFaceOwnershipUnresolved.note(format!(
                "{unresolved} DisplayLists tessellation table(s) do not resolve to B-rep face \
                 ownership. Geometry and native channels are retained without fabricating body or \
                 face references."
            )),
        );
    }
}

/// The root definition of a part file: the part it holds at its top.
pub(crate) fn root_definition_id() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

fn decode_result(
    ctx: &DecodeContext<'_>,
    decode_digest: Sha256Digest,
    mut ir: CadIr,
    mut body: DecodeBody,
    annotations: Annotations,
    mut unknowns: Vec<UnknownRecord>,
    mut retention: retention::Retention,
) -> Result<Decoded, CodecError> {
    let mut source_fidelity =
        cadmpeg_ir::SourceFidelity::with_annotations(annotations, decode_digest);
    let source_image = unknowns
        .iter()
        .position(|record| record.id().as_str() == "sldprt:file:source-image#0")
        .map(|index| unknowns.remove(index));
    retention.opaque_records(&unknowns, &source_fidelity.annotations);
    if ctx.depth() == DecodeDepth::Geometry {
        body.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
            DecodeDepth::Geometry,
            body.transfer.geometry_transferred(),
        );
        retention.undelivered_design(&unknowns, &source_fidelity.annotations);
    }
    source_fidelity.attach_native_unknown_records(&mut ir, "sldprt", unknowns, ctx)?;
    if let Some(source_image) = source_image {
        source_fidelity.retain_unknown_records("source", [source_image])?;
    }
    let given_up = retention.take_given_up();
    retention.apply(&mut source_fidelity)?;
    for part in given_up {
        body.losses
            .push(part.commit(ctx, &mut ir, &mut source_fidelity)?);
    }
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn incomplete_pattern<C: cadmpeg_ir::features::patterns::CompositeStages>(
    pattern: &cadmpeg_ir::features::patterns::PatternKind<C>,
    incomplete_path: &dyn Fn(&cadmpeg_ir::features::profiles::PathRef) -> bool,
) -> bool {
    use cadmpeg_ir::features::patterns::{PatternScaleCenter, PatternTransform};

    match pattern.definition() {
        cadmpeg_ir::features::patterns::PatternTransform::Unresolved { .. } => true,
        PatternTransform::Linear { direction, .. }
        | PatternTransform::LinearOffsets { direction, .. } => direction.is_none(),
        PatternTransform::Circular { .. } | PatternTransform::Mirror { .. } => false,
        PatternTransform::MirrorReference { .. } | PatternTransform::CurveDrivenPartial { .. } => {
            true
        }
        PatternTransform::CircularAngles { .. } => false,
        PatternTransform::CurveDriven { path, .. } => path.as_ref().is_none_or(incomplete_path),
        PatternTransform::Scale { center, .. } => matches!(center, PatternScaleCenter::Native(_)),
        PatternTransform::Composite { stages } => stages
            .stages()
            .iter()
            .any(|stage| incomplete_pattern(&stage.pattern, incomplete_path)),
    }
}

fn incomplete_binder_target(
    target: &cadmpeg_ir::features::binders::BinderTarget,
    feature_positions: &BTreeMap<&cadmpeg_ir::features::FeatureId, u64>,
    consumer_ordinal: u64,
    dependencies: &[cadmpeg_ir::features::FeatureId],
) -> bool {
    match target {
        cadmpeg_ir::features::binders::BinderTarget::Feature { feature } => {
            feature_positions
                .get(feature)
                .is_none_or(|ordinal| *ordinal >= consumer_ordinal)
                || !dependencies.contains(feature)
        }
        cadmpeg_ir::features::binders::BinderTarget::External { document, object } => {
            document.as_str().trim().is_empty() || object.as_str().trim().is_empty()
        }
        cadmpeg_ir::features::binders::BinderTarget::Native { .. } => true,
    }
}

fn sketch_constraint_has_complete_neutral_semantics(
    definition: &cadmpeg_ir::sketches::SketchConstraintDefinitionInput,
) -> bool {
    use cadmpeg_ir::sketches::SketchConstraintDefinitionInput as Constraint;

    match definition {
        Constraint::Native { .. } => false,
        Constraint::Disabled {}
        | Constraint::Coincident { .. }
        | Constraint::Polygon { .. }
        | Constraint::SplineGroup { .. }
        | Constraint::RectangularPattern { .. }
        | Constraint::CircularPattern { .. }
        | Constraint::TextFrame { .. }
        | Constraint::TextPath { .. }
        | Constraint::CoincidentLoci { .. }
        | Constraint::SameCoordinate { .. }
        | Constraint::PointOnObject { .. }
        | Constraint::Midpoint { .. }
        | Constraint::PointCoordinateValues { .. }
        | Constraint::MidpointCoordinate { .. }
        | Constraint::Offset { .. }
        | Constraint::ProjectedCopy { .. }
        | Constraint::AtIntersection { .. }
        | Constraint::Concentric { .. }
        | Constraint::Coradial { .. }
        | Constraint::Collinear { .. }
        | Constraint::Symmetric { .. }
        | Constraint::PointSymmetric { .. }
        | Constraint::Horizontal { .. }
        | Constraint::Vertical { .. }
        | Constraint::Parallel { .. }
        | Constraint::Perpendicular { .. }
        | Constraint::Tangent { .. }
        | Constraint::TangentLoci { .. }
        | Constraint::Curvature { .. }
        | Constraint::Equal { .. }
        | Constraint::EqualDistance { .. }
        | Constraint::Fixed { .. }
        | Constraint::ArcAngle { .. }
        | Constraint::EllipseAngle { .. }
        | Constraint::Distance { .. }
        | Constraint::DistanceLoci { .. }
        | Constraint::DistanceLociValue { .. }
        | Constraint::PolarDistance { .. }
        | Constraint::AngleDifference { .. }
        | Constraint::ScalarEquality { .. }
        | Constraint::HorizontalDistance { .. }
        | Constraint::VerticalDistance { .. }
        | Constraint::RepeatedDistance { .. }
        | Constraint::RepeatedLength { .. }
        | Constraint::ParallelLineSetDistance { .. }
        | Constraint::Angle { .. }
        | Constraint::AngleToAxis { .. }
        | Constraint::Radius { .. }
        | Constraint::RepeatedRadius { .. }
        | Constraint::Diameter { .. }
        | Constraint::RepeatedDiameter { .. }
        | Constraint::SnellsLaw { .. }
        | Constraint::Weight { .. }
        | Constraint::InternalAlignment { .. }
        | Constraint::Group { .. }
        | Constraint::Text { .. } => true,
    }
}

fn spatial_sketch_constraint_has_complete_neutral_semantics(
    definition: &cadmpeg_ir::sketches::SpatialSketchConstraintDefinitionInput<
        cadmpeg_ir::units::UnitVector3,
        cadmpeg_ir::scalar::PositiveLength,
    >,
) -> bool {
    use cadmpeg_ir::sketches::SpatialSketchConstraintDefinitionInput as Constraint;

    match definition {
        Constraint::Native { .. } => false,
        Constraint::Coincident { .. }
        | Constraint::Symmetric { .. }
        | Constraint::PointOnSurface { .. }
        | Constraint::Midpoint { .. }
        | Constraint::Tangent { .. }
        | Constraint::PointDistance { .. }
        | Constraint::PointLineDistance { .. }
        | Constraint::LineLength { .. }
        | Constraint::RepeatedLineLength { .. }
        | Constraint::ParallelLineDistance { .. }
        | Constraint::RepeatedParallelLineDistance { .. }
        | Constraint::ParallelLineSetDistance { .. }
        | Constraint::Offset { .. }
        | Constraint::ParallelToDirection { .. }
        | Constraint::SplineGroup { .. } => true,
    }
}

fn count_keys<K: Ord>(keys: impl IntoIterator<Item = K>) -> BTreeMap<K, usize> {
    let mut counts = BTreeMap::<K, usize>::new();
    for key in keys {
        *counts.entry(key).or_default() += 1;
    }
    counts
}

fn has_incoherent_refs<T: Eq + Hash>(references: &[T], known: &HashSet<&T>) -> bool {
    let mut seen = HashSet::new();
    for reference in references {
        if seen.contains(reference) || !known.contains(reference) {
            return true;
        }
        seen.insert(reference);
    }
    false
}

pub(crate) fn append_design_losses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    report: &mut DecodeBody,
) -> Result<(), CodecError> {
    use cadmpeg_ir::features::direct_edit::{SplitBodyTool, SplitFaceTool};
    use cadmpeg_ir::features::edge_treatments::{ChamferGroup, FullRoundSideSelection};
    use cadmpeg_ir::features::extents::ExtrusionDirectionSource;
    use cadmpeg_ir::features::extents::{AngularTermination, ExtrudeExtent, LinearTermination};
    use cadmpeg_ir::features::operation_settings::{BodyRetentionMode, BooleanOp};
    use cadmpeg_ir::features::profiles::{LoftPointSection, LoftSection};
    use cadmpeg_ir::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
    use cadmpeg_ir::features::revolve::RevolveExtent;
    use cadmpeg_ir::features::selections::{BodySelection, EdgeSelection, FaceSelection};
    use cadmpeg_ir::features::surface_inputs::SurfaceBoundary;
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation, FeatureSourceContent};
    use cadmpeg_ir::sketches::{SketchGeometryDefinition, SpatialSketchGeometryDefinition};

    let native = match ir.native.namespace("sldprt") {
        None => None,
        Some(namespace) => match crate::native::SldprtNative::load_with_context(
            ctx,
            namespace,
            ir.tolerances.linear,
        ) {
            Ok(native) => Some(native),
            Err(error) => match CodecError::from(error) {
                limit @ CodecError::ResourceLimit(_) => return Err(limit),
                _ => None,
            },
        },
    };

    let active_configurations = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| configuration.active)
        .count();
    if !ir.model.configurations.is_empty() && active_configurations != 1 {
        report.losses.push(SldprtLossCode::ConfigActiveIdentityUnresolved.note(format!(
                "active configuration identity is unresolved; {active_configurations} of {} configuration records are active.",
                ir.model.configurations.len()
            )));
    }
    let active_partition = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("active_parasolid_block"))
        .and_then(|section| crate::container::configuration_index(section))
        .and_then(|index| u32::try_from(index).ok());
    let active_partition_mismatch = active_partition.filter(|active_partition| {
        ir.model
            .configurations
            .iter()
            .find(|configuration| configuration.active)
            .is_some_and(|configuration| {
                configuration.source_index.as_ref() != Some(active_partition)
            })
    });
    if let Some(active_partition) = active_partition_mismatch {
        report.losses.push(SldprtLossCode::ConfigActivePartitionMismatch.note(format!(
                "active configuration identity does not resolve to active geometry partition {active_partition}."
            )));
    }
    let inferred_configurations = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| configuration.native_ref.is_none())
        .count();
    if inferred_configurations > 0 {
        report.losses.push(SldprtLossCode::ConfigInferredWithoutNative.note(format!(
                "{inferred_configurations} configuration state(s) are inferred from geometry partitions without native configuration definitions."
            )));
    }
    let unresolved_configuration_parameter_lanes = if let Some(native) = native.as_ref() {
        crate::history::configuration::unresolved_configuration_lanes(
            &ir.model.configurations,
            &native.feature_input_lanes,
        )
    } else {
        0
    };
    if unresolved_configuration_parameter_lanes > 0 {
        report.losses.push(SldprtLossCode::ConfigLaneIdentityUnresolved.note(format!(
                "{unresolved_configuration_parameter_lanes} configuration-scoped feature-input lane(s) have duplicate or unresolved configuration identity."
            )));
    }
    let configuration_source_counts = count_keys(
        ir.model
            .configurations
            .iter()
            .filter_map(|configuration| configuration.source_index),
    );
    let ambiguous_configuration_sources = configuration_source_counts
        .values()
        .filter(|count| **count > 1)
        .copied()
        .sum::<usize>();
    if ambiguous_configuration_sources > 0 {
        report.losses.push(SldprtLossCode::ConfigAmbiguousPartition.note(format!(
                "{ambiguous_configuration_sources} configuration record(s) share non-unique geometry partition identities."
            )));
    }
    let empty_configuration_names = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| configuration.name.as_deref().is_none_or(str::is_empty))
        .count();
    let configuration_ordinal_counts = count_keys(
        ir.model
            .configurations
            .iter()
            .map(|configuration| configuration.ordinal),
    );
    let configuration_name_counts = count_keys(
        ir.model
            .configurations
            .iter()
            .filter_map(|configuration| configuration.name.as_deref())
            .filter(|name| !name.is_empty()),
    );
    let ambiguous_configuration_names = configuration_name_counts
        .values()
        .filter(|count| **count > 1)
        .copied()
        .sum::<usize>();
    let ambiguous_configuration_ordinals = configuration_ordinal_counts
        .values()
        .filter(|count| **count > 1)
        .copied()
        .sum::<usize>();
    if empty_configuration_names > 0
        || ambiguous_configuration_names > 0
        || ambiguous_configuration_ordinals > 0
    {
        report.losses.push(SldprtLossCode::ConfigAmbiguousNaming.note(format!(
                "{empty_configuration_names} configuration record(s) have empty names; {ambiguous_configuration_names} configuration record(s) share non-unique names; {ambiguous_configuration_ordinals} configuration record(s) share regeneration ordinals."
            )));
    }
    let model_body_ids = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    let mut incoherent_configuration_bodies = 0;
    for configuration in &ir.model.configurations {
        if has_incoherent_refs(
            configuration.bodies.as_deref().unwrap_or_default(),
            &model_body_ids,
        ) {
            incoherent_configuration_bodies += 1;
        }
    }
    let unresolved_configuration_bodies = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| {
            configuration.bodies.is_none()
                && retired_states::stored_state(ir, configuration).is_none()
        })
        .count();
    if unresolved_configuration_bodies > 0 || incoherent_configuration_bodies > 0 {
        report.losses.push(SldprtLossCode::ConfigIncoherentBodyRefs.note(format!(
                "{unresolved_configuration_bodies} configuration record(s) have unresolved body membership; {incoherent_configuration_bodies} configuration record(s) contain missing or repeated body references."
            )));
    }

    let feature_ids = ir
        .model
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect::<HashSet<_>>();
    let parameter_ids = ir
        .model
        .parameters
        .iter()
        .map(|parameter| &parameter.id)
        .collect::<HashSet<_>>();
    let incomplete_configuration_feature_snapshots = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| {
            !configuration_source_needs_update(ir, configuration)
                && (configuration.feature_states.len() != feature_ids.len()
                    || configuration
                        .feature_states
                        .keys()
                        .any(|feature| !feature_ids.contains(feature)))
        })
        .count();
    let incomplete_configuration_parameter_snapshots = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| {
            !configuration_source_needs_update(ir, configuration)
                && (configuration.parameter_values.len() != parameter_ids.len()
                    || configuration
                        .parameter_values
                        .keys()
                        .any(|parameter| !parameter_ids.contains(parameter)))
        })
        .count();
    if incomplete_configuration_feature_snapshots > 0
        || incomplete_configuration_parameter_snapshots > 0
    {
        report.losses.push(SldprtLossCode::ConfigIncompleteSnapshot.note(format!(
                "{incomplete_configuration_feature_snapshots} configuration(s) lack a complete evaluated feature snapshot; {incomplete_configuration_parameter_snapshots} configuration(s) lack a complete evaluated parameter snapshot."
            )));
    }
    let incoherent_configuration_suppression = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| {
            configuration.feature_states.iter().any(|(id, state)| {
                !feature_ids.contains(id)
                    || (configuration.active
                        && ir
                            .model
                            .features
                            .iter()
                            .find(|feature| feature.id == *id)
                            .is_some_and(|feature| {
                                feature.suppressed.is_some_and(|suppressed| {
                                    suppressed != state.evaluation.is_suppressed()
                                })
                            }))
            })
        })
        .count();
    let incoherent_configuration_overrides = ir
        .model
        .configurations
        .iter()
        .filter(|configuration| {
            configuration
                .parameter_overrides
                .keys()
                .any(|parameter| !parameter_ids.contains(parameter))
        })
        .count();
    if incoherent_configuration_suppression > 0 || incoherent_configuration_overrides > 0 {
        report.losses.push(SldprtLossCode::ConfigIncompleteSnapshot.note(format!(
            "{incoherent_configuration_suppression} configuration(s) have missing, repeated, or feature-state-inconsistent suppression members; {incoherent_configuration_overrides} configuration(s) reference missing parameter overrides."
        )));
    }

    let mut feature_names = HashMap::new();
    for feature in &ir.model.features {
        if let Some(name) = &feature.name {
            feature_names.insert(feature.id.clone(), name.clone());
        }
    }
    let global_parameter_owners = ir
        .model
        .features
        .iter()
        .filter(|feature| crate::history::parameters::is_global_parameter_owner(feature))
        .map(|feature| feature.id.clone())
        .collect::<HashSet<_>>();
    let incomplete_parameters = ir
        .model
        .parameters
        .iter()
        .filter(|parameter| {
            parameter.value.is_none()
                && (ir.model.configurations.is_empty()
                    || ir.model.configurations.iter().any(|configuration| {
                        !configuration.parameter_values.contains_key(&parameter.id)
                    }))
        })
        .count();
    let unresolved_parameter_references =
        crate::history::parameters::parameters_with_unresolved_references(
            &ir.model.parameters,
            &feature_names,
            &global_parameter_owners,
        );
    let unevaluable_parameter_expressions =
        crate::history::parameters::parameters_with_unevaluable_expressions(
            ctx,
            &ir.model.parameters,
            &feature_names,
            &global_parameter_owners,
            &ir.model.configurations,
        )?;
    let feature_ordinals = ir
        .model
        .features
        .iter()
        .map(|feature| (&feature.id, feature.ordinal))
        .collect::<BTreeMap<_, _>>();
    let parameter_positions = ir
        .model
        .parameters
        .iter()
        .map(|parameter| (&parameter.id, (&parameter.owner, parameter.ordinal)))
        .collect::<BTreeMap<_, _>>();
    let invalid_parameter_dependency_order = ir
        .model
        .parameters
        .iter()
        .filter(|parameter| {
            parameter.dependencies.iter().any(|dependency| {
                let Some((owner, ordinal)) = parameter_positions.get(dependency) else {
                    return true;
                };
                if *owner == &parameter.owner {
                    return *ordinal >= parameter.ordinal;
                }
                let (Some(owner), Some(parameter_owner)) =
                    (owner.as_ref(), parameter.owner.as_ref())
                else {
                    return true;
                };
                feature_ordinals
                    .get(owner)
                    .zip(feature_ordinals.get(parameter_owner))
                    .is_none_or(|(dependency_owner, consumer_owner)| {
                        dependency_owner >= consumer_owner
                    })
            })
        })
        .count();
    let incoherent_parameter_dependencies =
        crate::history::parameters::parameters_with_incoherent_dependencies(
            &ir.model.parameters,
            &feature_names,
            &global_parameter_owners,
        );
    let incoherent_parameter_values =
        crate::history::parameters::parameters_with_incoherent_evaluated_values(
            ctx,
            &ir.model.parameters,
            &feature_names,
            &global_parameter_owners,
            &ir.model.configurations,
        )?;
    if incomplete_parameters > 0
        || unresolved_parameter_references > 0
        || unevaluable_parameter_expressions > 0
        || invalid_parameter_dependency_order > 0
        || incoherent_parameter_dependencies > 0
        || incoherent_parameter_values > 0
    {
        report
            .losses
            .push(SldprtLossCode::ParameterUnevaluated.note(format!(
                "{incomplete_parameters} parameter(s) lack an evaluated scalar; \
             {unresolved_parameter_references} parameter expression(s) contain unresolved, \
             ambiguous, or malformed parameter references; {unevaluable_parameter_expressions} \
             parameter expression(s) cannot regenerate a finite typed value; \
             {invalid_parameter_dependency_order} parameter record(s) contain missing or \
             non-preceding dependency edges; {incoherent_parameter_dependencies} parameter \
             record(s) have dependency edges inconsistent with their expressions; \
             {incoherent_parameter_values} dependency-driven parameter(s) disagree with their \
             evaluated expressions."
            )));
    }
    let empty_parameter_names = ir
        .model
        .parameters
        .iter()
        .filter(|parameter| parameter.name.is_empty())
        .count();
    let parameter_name_counts = count_keys(
        ir.model
            .parameters
            .iter()
            .filter(|parameter| !parameter.name.is_empty())
            .map(|parameter| (&parameter.owner, parameter.name.as_str())),
    );
    let parameter_ordinal_counts = count_keys(
        ir.model
            .parameters
            .iter()
            .map(|parameter| (&parameter.owner, parameter.ordinal)),
    );
    let duplicate_parameter_names = parameter_name_counts
        .values()
        .filter(|count| **count > 1)
        .copied()
        .sum::<usize>();
    let duplicate_parameter_ordinals = parameter_ordinal_counts
        .values()
        .filter(|count| **count > 1)
        .copied()
        .sum::<usize>();
    if empty_parameter_names > 0
        || duplicate_parameter_names > 0
        || duplicate_parameter_ordinals > 0
    {
        report.losses.push(SldprtLossCode::ParameterAmbiguousIdentity.note(format!(
                "{empty_parameter_names} parameter record(s) have empty names; {duplicate_parameter_names} parameter record(s) share owner-local names; {duplicate_parameter_ordinals} parameter record(s) share owner-local ordinals."
            )));
    }

    let mut bound_pmi = std::collections::HashSet::new();
    for pmi in ir
        .model
        .parameters
        .iter()
        .filter_map(|parameter| parameter.pmi.as_ref())
    {
        let id = pmi.native_ref.as_str();
        bound_pmi.insert(id);
    }
    let unbound_pmi_dimensions = match native.as_ref() {
        Some(native) => crate::pmi::unbound_dimension_count(&native.pmi_dimensions, &bound_pmi),
        None => 0,
    };
    let native_pmi_subtypes = ir
        .model
        .parameters
        .iter()
        .filter(|parameter| {
            parameter.pmi.as_ref().is_some_and(|pmi| {
                matches!(
                    pmi.subtype,
                    cadmpeg_ir::features::parameters::PmiDimensionSubtype::Native(_)
                )
            })
        })
        .count();
    if unbound_pmi_dimensions > 0 || native_pmi_subtypes > 0 {
        report.losses.push(SldprtLossCode::PmiDimensionUnbound.note(format!(
                "{unbound_pmi_dimensions} semantic dimension record(s) are not bound to parameters; {native_pmi_subtypes} parameter dimension(s) retain native subtypes."
            )));
    }

    let incomplete_history_references = native
        .as_ref()
        .map(|native| {
            crate::history::project::incomplete_history_reference_features(
                &native.feature_histories,
            )
        })
        .transpose()?
        .unwrap_or(0);
    if incomplete_history_references > 0 {
        let duplicates = native
            .as_ref()
            .map(|native| {
                crate::history::project::duplicate_history_source_diagnostics(
                    &native.feature_histories,
                )
            })
            .unwrap_or_default();
        let detail = if duplicates.is_empty() {
            String::new()
        } else {
            format!(" Duplicate source evidence: {}.", duplicates.join("; "))
        };
        let inferred = ir
            .model
            .features
            .iter()
            .filter(|feature| {
                feature
                    .source_properties
                    .get("dependencies_decoded")
                    .is_some_and(|value| value == "false")
            })
            .count();
        let state = if inferred > 0 {
            format!(
                " {inferred} feature(s) carry dependencies_decoded=false (inferred, not saved)."
            )
        } else {
            " Dependencies without saved references carry dependencies_decoded=false.".to_owned()
        };
        report.losses.push(SldprtLossCode::HistoryIncompleteReferences.note(format!(
            "{incomplete_history_references} feature history record(s) contain duplicate identities or unresolved parent, dependency, dimension, or child references.{detail}{state}"
        )));
    }
    let feature_positions = &feature_ordinals;
    let evaluated_feature_states = if ir
        .model
        .configurations
        .iter()
        .any(|configuration| !configuration.feature_states.is_empty())
    {
        ir.model
            .configurations
            .iter()
            .flat_map(|configuration| {
                ir.model.features.iter().filter_map(move |feature| {
                    configuration.feature_states.get(&feature.id).map(|state| {
                        EvaluatedFeatureState {
                            feature,
                            dependencies: &state.dependencies,
                            outputs: state.evaluation.outputs(),
                            definition: &state.definition,
                        }
                    })
                })
            })
            .collect::<Vec<_>>()
    } else {
        ir.model
            .features
            .iter()
            .map(|feature| EvaluatedFeatureState {
                feature,
                dependencies: &feature.dependencies,
                outputs: feature.evaluation.outputs(),
                definition: feature.evaluation.definition(),
            })
            .collect::<Vec<_>>()
    };
    let incoherent_feature_edges = evaluated_feature_states
        .iter()
        .filter(|state| {
            let feature = state.feature;
            let parent_incoherent = ir.model.feature_parent(&feature.id).is_some_and(|parent| {
                feature_positions
                    .get(parent)
                    .is_none_or(|ordinal| *ordinal >= feature.ordinal)
            });
            parent_incoherent
                || state.dependencies.iter().any(|dependency| {
                    feature_positions
                        .get(dependency)
                        .is_none_or(|ordinal| *ordinal >= feature.ordinal)
                })
        })
        .count();
    let feature_ordinal_counts =
        count_keys(ir.model.features.iter().map(|feature| feature.ordinal));
    let duplicate_feature_ordinals = feature_ordinal_counts
        .values()
        .filter(|count| **count > 1)
        .copied()
        .sum::<usize>();
    if incoherent_feature_edges > 0 || duplicate_feature_ordinals > 0 {
        report.losses.push(SldprtLossCode::FeatureIncoherentEdges.note(format!(
                "{incoherent_feature_edges} feature record(s) contain missing, repeated, or non-preceding parent/dependency edges; {duplicate_feature_ordinals} feature record(s) share regeneration ordinals."
            )));
    }
    let parameter_owners = ir
        .model
        .parameters
        .iter()
        .map(|parameter| (&parameter.id, &parameter.owner))
        .collect::<BTreeMap<_, _>>();
    let features_by_id = ir
        .model
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<BTreeMap<_, _>>();
    let incoherent_feature_content = ir
        .model
        .features
        .iter()
        .filter(|feature| {
            feature.source_content.iter().any(|content| match content {
                FeatureSourceContent::Text(_) => false,
                FeatureSourceContent::Parameter(parameter) => parameter_owners
                    .get(parameter)
                    .is_none_or(|owner| owner.as_ref() != Some(&feature.id)),
                FeatureSourceContent::Feature(child) => {
                    features_by_id.get(child).is_none_or(|child| {
                        child.ordinal <= feature.ordinal
                            || ir.model.feature_parent(&child.id) != Some(&feature.id)
                    })
                }
            })
        })
        .count();
    if incoherent_feature_content > 0 {
        report.losses.push(SldprtLossCode::FeatureIncoherentContent.note(format!(
                "{incoherent_feature_content} feature record(s) contain missing, repeated, misowned, or structurally inconsistent source-content references."
            )));
    }

    let unresolved_output_scopes = evaluated_feature_states
        .iter()
        .filter(|state| {
            state
                .feature
                .source_properties
                .get("Scope")
                .is_some_and(|scope| !scope.trim().is_empty())
                && state.outputs.is_empty()
        })
        .count();
    if unresolved_output_scopes > 0 {
        report.losses.push(SldprtLossCode::FeatureUnresolvedOutputScope.note(format!(
                "{unresolved_output_scopes} feature(s) retain non-empty native output scopes that do not resolve to model bodies."
            )));
    }
    let mut incoherent_feature_outputs = 0;
    for state in &evaluated_feature_states {
        if has_incoherent_refs(state.outputs, &model_body_ids) {
            incoherent_feature_outputs += 1;
        }
    }
    if incoherent_feature_outputs > 0 {
        report.losses.push(SldprtLossCode::FeatureIncoherentOutputs.note(format!(
                "{incoherent_feature_outputs} feature record(s) contain missing or repeated output body references."
            )));
    }

    let native_planar_constraints = ir
        .model
        .sketch_constraints
        .iter()
        .filter(|constraint| {
            !sketch_constraint_has_complete_neutral_semantics(constraint.definition.kind())
        })
        .count();
    let native_spatial_constraints = ir
        .model
        .spatial_sketch_constraints
        .iter()
        .filter(|constraint| {
            !spatial_sketch_constraint_has_complete_neutral_semantics(constraint.definition.kind())
        })
        .count();
    let native_constraints = native_planar_constraints + native_spatial_constraints;
    if native_constraints > 0 {
        report.losses.push(SldprtLossCode::SketchNativeConstraint.note(format!(
                "{native_constraints} planar or spatial sketch constraint(s) retain native relation kinds and operands without complete neutral geometric semantics."
            )));
    }

    let native_sketch_geometry = ir
        .model
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                *entity.geometry.definition(),
                SketchGeometryDefinition::Native { .. }
            )
        })
        .count()
        + ir.model
            .spatial_sketch_entities
            .iter()
            .filter(|entity| {
                matches!(
                    *entity.geometry.definition(),
                    SpatialSketchGeometryDefinition::Native { .. }
                )
            })
            .count();
    if native_sketch_geometry > 0 {
        report.losses.push(SldprtLossCode::SketchNativeGeometry.note(format!(
                "{native_sketch_geometry} sketch entity geometry record(s) retain native kinds without solved neutral geometry."
            )));
    }

    let unprojected_relations = match native.as_ref() {
        Some(native) => unprojected_sketch_relation_records(ir, native),
        None => 0,
    };
    if unprojected_relations > 0 {
        report.losses.push(SldprtLossCode::SketchRelationUnprojected.note(format!(
                "{unprojected_relations} native sketch relation record(s) have no projected neutral constraint."
            )));
    }
    let multiply_projected_relations = match native.as_ref() {
        Some(native) => multiply_projected_sketch_relation_records(ir, native),
        None => 0,
    };
    if multiply_projected_relations > 0 {
        report.losses.push(SldprtLossCode::SketchRelationMultiplyProjected.note(format!(
                "{multiply_projected_relations} native sketch relation record(s) are claimed by multiple neutral objects."
            )));
    }

    let native_features = evaluated_feature_states
        .iter()
        .filter(|state| native_feature_has_operation_evidence(state))
        .count();
    if native_features > 0 {
        report.losses.push(SldprtLossCode::FeatureNativeKindRetained.note(format!(
                "{native_features} feature(s) retain their native kind without a complete neutral operation definition."
            )));
    }
    let unbound_feature_input_objects = match native.as_ref() {
        Some(native) => unbound_feature_input_operation_objects(native),
        None => 0,
    };
    if unbound_feature_input_objects > 0 {
        report.losses.push(SldprtLossCode::FeatureInputObjectUnbound.note(format!(
                "{unbound_feature_input_objects} native feature-input operation object(s) do not bind uniquely to a history feature."
            )));
    }

    let incomplete_edge_selection = |selection: &EdgeSelection| match selection {
        EdgeSelection::Edges(edges) | EdgeSelection::Resolved { edges, .. } => edges.is_empty(),
        EdgeSelection::Historical { .. } => false,
        EdgeSelection::HistoricalPartial { .. } => true,
        EdgeSelection::Generated { .. } => false,
        EdgeSelection::All => false,
        EdgeSelection::Unresolved | EdgeSelection::Native(_) => true,
    };
    let incomplete_face_selection = |selection: &FaceSelection| match selection {
        FaceSelection::Faces(faces) | FaceSelection::Resolved { faces, .. } => faces.is_empty(),
        FaceSelection::Historical { .. } => false,
        FaceSelection::HistoricalPartial { .. } => true,
        FaceSelection::Generated { .. } => false,
        FaceSelection::Unresolved | FaceSelection::Native(_) => true,
    };
    let incomplete_optional_face_selection = |selection: &FaceSelection| match selection {
        FaceSelection::Faces(_) | FaceSelection::Resolved { .. } => false,
        FaceSelection::Historical { .. } => false,
        FaceSelection::HistoricalPartial { .. } => true,
        FaceSelection::Generated { .. } => false,
        FaceSelection::Unresolved | FaceSelection::Native(_) => true,
    };
    let incomplete_body_selection = |selection: &BodySelection| match selection {
        BodySelection::Bodies(bodies) | BodySelection::Resolved { bodies, .. } => bodies.is_empty(),
        BodySelection::Historical { bodies, .. } => bodies.is_empty(),
        BodySelection::ResolvedSet { .. }
        | BodySelection::HistoricalSet { .. }
        | BodySelection::GeneratedSet { .. } => false,
        BodySelection::Generated { bodies, .. } => bodies.is_empty(),
        BodySelection::Local { bodies, .. } => bodies.is_empty(),
        BodySelection::Occurrence { bodies, .. } => bodies.is_empty(),
        BodySelection::Unresolved | BodySelection::Native(_) | BodySelection::NativeSet(_) => true,
    };
    let profile_data = crate::resolved_features::profile_data::FeatureProfileData::new(&ir.model);
    let incomplete_planar_profile = |profile: &PlanarProfileRef| match profile {
        PlanarProfileRef::Faces(faces) => faces.is_empty(),
        PlanarProfileRef::Unresolved(_) | PlanarProfileRef::Native(_) => true,
        PlanarProfileRef::Generated { .. }
        | PlanarProfileRef::SketchProfiles { .. }
        | PlanarProfileRef::SketchRegions { .. }
        | PlanarProfileRef::SketchEntities { .. }
        | PlanarProfileRef::SketchSelection { .. }
        | PlanarProfileRef::HistoricalFaces { .. }
        | PlanarProfileRef::Sketch(_) => false,
        PlanarProfileRef::Feature(feature) => !profile_data.has_curves(feature),
    };
    let incomplete_profile = |profile: &ProfileRef| match profile {
        ProfileRef::SpatialSketchProfiles { .. } | ProfileRef::SpatialSketchSelection { .. } => {
            false
        }
        ProfileRef::Planar(profile) => incomplete_planar_profile(profile),
    };
    let incomplete_path = |path: &PathRef| match path {
        PathRef::Edges(edges) => edges.is_empty(),
        PathRef::Curves(curves) => curves.is_empty(),
        PathRef::HistoricalEdges { .. } => false,
        PathRef::SpatialSketchSelection { .. } => false,
        PathRef::Unresolved(_) | PathRef::Native(_) => true,
        PathRef::Sketch(_) => false,
        PathRef::SketchCurves { .. } => false,
        PathRef::SpatialSketchCurves { .. } => false,
    };
    let incomplete_vertex_selection =
        |selection: &cadmpeg_ir::features::selections::VertexSelection| {
            matches!(
                selection,
                cadmpeg_ir::features::selections::VertexSelection::Unresolved
                    | cadmpeg_ir::features::selections::VertexSelection::Native(_)
            )
        };
    let incomplete_linear_termination = |termination: &LinearTermination| match termination {
        LinearTermination::Unresolved {} => true,
        LinearTermination::ToFace { face, .. }
        | LinearTermination::OffsetFromFace { face, .. }
        | LinearTermination::ToShape { target: face } => incomplete_face_selection(face),
        LinearTermination::ToVertex { vertex } => incomplete_vertex_selection(vertex),
        LinearTermination::Blind { .. }
        | LinearTermination::ThroughAll {}
        | LinearTermination::ThroughNext {}
        | LinearTermination::ToFirst {}
        | LinearTermination::ToLast {}
        | LinearTermination::ToPlane { .. } => false,
    };
    let incomplete_angular_termination = |termination: &AngularTermination| match termination {
        AngularTermination::Unresolved {} => true,
        AngularTermination::ToFace { face, .. }
        | AngularTermination::OffsetFromFace { face, .. }
        | AngularTermination::ToShape { target: face } => incomplete_face_selection(face),
        AngularTermination::ToVertex { vertex } => incomplete_vertex_selection(vertex),
        AngularTermination::ThroughAll {}
        | AngularTermination::ThroughNext {}
        | AngularTermination::ToFirst {}
        | AngularTermination::ToLast {}
        | AngularTermination::ToPlane { .. }
        | AngularTermination::Angle { .. } => false,
    };
    let incomplete_extrude_extent = |extent: &ExtrudeExtent| match extent {
        ExtrudeExtent::OneSided { side } | ExtrudeExtent::Symmetric { side } => {
            incomplete_linear_termination(&side.termination)
        }
        ExtrudeExtent::TwoSided { first, second } => {
            incomplete_linear_termination(&first.termination)
                || incomplete_linear_termination(&second.termination)
        }
    };
    let incomplete_revolve_extent = |extent: &RevolveExtent| match extent {
        RevolveExtent::OneSided { termination } | RevolveExtent::Symmetric { termination } => {
            incomplete_angular_termination(termination)
        }
        RevolveExtent::TwoSided { first, second } => {
            incomplete_angular_termination(first) || incomplete_angular_termination(second)
        }
    };
    let incomplete_chamfer_groups =
        |groups: &cadmpeg_ir::features::selections::NonEmptyMembers<ChamferGroup>| {
            groups.is_empty()
                || groups.iter().any(|group| {
                    incomplete_edge_selection(&group.edges) || group.spec.is_unresolved()
                })
        };
    let unresolved_extrude_directions = ir
        .model
        .features
        .iter()
        .map(|feature| feature.evaluation.definition())
        .chain(ir.model.configurations.iter().flat_map(|configuration| {
            configuration
                .feature_states
                .values()
                .map(|state| &state.definition)
        }))
        .filter(|definition| {
            matches!(
                definition.operation(),
                FeatureOperation::Extrude {
                    direction: cadmpeg_ir::features::extents::ExtrudeDirection::Unresolved {},
                    ..
                }
            )
        })
        .count();
    if unresolved_extrude_directions > 0 {
        report.losses.push(SldprtLossCode::FeatureExtrudeDirectionUnresolved.note(format!(
            "{unresolved_extrude_directions} extrusion definition(s) retain native travel sense because finite start and opposite end caps contradict the implicit direction."
        )));
    }
    let unresolved_extrude_starts = ir
        .model
        .features
        .iter()
        .map(|feature| feature.evaluation.definition())
        .chain(ir.model.configurations.iter().flat_map(|configuration| {
            configuration
                .feature_states
                .values()
                .map(|state| &state.definition)
        }))
        .filter(|definition| {
            matches!(
                definition.operation(),
                FeatureOperation::Extrude {
                    start: cadmpeg_ir::features::extents::ExtrudeStart::Unresolved {},
                    ..
                }
            )
        })
        .count();
    if unresolved_extrude_starts > 0 {
        report.losses.push(SldprtLossCode::FeatureExtrudeStartUnresolved.note(format!(
            "{unresolved_extrude_starts} extrusion definition(s) retain a native start condition that is neither the profile plane nor an offset plane with an owned scalar."
        )));
    }
    let incomplete_typed_features = evaluated_feature_states
        .iter()
        .filter(|state| {
            let definition = state.definition.operation();
            match definition {
                FeatureOperation::TreeNode { .. }
                | FeatureOperation::DatumPrincipalPlane { .. }
                | FeatureOperation::DatumPlane { .. }
                | FeatureOperation::DatumThreePointPlane { .. }
                | FeatureOperation::DatumAxis { .. }
                | FeatureOperation::DatumPoint { .. }
                | FeatureOperation::DatumCoordinateSystem { .. }
                | FeatureOperation::EquationCurve { .. }
                | FeatureOperation::Helix { .. } => false,
                FeatureOperation::BaseFeature { bodies } => incomplete_body_selection(bodies),
                FeatureOperation::InsertBodies { bodies } => !bodies.is_resolved(),
                FeatureOperation::MeshGenerateFaceGroups { .. }
                | FeatureOperation::MeshCombineFaceGroups { .. } => true,
                FeatureOperation::MeshImport { .. }
                | FeatureOperation::MeshSection { .. }
                | FeatureOperation::MeshModify { .. }
                | FeatureOperation::MeshConvert(_) => false,
                FeatureOperation::InsertComponent { occurrence } => !ir
                    .model
                    .occurrences
                    .iter()
                    .any(|candidate| candidate.id == *occurrence),
                FeatureOperation::InsertComponents { components } => {
                    !components.is_resolved()
                        || components.occurrences().iter().any(|occurrence| {
                            !ir.model
                                .occurrences
                                .iter()
                                .any(|candidate| candidate.id == *occurrence)
                        })
                }
                FeatureOperation::CapturedComponentPositions { positions } => {
                    positions.iter().any(|position| {
                        position.occurrence.as_ref().is_none_or(|occurrence| {
                            !ir.model
                                .occurrences
                                .iter()
                                .any(|candidate| candidate.id == *occurrence)
                        }) || matches!(
                            position.transform,
                            cadmpeg_ir::features::tree::CapturedPositionTransform::Native { .. }
                        )
                    })
                }
                FeatureOperation::ComponentTransfer {
                    occurrence,
                    component,
                    source_owner,
                    target_owner,
                    target_transform,
                    ..
                } => {
                    occurrence.as_ref().is_none_or(|occurrence| {
                        !ir.model
                            .occurrences
                            .iter()
                            .any(|candidate| candidate.id == *occurrence)
                    }) || [component, source_owner, target_owner]
                        .into_iter()
                        .any(|definition| {
                            definition.as_ref().is_none_or(|definition| {
                                !ir.model
                                    .product_definitions
                                    .iter()
                                    .any(|candidate| candidate.id == *definition)
                            })
                        })
                        || target_transform.is_none()
                }
                FeatureOperation::AssemblyJoint { joint } => !ir
                    .model
                    .assembly_joints
                    .iter()
                    .any(|candidate| candidate.id == *joint),
                FeatureOperation::ReferenceImage { asset, .. }
                | FeatureOperation::Decal { asset, .. } => !ir
                    .model
                    .assets
                    .iter()
                    .any(|candidate| candidate.id == *asset),
                FeatureOperation::StoredGeometry {} => state.outputs.is_empty(),
                FeatureOperation::ExtractBody { source } => incomplete_body_selection(source),
                FeatureOperation::DerivedGeometry { source } => {
                    feature_positions
                        .get(source)
                        .is_none_or(|ordinal| *ordinal >= state.feature.ordinal)
                        || !state.dependencies.contains(source)
                }
                FeatureOperation::ImportedGeometry { path, .. } => path.trim().is_empty(),
                FeatureOperation::Form(construction) => !construction.membership_is_complete() || construction.committed_cages().next().is_none(),
                FeatureOperation::PointGeometry { .. }
                | FeatureOperation::LineSegment { .. }
                | FeatureOperation::CircularArc { .. }
                | FeatureOperation::EllipticArc { .. }
                | FeatureOperation::PlanarPatch { .. } => false,
                FeatureOperation::Polyline { .. } => false,
                FeatureOperation::RegularPolygonCurve { .. } => false,
                FeatureOperation::FaceFromShapes { sources, .. } => {
                    incomplete_body_selection(sources)
                }
                FeatureOperation::Block {
                    dimensions,
                    placement,
                    ..
                } => dimensions.is_none() || placement.is_none(),
                FeatureOperation::ProjectOnSurface {
                    sources,
                    support_face,
                    ..
                } => incomplete_path(sources) || incomplete_face_selection(support_face),
                FeatureOperation::Coil {
                    construction,
                    result,
                } => {
                    matches!(
                        construction.placement,
                        cadmpeg_ir::features::sweeps::CoilPlacement::Native { .. }
                    ) || match result {
                        cadmpeg_ir::features::operation_settings::SolidFeatureResult::NewBody {} => false,
                        cadmpeg_ir::features::operation_settings::SolidFeatureResult::Boolean { targets, .. } => {
                            incomplete_body_selection(targets)
                        }
                    }
                }
                FeatureOperation::Sphere { op, .. }
                | FeatureOperation::Torus { op, .. }
                | FeatureOperation::Primitive { op, .. } => *op == BooleanOp::Unresolved,
                FeatureOperation::CosmeticThread {
                    face,
                    diameter,
                    extent,
                    ..
                } => incomplete_face_selection(face) || diameter.is_none() || extent.is_none(),
                FeatureOperation::SketchBlockDefinition { sketch } => sketch.is_none(),
                FeatureOperation::SketchBlockInstance { block, placement } => {
                    block.is_none() || placement.is_none()
                }
                FeatureOperation::DatumOffsetPlane { reference, .. } => {
                    reference.as_ref().is_none_or(|reference| match reference {
                        cadmpeg_ir::features::datums::DatumPlaneReference::Feature { .. } => false,
                        cadmpeg_ir::features::datums::DatumPlaneReference::Face { face } => {
                            incomplete_face_selection(face)
                        }
                        cadmpeg_ir::features::datums::DatumPlaneReference::ResolvedPlane { .. } => false,
                    })
                }
                FeatureOperation::ProjectedCurve {
                    source,
                    target_faces,
                    direction,
                    bidirectional,
                } => {
                    incomplete_path(source)
                        || incomplete_face_selection(target_faces)
                        || matches!(
                            direction,
                            cadmpeg_ir::features::surface_inputs::CurveProjectionDirection::State(
                                cadmpeg_ir::features::surface_inputs::CurveProjectionDirectionState::Unresolved
                            )
                        )
                        || bidirectional.is_none()
                }
                FeatureOperation::CompositeCurve { segments, .. } => {
                    segments.is_empty() || segments.iter().any(incomplete_path)
                }
                FeatureOperation::HelixNativeAxis { .. } => true,
                FeatureOperation::Wrap { profile, face, .. } => {
                    incomplete_planar_profile(profile) || incomplete_face_selection(face)
                }
                FeatureOperation::Sketch { sketch, .. } => sketch.id().is_none(),
                FeatureOperation::SpatialSketch { sketch } => sketch.is_none(),
                FeatureOperation::Extrude {
                    profile,
                    direction,
                    start,
                    extent,
                    op,
                    ..
                } => {
                    incomplete_profile(profile)
                        || matches!(
                            direction,
                            cadmpeg_ir::features::extents::ExtrudeDirection::Unresolved {}
                        )
                        || match start {
                            cadmpeg_ir::features::extents::ExtrudeStart::Unresolved {} => true,
                            cadmpeg_ir::features::extents::ExtrudeStart::FromFace { face, .. } => {
                                incomplete_face_selection(face)
                            }
                            cadmpeg_ir::features::extents::ExtrudeStart::ProfilePlane {}
                            | cadmpeg_ir::features::extents::ExtrudeStart::OffsetProfilePlane { .. }
                            | cadmpeg_ir::features::extents::ExtrudeStart::FromPlane { .. } => false,
                        }
                        || matches!(
                            direction,
                            cadmpeg_ir::features::extents::ExtrudeDirection::Explicit {
                                source: Some(ExtrusionDirectionSource::Edge { reference }),
                                ..
                            }
                                if incomplete_path(reference)
                        )
                        || incomplete_extrude_extent(extent)
                        || *op == BooleanOp::Unresolved
                }
                FeatureOperation::Revolve { construction, op } => match construction {
                    cadmpeg_ir::features::revolve::RevolveConstruction::Unresolved(_) => true,
                    cadmpeg_ir::features::revolve::RevolveConstruction::Resolved {
                        profile, extent, ..
                    } => {
                        incomplete_planar_profile(profile)
                            || incomplete_revolve_extent(extent)
                            || *op == BooleanOp::Unresolved
                    }
                },
                FeatureOperation::Sweep {
                    shape,
                    path,
                    orientation,
                    ..
                } => {
                    let mode = shape.mode();
                    shape.any_section_is_unresolved()
                        || shape.referenced_profiles().any(incomplete_planar_profile)
                        || path.as_ref().is_none_or(incomplete_path)
                        || matches!(
                            orientation,
                            Some(cadmpeg_ir::features::sweeps::SweepOrientation::Auxiliary { path, .. })
                                if incomplete_path(path)
                        )
                        || matches!(mode, cadmpeg_ir::features::sweeps::SweepMode::Unresolved {})
                }
                FeatureOperation::HelicalSweep { construction, op } => {
                    incomplete_planar_profile(&construction.profile) || *op == BooleanOp::Unresolved
                }
                FeatureOperation::Binder {
                    sources,
                    construction,
                } => {
                    sources.is_empty()
                        || sources.iter().any(|source| {
                            incomplete_binder_target(
                                &source.target,
                                feature_positions,
                                state.feature.ordinal,
                                state.dependencies,
                            ) || source
                                .subelements
                                .iter()
                                .any(|subelement| subelement.as_str().trim().is_empty())
                        })
                        || matches!(
                            construction,
                            cadmpeg_ir::features::binders::BinderConstruction::Shape { .. }
                                if sources.len() != 1
                        )
                        || matches!(
                            construction,
                            cadmpeg_ir::features::binders::BinderConstruction::SubShape {
                                context: Some(context),
                                ..
                            } if incomplete_binder_target(
                                context,
                                feature_positions,
                                state.feature.ordinal,
                                state.dependencies,
                            )
                        )
                }
                FeatureOperation::Loft {
                    sections,
                    guidance,
                    op,
                    ..
                } => {
                    sections.len() < 2
                        || sections.iter().any(|section| match section {
                            LoftSection::Profile(profile) => incomplete_profile(profile),
                            LoftSection::Point(LoftPointSection::Native(_)) => true,
                            LoftSection::Point(_) => false,
                        })
                        || match guidance {
                            cadmpeg_ir::features::LoftGuidance::Guides(guides) => {
                                guides.iter().any(incomplete_path)
                            }
                            cadmpeg_ir::features::LoftGuidance::Centerline(centerline) => {
                                incomplete_path(centerline)
                            }
                        }
                        || *op == BooleanOp::Unresolved
                }
                FeatureOperation::Rib { construction, op } => {
                    construction
                        .profile
                        .as_ref()
                        .is_none_or(incomplete_planar_profile)
                        || construction.direction.is_none()
                        || construction.thickness.is_none()
                        || construction.side.is_none()
                        || matches!(
                            construction.draft,
                            cadmpeg_ir::features::revolve::RibDraft::Unresolved
                        )
                        || *op == BooleanOp::Unresolved
                }
                FeatureOperation::SheetMetalBaseFlange { profile, .. } => {
                    incomplete_planar_profile(profile)
                }
                FeatureOperation::SheetMetalAttachedPlate {
                    profile,
                    attachment,
                    ..
                } => incomplete_planar_profile(profile) || incomplete_edge_selection(attachment),
                FeatureOperation::SheetMetalBend { attachment, .. } => {
                    incomplete_edge_selection(attachment)
                }
                FeatureOperation::SheetMetalContourFlange { construction } => {
                    construction.profile.as_ref().is_none_or(incomplete_planar_profile)
                        || construction.direction.is_none()
                        || construction.extent.as_ref().is_none_or(incomplete_extrude_extent)
                        || construction.thickness.is_none()
                        || construction.inside_radius.is_none()
                        || construction.side.is_none()
                        || construction.neutral_factor.is_none()
                }
                FeatureOperation::SheetMetalUnfold { construction } => {
                    construction.stationary.as_ref().is_none_or(incomplete_face_selection)
                        || construction.all_bends.is_none()
                        || (construction.all_bends != Some(true)
                            && construction.bends.as_ref().is_none_or(incomplete_face_selection))
                        || construction.neutral_factor.is_none()
                }
                FeatureOperation::SheetMetalRefold { construction } => {
                    construction.unfold.is_none()
                }
                FeatureOperation::SheetMetalBendLines { construction } => {
                    construction.bends.is_empty()
                        || construction.bends.iter().any(|bend| {
                            bend.angle.is_none()
                                || bend.line.as_ref().is_none_or(incomplete_path)
                        })
                        || construction.stationary.as_ref().is_none_or(incomplete_face_selection)
                        || construction.inside_radius.is_none()
                }
                FeatureOperation::SheetMetalCorner { .. } => false,
                FeatureOperation::SheetMetalEdgeFlange(construction) => {
                    !construction.has_all_inputs()
                        || construction.edges.as_ref().is_none_or(incomplete_edge_selection)
                        || matches!(construction.width, Some(cadmpeg_ir::features::sheet_metal_forms::SheetMetalFlangeWidth::TwoOffsetsPerEdge { .. }))
                }
                FeatureOperation::SheetMetalHem { .. } => true,
                FeatureOperation::Fillet { groups } => {
                    groups.is_empty()
                        || groups.iter().any(|group| {
                            incomplete_edge_selection(&group.edges) || group.radius.is_unresolved()
                        })
                }
                FeatureOperation::FullRoundFillet { groups } => {
                    groups.is_empty()
                        || groups.iter().any(|group| {
                            incomplete_face_selection(group.center_faces())
                                || matches!(
                                    group.side_one_faces(),
                                    FullRoundSideSelection::Unresolved
                                )
                                || matches!(
                                    group.side_two_faces(),
                                    FullRoundSideSelection::Unresolved
                                )
                                || matches!(
                                    group.side_one_faces(),
                                    FullRoundSideSelection::Explicit(
                                        ref selection
                                    ) if incomplete_face_selection(selection)
                                )
                                || matches!(
                                    group.side_two_faces(),
                                    FullRoundSideSelection::Explicit(
                                        ref selection
                                    ) if incomplete_face_selection(selection)
                                )
                        })
                }
                FeatureOperation::Chamfer { groups, .. } => incomplete_chamfer_groups(groups),
                FeatureOperation::FaceBlend { operands, radius } => {
                    let first_faces = operands.first_faces();
                    let second_faces = operands.second_faces();
                    incomplete_face_selection(first_faces)
                        || incomplete_face_selection(second_faces)
                        || radius.is_unresolved()
                }
                FeatureOperation::Shell {
                    bodies,
                    removed_faces,
                    thickness,
                    outward,
                    mode,
                    join,
                    resolve_intersections,
                    allow_self_intersections,
                } => {
                    bodies.as_ref().is_some_and(incomplete_body_selection)
                        || incomplete_optional_face_selection(removed_faces)
                        || thickness.is_none()
                        || outward.is_none()
                        || mode.is_none()
                        || join.is_none()
                        || resolve_intersections.is_none()
                        || allow_self_intersections.is_none()
                }
                FeatureOperation::OffsetShape { source, .. }
                | FeatureOperation::RefineShape { source }
                | FeatureOperation::ReverseShape { source } => incomplete_body_selection(source),
                FeatureOperation::Compound { members } => incomplete_body_selection(members),
                FeatureOperation::RuledBetweenCurves { first, second, .. } => {
                    incomplete_path(first) || incomplete_path(second)
                }
                FeatureOperation::SectionShape {
                    operands,
                    approximate,
                } => {
                    let first = operands.first();
                    let second = operands.second();
                    incomplete_body_selection(first)
                        || incomplete_body_selection(second)
                        || approximate.is_none()
                }
                FeatureOperation::MirrorShape {
                    source,
                    plane_reference,
                    ..
                } => {
                    incomplete_body_selection(source)
                        || plane_reference
                            .as_ref()
                            .is_some_and(incomplete_face_selection)
                }
                FeatureOperation::Thicken {
                    faces,
                    thickness,
                    side, result, .. } => incomplete_face_selection(faces) || thickness.is_none() || side.is_none()
                    || matches!(result, Some(cadmpeg_ir::features::operation_settings::SolidFeatureResult::Boolean { targets, .. }) if incomplete_body_selection(targets)),
                FeatureOperation::OffsetSurface { faces, distance } => {
                    incomplete_face_selection(faces) || distance.is_none()
                }
                FeatureOperation::KnitSurface {
                    faces,
                    merge_entities,
                    create_solid,
                    ..
                } => {
                    incomplete_face_selection(faces)
                        || merge_entities.is_none()
                        || create_solid.is_none()
                }
                FeatureOperation::UntrimSurface {
                    faces,
                    loops,
                    extension,
                } => {
                    incomplete_face_selection(faces)
                        || extension.is_none()
                        || match loops {
                            cadmpeg_ir::features::surfaces::UntrimLoops::Unresolved {} => true,
                            cadmpeg_ir::features::surfaces::UntrimLoops::Selected { edges } => {
                                incomplete_edge_selection(edges)
                            }
                            _ => false,
                        }
                }
                FeatureOperation::ExtendSurface {
                    faces,
                    distance,
                    method,
                } => {
                    incomplete_face_selection(faces)
                        || distance.is_none()
                        || *method == cadmpeg_ir::features::surface_inputs::SurfaceExtension::Unresolved
                }
                FeatureOperation::FilledSurface {
                    boundary,
                    support_faces,
                    continuity,
                    merge_result,
                    ..
                } => {
                    (match boundary {
                        SurfaceBoundary::Edges(edges) => incomplete_edge_selection(edges),
                        SurfaceBoundary::Path(path) => incomplete_path(path),
                    }) || if continuity.as_ref().and_then(cadmpeg_ir::features::surface_inputs::FilledSurfaceContinuity::uniform_continuity)
                        == Some(cadmpeg_ir::features::surface_inputs::SurfaceContinuity::Contact)
                    {
                        incomplete_optional_face_selection(support_faces)
                    } else {
                        incomplete_face_selection(support_faces)
                    } || continuity.is_none()
                        || merge_result.is_none()
                }
                FeatureOperation::TrimSurface {
                    faces, tool, keep, ..
                } => {
                    incomplete_face_selection(faces)
                        || incomplete_path(tool)
                        || *keep == cadmpeg_ir::features::surface_inputs::TrimRegion::Unresolved
                }
                FeatureOperation::RuledSurface {
                    edges,
                    support_faces,
                    mode,
                    ..
                } => {
                    incomplete_edge_selection(edges)
                        || if matches!(
                            mode,
                            cadmpeg_ir::features::surface_inputs::RuledSurfaceMode::Direction { .. }
                        ) {
                            incomplete_optional_face_selection(support_faces)
                        } else {
                            incomplete_face_selection(support_faces)
                        }
                }
                FeatureOperation::Draft {
                    faces,
                    anchor,
                    angle,
                    outward,
                    ..
                } => {
                    incomplete_face_selection(faces)
                        || match anchor {
                            cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane { plane, .. } => {
                                incomplete_face_selection(plane)
                            }
                            cadmpeg_ir::features::direct_edit::DraftAnchor::PartingLine { tool, .. } => {
                                incomplete_face_selection(tool)
                            }
                        }
                        || anchor.pull().is_none()
                        || angle.is_none()
                        || (matches!(
                            anchor,
                            cadmpeg_ir::features::direct_edit::DraftAnchor::NeutralPlane { .. }
                        ) && outward.is_none())
                }
                FeatureOperation::Combine {
                    operands,
                    destination,
                    ..
                } => {
                    let target = operands.target();
                    let tools = operands.tools();
                    incomplete_body_selection(target)
                        || incomplete_body_selection(tools)
                        || matches!(
                            destination,
                            cadmpeg_ir::features::operation_settings::CombineDestination::NewComponent
                        )
                }
                FeatureOperation::BoundaryFill { tools, cells, plane_tools, .. } => {
                    incomplete_body_selection(tools)
                        || !plane_tools.is_empty()
                        || cells.iter().any(|cell| match cell {
                            BoundaryFillCell::BodyRegion(body) => {
                                incomplete_body_selection(body)
                            }
                            BoundaryFillCell::Recorded { .. } => true,
                        })
                }
                FeatureOperation::CutWithSurface { targets, tools, .. } => {
                    incomplete_body_selection(targets) || incomplete_face_selection(tools)
                }
                FeatureOperation::TrimBodies { operands, keep } => {
                    let targets = operands.targets();
                    let tools = operands.tools();
                    incomplete_body_selection(targets)
                        || incomplete_body_selection(tools)
                        || *keep == cadmpeg_ir::features::operation_settings::BodyTrimSide::Unresolved
                }
                FeatureOperation::TrimBodiesAtPlane { targets, keep, .. } => {
                    incomplete_body_selection(targets)
                        || *keep == cadmpeg_ir::features::operation_settings::BodyTrimSide::Unresolved
                }
                FeatureOperation::SilhouetteSplit { target, direction, mode } => {
                    incomplete_body_selection(target)
                        || direction.is_none()
                        || *mode == cadmpeg_ir::features::surfaces::SilhouetteSplitMode::Unresolved
                }
        FeatureOperation::SplitBody { targets, tool, .. } => {
                    incomplete_body_selection(targets)
                        || match tool {
                            SplitBodyTool::Faces(faces) => incomplete_face_selection(faces),
                            SplitBodyTool::Plane { .. } => false,
                        }
                }
                FeatureOperation::SplitFace {
                    targets,
                    tool,
                    method,
                } => {
                    incomplete_face_selection(targets)
                        || match tool {
                            SplitFaceTool::Path(path) => incomplete_path(path),
                            SplitFaceTool::Faces(faces) => incomplete_face_selection(faces),
                            SplitFaceTool::Native(_) => true,
                            SplitFaceTool::Plane { .. } | SplitFaceTool::Planes { .. } => false,
                        }
                        || match method {
                            cadmpeg_ir::features::surfaces::SplitFaceMethod::Unresolved {} => true,
                            cadmpeg_ir::features::surfaces::SplitFaceMethod::SurfaceIntersection {
                                ..
                            }
                            | cadmpeg_ir::features::surfaces::SplitFaceMethod::ClosestPoint {} => false,
                            cadmpeg_ir::features::surfaces::SplitFaceMethod::AlongVector { .. } => true,
                        }
                }
                FeatureOperation::SewBodies {
                    bodies,
                    gap_tolerance,
                } => incomplete_body_selection(bodies) || gap_tolerance.is_none(),
                FeatureOperation::DeleteBody { bodies, mode } => {
                    incomplete_body_selection(bodies) || *mode == BodyRetentionMode::Unresolved
                }
                FeatureOperation::DeleteFace { faces, .. }
                | FeatureOperation::UnstitchFaces { faces } => incomplete_face_selection(faces),
                FeatureOperation::ReplaceFace { operands } => {
                    let targets = operands.targets();
                    let replacements = operands.replacements();
                    incomplete_face_selection(targets) || incomplete_face_selection(replacements)
                }
                FeatureOperation::MoveFace { faces, .. } => incomplete_face_selection(faces),
                FeatureOperation::MoveBody { bodies, .. } => incomplete_body_selection(bodies),
                FeatureOperation::Dome {
                    faces,
                    height,
                    elliptical,
                    reverse,
                } => {
                    incomplete_face_selection(faces)
                        || height.is_none()
                        || elliptical.is_none()
                        || reverse.is_none()
                }
                FeatureOperation::Flex { axis, mode } => {
                    axis.is_none()
                        || matches!(mode, cadmpeg_ir::features::direct_edit::FlexMode::Unresolved { .. })
                }
                FeatureOperation::Scale {
                    bodies,
                    center,
                    factors,
                } => {
                    incomplete_body_selection(bodies)
                        || center.as_ref().is_none_or(|center| {
                            matches!(center, cadmpeg_ir::features::direct_edit::ScaleCenter::Native(_))
                        })
                        || factors.resolved().is_none()
                }
                FeatureOperation::Hole {
                    profile,
                    face,
                    placements,
                    shape,
                    extent,
                    ..
                } => {
                    let construction = shape.construction();
                    let exit_kind = shape.exit_kind();
                    let diameter = shape.diameter();
                    let exit_kind_is_unresolved = exit_kind
                        .as_ref()
                        .is_some_and(cadmpeg_ir::features::holes::HoleKind::is_unresolved);
                    profile.as_ref().is_some_and(incomplete_planar_profile)
                        || face.as_ref().is_some_and(incomplete_face_selection)
                        || placements.is_none()
                        || matches!(
                            construction,
                            cadmpeg_ir::features::holes::HoleConstruction::Form { kind, .. }
                                if kind.is_unresolved()
                        )
                        || exit_kind_is_unresolved
                        || diameter.is_none()
                        || extent.as_ref().is_none_or(incomplete_linear_termination)
                }
                FeatureOperation::Pattern { seeds, pattern } => {
                    seeds.is_empty()
                        || seeds.iter().any(|seed| match seed {
                            cadmpeg_ir::features::patterns::PatternSeed::Feature(_) => false,
                            cadmpeg_ir::features::patterns::PatternSeed::Native(_) => true,
                            cadmpeg_ir::features::patterns::PatternSeed::Faces(faces) => {
                                incomplete_face_selection(faces)
                            }
                            cadmpeg_ir::features::patterns::PatternSeed::Bodies(bodies) => {
                                incomplete_body_selection(bodies)
                            }
                            cadmpeg_ir::features::patterns::PatternSeed::Occurrences(
                                occurrences,
                            ) => occurrences.is_empty(),
                        })
                        || incomplete_pattern(pattern, &incomplete_path)
                }
                FeatureOperation::Native { .. } => false,
                // Unresolved construction retained as native.
                FeatureOperation::Unresolved { .. } => true,
            }
        })
        .count();
    if incomplete_typed_features > 0 {
        report.losses.push(SldprtLossCode::FeatureTypedOperandIncomplete.note(format!(
            "{incomplete_typed_features} typed feature(s) retain native or unresolved required operation operands."
        )));
    }

    let missing_profile_curves = profile_data.missing_extrudes(&ir.model).count();
    if missing_profile_curves > 0 {
        report.losses.push(SldprtLossCode::FeatureProfileCurvesUnavailable.note(format!(
            "{missing_profile_curves} extrusion feature-reference profile(s) lack decoded non-construction curves."
        )));
    }

    let refused_edge_terminals = match native.as_ref() {
        Some(native) => crate::resolved_features::selections::edge_owners::refused_selection_count(
            ctx,
            &native.feature_histories,
            &native.feature_input_lanes,
        )?,
        None => 0,
    };
    if refused_edge_terminals > 0 {
        report.losses.push(SldprtLossCode::FeatureEdgeTerminalUnresolved.note(format!(
            "{refused_edge_terminals} native edge selection(s) retain an unresolved terminal feature owner."
        )));
    }

    let ambiguous_thin_operations = native.as_ref().map_or(0, |native| {
        let histories = crate::records::HistoryFeatures::new(&native.feature_histories);
        let lane_names = native
            .feature_input_lanes
            .iter()
            .map(|lane| {
                (
                    lane,
                    crate::resolved_features::scalars::FeatureObjectNames::new(&lane.names),
                )
            })
            .collect::<Vec<_>>();
        evaluated_feature_states
            .iter()
            .filter(|state| {
                matches!(
                    state.definition,
                    FeatureDefinition::Operation(FeatureOperation::Extrude {
                        op: BooleanOp::Unresolved,
                        ..
                    })
                ) && state
                    .feature
                    .native_ref
                    .as_deref()
                    .and_then(|reference| histories.get(reference))
                    .is_some_and(|feature| {
                        crate::resolved_features::operations::ambiguous_thin_join_operation(
                            feature,
                            &lane_names,
                        )
                    })
            })
            .count()
    });
    if ambiguous_thin_operations > 0 {
        report.losses.push(SldprtLossCode::FeatureThinOperationAmbiguous.note(format!(
            "{ambiguous_thin_operations} thin extrusion state(s) retain an ambiguous inline Boolean operation."
        )));
    }

    let unresolved_body_modes = evaluated_feature_states
        .iter()
        .filter(|state| {
            matches!(
                state.definition,
                FeatureDefinition::Operation(FeatureOperation::DeleteBody {
                    mode: BodyRetentionMode::Unresolved,
                    ..
                })
            )
        })
        .count();
    if unresolved_body_modes > 0 {
        report.losses.push(SldprtLossCode::FeatureBodyRetentionUnresolved.note(format!(
            "{unresolved_body_modes} body delete/keep feature(s) retain selected native body identities without a decoded retention mode."
        )));
    }
    Ok(())
}

pub(crate) fn configuration_source_needs_update(
    ir: &CadIr,
    configuration: &cadmpeg_ir::features::parameters::DesignConfiguration,
) -> bool {
    let slot = configuration
        .properties
        .get("id")
        .and_then(|value| value.parse::<u32>().ok())
        .or(configuration.source_index)
        .unwrap_or(configuration.ordinal);
    ir.source
        .as_ref()
        .and_then(|source| {
            source
                .attributes
                .get(format!("sw_configuration_{slot}_needs_update").as_str())
        })
        .is_some_and(|value| value.eq_ignore_ascii_case("yes"))
}

/// The first name record at each offset of a lane.
fn names_by_offset(
    names: &[crate::records::FeatureInputName],
) -> HashMap<u64, &crate::records::FeatureInputName> {
    let mut by_offset = HashMap::new();
    for name in names {
        by_offset.entry(name.offset).or_insert(name);
    }
    by_offset
}

/// History features without an input class by source id, in history order.
fn unclassed_features_by_source<'a>(
    features: impl IntoIterator<Item = &'a crate::records::Feature>,
) -> HashMap<u32, Vec<&'a crate::records::Feature>> {
    let mut by_source = HashMap::<_, Vec<_>>::new();
    for feature in features {
        if feature.input_class.is_some() {
            continue;
        }
        if let Some(source) = feature.source_value() {
            by_source.entry(source).or_default().push(feature);
        }
    }
    by_source
}

fn unbound_feature_input_operation_objects(native: &crate::native::SldprtNative) -> usize {
    use crate::classification::{classify, native_object_class};
    use crate::records::FeatureInputClassRole;

    let features = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features);
    let unclassed_by_source = unclassed_features_by_source(features.clone());
    let source_counts = count_keys(
        features
            .clone()
            .filter_map(super::records::Feature::source_value),
    );
    let binding_counts = count_keys(
        features
            .clone()
            .filter_map(|feature| feature.source_value().zip(feature.input_class.as_deref())),
    );
    let named_binding_counts = count_keys(native.feature_input_lanes.iter().flat_map(|lane| {
        let names = FeatureObjectNames::new(&lane.names);
        features.clone().filter_map(move |feature| {
            feature
                .input_class
                .as_deref()
                .zip(names.of(feature))
                .map(|(class, name)| (lane.id.as_str(), name.id.as_str(), class))
        })
    }));
    native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| {
            let names = names_by_offset(&lane.names);
            lane.classes
                .iter()
                .filter(|class| class.role() == FeatureInputClassRole::Feature)
                .filter_map(move |class| {
                    let name_offset = class.offset + 6 + u64_from_index(class.name.len());
                    names.get(&name_offset).map(|&name| (lane, class, name))
                })
        })
        .filter(|(lane, class, name)| {
            let source_bound = name.object_id.and_then(ObjectId::value).is_some_and(|id| {
                source_counts.get(&id).copied() == Some(1)
                    && (binding_counts.get(&(id, class.name.as_str())).copied() == Some(1)
                        || native_object_class(&class.name)
                            .feature()
                            .is_some_and(|expected| {
                                unclassed_by_source.get(&id).is_some_and(|features| {
                                    features
                                        .iter()
                                        .any(|feature| classify(feature) == Some(expected))
                                })
                            }))
            });
            let name_bound = named_binding_counts
                .get(&(lane.id.as_str(), name.id.as_str(), class.name.as_str()))
                .copied()
                == Some(1);
            !(source_bound || name_bound)
        })
        .count()
}

fn unprojected_sketch_relation_records(ir: &CadIr, native: &crate::native::SldprtNative) -> usize {
    use crate::resolved_features::relation_table;
    let constraint_ids = ir
        .model
        .sketch_constraints
        .iter()
        .map(|constraint| constraint.id.as_str())
        .collect::<HashSet<_>>();
    let sketch_feature_refs = ir
        .model
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.evaluation.definition(),
                cadmpeg_ir::features::FeatureDefinition::Operation(
                    cadmpeg_ir::features::FeatureOperation::Sketch { .. }
                        | cadmpeg_ir::features::FeatureOperation::SpatialSketch { .. }
                )
            )
        })
        .filter_map(|feature| feature.native_ref.as_deref())
        .collect::<HashSet<_>>();
    let projected = ir
        .model
        .sketch_constraints
        .iter()
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .chain(
            ir.model
                .sketch_entities
                .iter()
                .filter_map(|entity| entity.native_ref.as_deref()),
        )
        .chain(
            ir.model
                .spatial_sketch_entities
                .iter()
                .filter_map(|entity| entity.native_ref.as_deref()),
        )
        .chain(
            ir.model
                .spatial_sketch_constraints
                .iter()
                .filter_map(|constraint| constraint.native_ref.as_deref()),
        )
        .collect::<HashSet<_>>();
    let owned_instances = crate::resolved_features::relation_geometry::owned_relation_parameters(
        &ir.model.features,
        &ir.model.parameters,
        &native.feature_input_lanes,
    );

    let mut total = 0;
    for lane in &native.feature_input_lanes {
        let markers_by_id = lane
            .sketch_entities
            .iter()
            .map(|marker| (marker.id(), marker))
            .collect::<HashMap<_, _>>();
        let curve_markers = crate::resolved_features::sketch_lists::curve_record_markers(lane);
        let instances = lane
            .relation_instances
            .iter()
            .filter(|relation| {
                sketch_feature_refs.contains(relation.feature_ref.as_str())
                    && owned_instances.contains_key(&relation.id)
                    && !projected.contains(relation.id.as_str())
            })
            .count();
        let bindings = lane
            .relation_bindings
            .iter()
            .filter(|binding| {
                binding
                    .feature_ref
                    .as_deref()
                    .is_some_and(|feature_ref| sketch_feature_refs.contains(feature_ref))
                    && !lane.relation_instances.iter().any(|relation| {
                        relation.class_ref == binding.class_ref
                            && relation.scalar_refs().contains(&binding.scalar_ref)
                    })
            })
            .count();
        let mut markers = 0;
        for marker in &lane.sketch_entities {
            if marker
                .feature_ref
                .as_deref()
                .is_some_and(|feature_ref| sketch_feature_refs.contains(feature_ref))
                && !curve_markers.contains(marker.id())
                && crate::resolved_features::typed_relations::marker_owns_constraint(
                    marker,
                    &markers_by_id,
                )
                && !projected.contains(marker.id())
            {
                markers += 1;
            }
        }
        let lane_key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, key)| key);
        let table_rows = relation_table::lane_tables(&lane.native_payload)
            .iter()
            .flat_map(|sketch| &sketch.rows)
            .map(|row| relation_table::row_id(lane_key, row.offset))
            .filter(|id| !constraint_ids.contains(id.as_str()))
            .count();
        total += instances + bindings + markers + table_rows;
    }
    total
}

fn multiply_projected_sketch_relation_records(
    ir: &CadIr,
    native: &crate::native::SldprtNative,
) -> usize {
    let mut native_relation_ids = HashSet::new();
    for lane in &native.feature_input_lanes {
        let markers_by_id = lane
            .sketch_entities
            .iter()
            .map(|marker| (marker.id(), marker))
            .collect::<HashMap<_, _>>();
        for relation in &lane.relation_instances {
            native_relation_ids.insert(relation.id.as_str());
        }
        let curve_markers = crate::resolved_features::sketch_lists::curve_record_markers(lane);
        for marker in &lane.sketch_entities {
            if !curve_markers.contains(marker.id())
                && crate::resolved_features::typed_relations::marker_owns_constraint(
                    marker,
                    &markers_by_id,
                )
            {
                native_relation_ids.insert(marker.id());
            }
        }
    }
    let projection_counts = count_keys(
        ir.model
            .sketch_constraints
            .iter()
            .filter_map(|constraint| constraint.native_ref.as_deref())
            .chain(
                ir.model
                    .sketch_entities
                    .iter()
                    .filter_map(|entity| entity.native_ref.as_deref()),
            )
            .chain(
                ir.model
                    .spatial_sketch_entities
                    .iter()
                    .filter_map(|entity| entity.native_ref.as_deref()),
            )
            .chain(
                ir.model
                    .spatial_sketch_constraints
                    .iter()
                    .filter_map(|constraint| constraint.native_ref.as_deref()),
            )
            .filter(|native_ref| native_relation_ids.contains(native_ref)),
    );
    projection_counts
        .values()
        .filter(|count| **count > 1)
        .count()
}

fn conflicting_display_reference(
    stream: &str,
    table_index: usize,
    candidates: &BTreeSet<FeatureSourceId>,
) -> String {
    let candidates = candidates
        .iter()
        .map(|source| source.value().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!("{stream}::DisplayFace[{table_index}] ({candidates})")
}

fn appearance_assignment_loss_message(
    assigned: &BTreeSet<FeatureSourceId>,
    matched: &BTreeSet<FeatureSourceId>,
    conflicts: &[String],
) -> Option<String> {
    const PREFIX: &str = "VisualStates feature appearance assignment unresolved: ";
    const MISSING_PREFIX: &str = "feature source ID(s) ";
    const MISSING_SUFFIX: &str = " have no agreeing DisplayFace persistent reference";
    const CONFLICT_PREFIX: &str = "conflicting references rejected for ";

    let has_unmatched = assigned.difference(matched).next().is_some();
    if !has_unmatched && conflicts.is_empty() {
        return None;
    }
    let mut message = PREFIX.to_owned();
    if has_unmatched {
        message.push_str(MISSING_PREFIX);
        let missing = assigned
            .difference(matched)
            .map(|source| source.value().to_string())
            .collect::<Vec<_>>();
        message.push_str(&missing.join(", "));
        message.push_str(MISSING_SUFFIX);
    }
    if !conflicts.is_empty() {
        if has_unmatched {
            message.push_str("; ");
        }
        message.push_str(CONFLICT_PREFIX);
        message.push_str(&conflicts.join("; "));
    }
    message.push('.');
    Some(message)
}

/// Collect the available Parasolid body streams, excluding auxiliary sites.
fn active_body_streams<'a>(scan: &'a ContainerScan<'_>) -> Vec<ActiveParasolidSite<'a>> {
    let mut streams = Vec::new();
    for section in scan.sections() {
        let name = section.name().unwrap_or("");
        if contains_ascii_case_insensitive(name, "ghost")
            || contains_ascii_case_insensitive(name, "resolvedfeatures")
            || container::is_stock_bodies_section(name)
            || crate::container::is_embedded_document(name)
            || crate::container::virtual_component_key(name).is_some()
        {
            continue;
        }
        for stream in section.ps_streams() {
            if !crate::parasolid::is_body_stream(&stream.header) {
                continue;
            }
            streams.push(ActiveParasolidSite {
                section,
                payload: &stream.payload,
                offset: stream.offset,
                header: &stream.header,
            });
        }
    }
    order_partition_streams(&mut streams);
    streams
}

pub(crate) fn order_partition_streams(streams: &mut [ActiveParasolidSite<'_>]) {
    streams.sort_by(|left, right| {
        let key = |stream: &ActiveParasolidSite<'_>| {
            (
                !contains_ascii_case_insensitive(stream.source_stream().as_str(), "partition"),
                !contains_ascii_case_insensitive(&stream.header.description, "partition"),
            )
        };
        key(left).cmp(&key(right))
    });
}

/// Test whether a section holds the bodies of imported features (spec §3.3).
fn is_local_bodies_section(name: &str) -> bool {
    let name = name.replace('\\', "/");
    let mut parts = name.rsplit('/');
    parts
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("LocalBodies"))
        && parts
            .next()
            .is_some_and(|folder| contains_ascii_case_insensitive(folder, "FeatureBodies"))
}

/// The plain streams that hold the imported-feature bodies of
/// `configuration`, each with its own site key (spec §3.3).
fn local_body_streams<'a>(
    scan: &'a ContainerScan<'_>,
    configuration: usize,
) -> Vec<(String, ActiveParasolidSite<'a>)> {
    let mut streams = all_local_body_streams(scan);
    streams.retain(|(_, stream)| {
        configuration_index(stream.section.name().unwrap_or("")) == Some(configuration)
    });
    streams
}

/// The plain streams that hold imported-feature bodies in every
/// configuration, each with its own site key (spec §3.3).
fn all_local_body_streams<'a>(
    scan: &'a ContainerScan<'_>,
) -> Vec<(String, ActiveParasolidSite<'a>)> {
    let mut streams = Vec::new();
    for section in scan.sections() {
        if !is_local_bodies_section(section.name().unwrap_or("")) {
            continue;
        }
        for stream in section.ps_streams() {
            if crate::parasolid::is_body_stream(&stream.header) {
                continue;
            }
            streams.push((
                format!("{}+{}", section.site_key(), stream.offset),
                ActiveParasolidSite {
                    section,
                    payload: &stream.payload,
                    offset: stream.offset,
                    header: &stream.header,
                },
            ));
        }
    }
    streams
}

/// Add the imported-feature bodies of `configuration` to an empty
/// partition/deltas model (spec §3.3). Each stream is its own site. Without
/// a configuration, no bodies are added.
fn merge_local_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    configuration: Option<usize>,
    decoded: &mut Brep,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let Some(configuration) = configuration else {
        return Ok(());
    };
    let streams = local_body_streams(scan, configuration);
    if streams.is_empty() {
        return Ok(());
    }
    ctx.charge_entities(
        u64_from_index(streams.len()),
        "admit SLDPRT imported body streams",
    )?;
    for (site, stream) in &streams {
        match ctx.run_part(|| {
            decode_bodies(
                ctx,
                &[(stream.payload, stream.header)],
                stream.source_stream(),
            )
        })? {
            Ok(mut bodies) => {
                bodies.qualify_ids(site)?;
                bind_opaque_geometry(&mut bodies, &stream.section.native_id());
                merge_brep(decoded, bodies)?;
            }
            Err(error) => {
                let part = Part::at(
                    "sldprt",
                    IMPORTED_BODY_PART,
                    u64_from_index(stream.offset),
                    stream.payload,
                    [ArenaClass::Model],
                )
                .named(stream.header.description.as_str())
                .in_stream(stream.source_stream().clone())
                .digest_only();
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                let error = CodecError::malformed(format_args!(
                    "an imported body stream does not decode: {error}"
                ));
                given_up.push(ctx.give_up_part(part, cause, error)?);
            }
        }
    }
    Ok(())
}

/// The part an imported-feature body stream is: one stream of a
/// `Config-N-FeatureBodies` section, decoded alone.
const IMPORTED_BODY_PART: &str = "imported-body-stream";

/// One loss for each configuration whose partition holds no body, or that
/// has no partition, and whose `Config-N-FeatureBodies` streams the decode
/// does not take. Only the selected partition's empty model takes its
/// configuration's imported bodies (spec §3.3); what those streams state for
/// any other configuration is open (DI-84). The loss is a warning for a
/// configuration that is not active, and an error for the active one, whose
/// bodies the model would then lack.
fn untaken_local_bodies_losses(
    scan: &ContainerScan<'_>,
    taken: Option<usize>,
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
    given_up_partitions: &BTreeSet<usize>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let partitioned = configuration_bodies
        .iter()
        .map(|(index, _)| *index)
        .collect::<BTreeSet<_>>();
    let held = configuration_bodies
        .iter()
        .filter(|(_, bodies)| !bodies.is_empty())
        .map(|(index, _)| *index)
        .collect::<BTreeSet<_>>();
    let active = container::active_configuration_index(scan);
    let mut streams = BTreeMap::<usize, usize>::new();
    for (_, stream) in all_local_body_streams(scan) {
        if let Some(index) = configuration_index(stream.section.name().unwrap_or("")) {
            *streams.entry(index).or_default() += 1;
        }
    }
    streams
        .into_iter()
        .filter(|(index, _)| Some(*index) != taken && !held.contains(index))
        .map(|(index, count)| {
            let code = if Some(index) == active {
                SldprtLossCode::GeometryImportedBodiesNotTransferred
            } else {
                SldprtLossCode::ConfigStateImportedBodiesNotTransferred
            };
            let partition = if given_up_partitions.contains(&index) {
                "its partition is given up"
            } else if partitioned.contains(&index) {
                "its partition holds no body"
            } else {
                "the file stores no partition of it"
            };
            code.note(format!(
                "configuration index {index}: {partition}, and the {count} imported body \
                 stream(s) of its Config-{index}-FeatureBodies are not decoded."
            ))
        })
        .collect()
}

/// A site states content when it holds a face, a surface, a point, or a body
/// whose faces were lost.
fn states_content(decoded: &Brep) -> bool {
    !decoded.faces.is_empty()
        || !decoded.surfaces.is_empty()
        || !decoded.points.is_empty()
        || !decoded.bodies.is_empty()
}

/// Gives up the Parasolid site `part` whose entity records frame and state
/// no content. A site that holds no entity record gives up nothing.
fn give_up_unbuilt_site(
    ctx: &DecodeContext<'_>,
    part: Part<'_>,
    decoded: &Brep,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    let records = decoded.stats.source_entity_records;
    if records > 0 {
        given_up.push(ctx.give_up_part(
            part,
            Cause::Undecoded,
            CodecError::malformed(format_args!(
                "{records} Parasolid entity record(s) frame and state no content"
            )),
        )?);
    }
    Ok(())
}

/// Decode the available Parasolid body streams into one B-rep. Returns
/// `Ok(None)` when the streams frame but yield neither geometry nor a valid
/// empty partition/deltas model, so the caller falls back to metadata. A
/// framed stream that fails semantic decoding returns its error to the caller;
/// it must not be mistaken for a metadata-only document.
fn try_decode_brep(
    ctx: &DecodeContext<'_>,
    scan: &ScannedPart<'_, '_>,
    streams: &[ActiveParasolidSite<'_>],
    placed_virtual: &BTreeSet<String>,
    classification: &crate::dialect::LayerClassification,
    fallback_losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<(DecodedBrep, DecodeBody)>, CodecError> {
    let mut sites: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, stream) in streams.iter().enumerate() {
        sites.entry(stream.site_key()).or_default().push(index);
    }
    let active_site = container::select_active_parasolid_site(scan).map(|site| site.site_key());
    let mut decoded_sites = Vec::new();
    for (site, indices) in &sites {
        let first = indices[0];
        let decode = || {
            if let ScannedPart::Retained(source) = scan {
                if active_site.as_ref() == Some(site) {
                    let group = indices
                        .iter()
                        .map(|&index| streams[index])
                        .collect::<Vec<_>>();
                    return source.partition(ctx, &group).map(|graph| (*graph).clone());
                }
            }
            let bodies = indices
                .iter()
                .map(|index| (streams[*index].payload, streams[*index].header))
                .collect::<Vec<_>>();
            decode_bodies(ctx, &bodies, streams[first].source_stream())
        };
        match ctx.run_part(decode)? {
            Ok(decoded) => decoded_sites.push((site.clone(), first, decoded)),
            Err(error) => {
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                given_up.push(ctx.give_up_part(site_part(streams, indices), cause, error)?);
            }
        }
    }
    let given_up_partitions = partitions_given_up(given_up);
    if decoded_sites.is_empty() {
        let mut decoded = Brep::default();
        merge_virtual_component_bodies(ctx, scan, placed_virtual, &mut decoded, given_up)?;
        if decoded.bodies.is_empty() {
            fallback_losses.extend(decoded.take_losses()?);
            return Ok(None);
        }
        let report = build_geometry_report(
            ctx,
            scan,
            &mut decoded,
            classification,
            container::notes(scan),
        )?;
        return Ok(Some((
            DecodedBrep {
                metadata_header: None,
                brep: decoded,
                configuration_bodies: Vec::new(),
                given_up_partitions,
            },
            report,
        )));
    }
    let resolved_active_site = active_site
        .as_ref()
        .and_then(|active| decoded_sites.iter().position(|(site, _, _)| site == active));
    // Without a resolved active site, this is only a deterministic merge
    // accumulator. All site identities are qualified below.
    let selected_site = resolved_active_site.unwrap_or(0);
    let selected_is_empty_model = decoded_sites[selected_site].2.stats.source_entity_records == 0
        && sites[&decoded_sites[selected_site].0].iter().any(|index| {
            contains_ascii_case_insensitive(&streams[*index].header.description, "partition")
        })
        && sites[&decoded_sites[selected_site].0].iter().any(|index| {
            contains_ascii_case_insensitive(&streams[*index].header.description, "deltas")
        });
    let selected_has_geometry = states_content(&decoded_sites[selected_site].2);
    let any_site_has_geometry = decoded_sites
        .iter()
        .any(|(_, _, decoded)| states_content(decoded));
    // Imported bodies stand in for an empty partition/deltas model (spec §3.3).
    let takes_local_bodies =
        selected_is_empty_model && (resolved_active_site.is_some() || !any_site_has_geometry);
    if resolved_active_site.is_some() {
        if !selected_is_empty_model && !selected_has_geometry {
            let (site, _, decoded) = &mut decoded_sites[selected_site];
            fallback_losses.extend(decoded.take_losses()?);
            append_topology_record_losses(&decoded.stats, fallback_losses);
            give_up_unbuilt_site(
                ctx,
                site_part(streams, &sites[site.as_str()]),
                decoded,
                given_up,
            )?;
            return Ok(None);
        }
    } else {
        let any_empty_model = decoded_sites.iter().any(|(site, _, decoded)| {
            decoded.stats.source_entity_records == 0
                && sites[site].iter().any(|index| {
                    contains_ascii_case_insensitive(
                        &streams[*index].header.description,
                        "partition",
                    )
                })
                && sites[site].iter().any(|index| {
                    contains_ascii_case_insensitive(&streams[*index].header.description, "deltas")
                })
        });
        if !any_site_has_geometry && !any_empty_model {
            for (site, _, decoded) in &mut decoded_sites {
                decoded.qualify_ids(site)?;
                fallback_losses.extend(decoded.take_losses()?);
                append_topology_record_losses(&decoded.stats, fallback_losses);
                give_up_unbuilt_site(
                    ctx,
                    site_part(streams, &sites[site.as_str()]),
                    decoded,
                    given_up,
                )?;
            }
            return Ok(None);
        }
    }
    let active_stream = resolved_active_site.map(|site| decoded_sites[site].1);
    let metadata_header = active_stream
        .map(|index| streams[index].header)
        .or_else(|| {
            let first = decoded_sites.first()?.1;
            let first_header = streams[first].header;
            decoded_sites
                .iter()
                .all(|(_, representative, _)| {
                    let header = streams[*representative].header;
                    header.schema == first_header.schema
                        && header.description == first_header.description
                })
                .then_some(first_header)
        })
        .map(|header| {
            let description = header.description.clone();
            let schema = header.schema.value().to_owned();
            let schema = cadmpeg_parasolid::OwnedSchemaToken::try_from(schema)
                .map_err(|_| CodecError::Malformed("invalid admitted Parasolid schema".into()))?;
            Ok::<_, CodecError>(StreamHeader {
                description,
                schema,
                body_offset: header.body_offset,
            })
        })
        .transpose()?;
    let (selected_site_key, selected, mut decoded) = decoded_sites.swap_remove(selected_site);
    if active_stream.is_none() {
        decoded.qualify_ids(&selected_site_key)?;
    }
    bind_opaque_geometry(&mut decoded, &streams[selected].section.native_id());
    let taken = takes_local_bodies
        .then(|| {
            configuration_index(streams[selected].source_stream().as_str())
                .or_else(|| container::active_configuration_index(scan))
        })
        .flatten();
    if takes_local_bodies {
        merge_local_bodies(ctx, scan, taken, &mut decoded, given_up)?;
    }
    let mut configuration_bodies = Vec::new();
    if let Some(index) = configuration_index(streams[selected].source_stream().as_str()) {
        configuration_bodies.push((index, copy_body_ids(&decoded.bodies)));
    }
    for (site, first, mut alternate) in decoded_sites {
        alternate.qualify_ids(&site)?;
        bind_opaque_geometry(&mut alternate, &streams[first].section.native_id());
        if let Some(index) = configuration_index(streams[first].source_stream().as_str()) {
            configuration_bodies.push((index, copy_body_ids(&alternate.bodies)));
        }
        // Keep only the selected source's bridge sequence namespace. Alternate
        // configuration sites are qualified into the model but do not own the
        // active SWIFT CadIdentifier lane.
        merge_brep(&mut decoded, alternate)?;
    }
    decoded.losses.extend(untaken_local_bodies_losses(
        scan,
        taken,
        &configuration_bodies,
        &given_up_partitions,
    ));
    merge_virtual_component_bodies(ctx, scan, placed_virtual, &mut decoded, given_up)?;
    let report = build_geometry_report(
        ctx,
        scan,
        &mut decoded,
        classification,
        container::notes(scan),
    )?;
    Ok(Some((
        DecodedBrep {
            metadata_header,
            brep: decoded,
            configuration_bodies,
            given_up_partitions,
        },
        report,
    )))
}

/// The part a Parasolid site is: its streams decoded together.
const PARASOLID_SITE_PART: &str = "parasolid-site";

/// The configuration index of `section` where it holds a configuration's
/// Parasolid partition.
fn partition_configuration(section: &str) -> Option<usize> {
    container::is_partition_section(section)
        .then(|| container::configuration_index(section))
        .flatten()
}

/// The configurations whose partition section is a given-up part: a stream,
/// a block, the Parasolid streams of an owner, or a Parasolid site.
/// Whether `parts` gives up a Parasolid site.
fn parasolid_site_given_up(parts: &[GivenUpPart]) -> bool {
    parts.iter().any(|part| part.kind() == PARASOLID_SITE_PART)
}

fn partitions_given_up(parts: &[GivenUpPart]) -> BTreeSet<usize> {
    parts
        .iter()
        .filter_map(|part| match part.kind() {
            container::PARASOLID_STREAMS_PART
            | container::COMPOUND_STREAM_PART
            | container::NATIVE_BLOCK_PART
            | container::WRAPPED_MEMBER_PART => part.name(),
            PARASOLID_SITE_PART => part.stream().map(cadmpeg_ir::StreamName::as_str),
            _ => None,
        })
        .filter_map(partition_configuration)
        .collect()
}

/// The native ids of the configurations whose partition was given up: by
/// their manifest index where the scan read manifest rows, else by their
/// source index.
fn configurations_given_up(
    ir: &CadIr,
    scan: &ContainerScan<'_>,
    partitions: &BTreeSet<usize>,
) -> BTreeSet<String> {
    if partitions.is_empty() {
        return BTreeSet::new();
    }
    let manifest = container::has_manifest_configuration_rows(scan);
    ir.model
        .configurations
        .iter()
        .filter(|configuration| {
            let index = if manifest {
                configuration.name.as_deref().and_then(|name| {
                    match container::manifest_configuration_index(scan, name) {
                        container::ManifestConfigurationIndex::Resolved(index) => Some(index),
                        container::ManifestConfigurationIndex::Absent
                        | container::ManifestConfigurationIndex::Unresolved => None,
                    }
                })
            } else {
                configuration
                    .source_index
                    .and_then(|index| usize::try_from(index).ok())
            };
            index.is_some_and(|index| partitions.contains(&index))
        })
        .filter_map(|configuration| configuration.native_ref.clone())
        .collect()
}

/// The note of a document whose active partition is not chosen because
/// sections that choice needs were given up; `document` names a nested
/// document.
fn active_partition_unread(
    scan: &ContainerScan<'_>,
    document: Option<&str>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if container::active_configuration_index(scan).is_some() {
        return None;
    }
    let unread = container::unread_active_partition_sections(scan);
    if unread.is_empty() {
        return None;
    }
    let of = document
        .map(|document| format!(" of {document}"))
        .unwrap_or_default();
    Some(SldprtLossCode::ConfigActivePartitionUnread.note(format!(
        "no active Parasolid partition{of} is chosen: no read record names the active \
         configuration, and the given-up section(s) {} store a configuration's partition or \
         the configuration manifest.",
        unread.join(", ")
    )))
}

/// The Parasolid site whose body streams are `indices` of `streams`, as a
/// part to give up. The part is the site's first stream; the site's other
/// streams decode with it and are given up with it.
fn site_part<'a>(streams: &[ActiveParasolidSite<'a>], indices: &[usize]) -> Part<'a> {
    let first = &streams[indices[0]];
    let mut part = Part::at(
        "sldprt",
        PARASOLID_SITE_PART,
        u64_from_index(first.offset),
        first.payload,
        [ArenaClass::Model],
    )
    .named(first.header.description.as_str())
    .in_stream(first.source_stream().clone())
    .digest_only();
    let others = indices[1..]
        .iter()
        .map(|index| {
            let stream = &streams[*index];
            format!(
                "{:?} at {} in {}",
                stream.header.description,
                stream.offset,
                stream.source_stream().as_str()
            )
        })
        .collect::<Vec<_>>();
    if !others.is_empty() {
        part = part.costing(format!(
            "the site's other Parasolid streams are given up with it: {}",
            others.join(", ")
        ));
    }
    part
}

/// Add the bodies of each placed virtual component document (spec §11.5).
/// Each document is scanned as a container of its own; the bodies of its
/// active partition site are qualified by the site key of its section. A
/// part the scan gives up is given up in `given_up`, restated in the
/// section's stream. A document that does not decode adds no body, and the
/// assembly reports it as a virtual component without a decoded body.
fn merge_virtual_component_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    placed_virtual: &BTreeSet<String>,
    decoded: &mut Brep,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    for section in scan.sections() {
        let Some(name) = section.name() else {
            continue;
        };
        if container::virtual_component_key(name).is_none()
            || !placed_virtual.contains(&section.site_key())
        {
            continue;
        }
        let _depth = ctx.enter_nested("decode SolidWorks virtual component document")?;
        let nested = match container::scan(ctx, View::over_retained(section.payload())) {
            Ok(nested) => nested,
            Err(limit @ CodecError::ResourceLimit(_)) => return Err(limit),
            Err(_) => continue,
        };
        for part in &nested.given_up {
            given_up.push(part.clone().nested_in(ctx, section.source_stream())?);
        }
        let unread = active_partition_unread(&nested, Some(section.source_stream().as_str()));
        let streams = active_body_streams(&nested);
        let site = container::select_active_parasolid_site(&nested)
            .map(|site| site.site_key())
            .or_else(|| {
                if unread.is_some() {
                    return None;
                }
                let first = streams.first()?.site_key();
                streams
                    .iter()
                    .all(|stream| stream.site_key() == first)
                    .then_some(first)
            });
        decoded.losses.extend(unread);
        let Some(site) = site else {
            continue;
        };
        let bodies = streams
            .iter()
            .filter(|stream| stream.site_key() == site)
            .map(|stream| (stream.payload, stream.header))
            .collect::<Vec<_>>();
        match decode_bodies(ctx, &bodies, section.source_stream()) {
            Ok(mut brep) => {
                brep.qualify_ids(&section.site_key())?;
                bind_opaque_geometry(&mut brep, &section.native_id());
                merge_brep(decoded, brep)?;
            }
            Err(limit @ CodecError::ResourceLimit(_)) => return Err(limit),
            Err(_) => {}
        }
    }
    Ok(())
}

fn copy_body_ids(bodies: &[cadmpeg_ir::topology::Body]) -> Vec<cadmpeg_ir::ids::BodyId> {
    bodies.iter().map(|body| body.id.clone()).collect()
}

fn bind_opaque_geometry(brep: &mut Brep, source: &UnknownId) {
    for surface in &mut brep.surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record }) =
            &mut surface.geometry
        {
            if record.is_none() {
                *record = Some(source.clone());
            }
        }
    }
    for curve in &mut brep.curves {
        if let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
            record,
        }) = &mut curve.geometry
        {
            if record.is_none() {
                *record = Some(source.clone());
            }
        }
    }
}

/// Copy source bytes that the decoded output keeps.
fn retained_copy(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    operation: &'static str,
) -> Result<Vec<u8>, CodecError> {
    ctx.retain_bytes(u64_from_index(bytes.len()), operation)?;
    Ok(bytes.to_vec())
}

fn merge_brep(target: &mut Brep, mut source: Brep) -> Result<(), CodecError> {
    // Sequence links are source-local and belong only to the selected SWIFT
    // source. Alternate configuration sequences must not enter its namespace.
    target
        .annotations
        .append(source.annotations)
        .map_err(CodecError::from)?;
    target.bodies.append(&mut source.bodies);
    target.regions.append(&mut source.regions);
    target.shells.append(&mut source.shells);
    target.faces.append(&mut source.faces);
    target.loops.append(&mut source.loops);
    target.coedges.append(&mut source.coedges);
    target.edges.append(&mut source.edges);
    target.vertices.append(&mut source.vertices);
    target.points.append(&mut source.points);
    target.surfaces.append(&mut source.surfaces);
    target
        .procedural_surfaces
        .append(&mut source.procedural_surfaces);
    target.curves.append(&mut source.curves);
    target
        .procedural_curves
        .append(&mut source.procedural_curves);
    target.pcurves.append(&mut source.pcurves);
    target.unknowns.append(&mut source.unknowns);
    target.face_colors.append(&mut source.face_colors);
    target.face_atoms.append(&mut source.face_atoms);
    target
        .native_face_identities
        .append(&mut source.native_face_identities);
    target.face_keys.append(&mut source.face_keys);
    target
        .native_body_identities
        .append(&mut source.native_body_identities);
    target
        .body_linear_precisions
        .append(&mut source.body_linear_precisions);
    target.body_modifiers.append(&mut source.body_modifiers);
    target.losses.append(&mut source.losses);
    target.dropped.append(&mut source.dropped);
    target.stats.unknown_surface_faces += source.stats.unknown_surface_faces;
    target.stats.unknown_procedural_supports += source.stats.unknown_procedural_supports;
    target.stats.unknown_curve_edges += source.stats.unknown_curve_edges;
    target.stats.tolerant_edges_without_curve += source.stats.tolerant_edges_without_curve;
    target.stats.ambiguous_pcurve_parameters += source.stats.ambiguous_pcurve_parameters;
    target.stats.marker_conflict_edges += source.stats.marker_conflict_edges;
    target.stats.off_surface_nurbs_pcurves += source.stats.off_surface_nurbs_pcurves;
    target
        .stats
        .surface_solver_capped
        .append(&mut source.stats.surface_solver_capped);
    target.stats.source_entity_records += source.stats.source_entity_records;
    target.stats.unresolved_face_colors += source.stats.unresolved_face_colors;
    target.stats.unresolved_topology_points += source.stats.unresolved_topology_points;
    target.stats.unresolved_topology_loops += source.stats.unresolved_topology_loops;
    target.stats.unresolved_topology_fins += source.stats.unresolved_topology_fins;
    target.stats.unresolved_topology_vertices += source.stats.unresolved_topology_vertices;
    target.stats.withheld_fin_partners += source.stats.withheld_fin_partners;
    target.stats.unclaimed_faces += source.stats.unclaimed_faces;
    target.stats.synthetic_body_grouping |= source.stats.synthetic_body_grouping;
    let (into, from) = (&mut target.stats.derived_kind, source.stats.derived_kind);
    into.agreed |= from.agreed;
    into.disagree |= from.disagree;
    into.absent |= from.absent;
    Ok(())
}

#[derive(Clone, Copy)]
enum ScopedAppearanceOrigin {
    DisplayList,
    VisualState,
}

fn ensure_display_appearance(
    ir: &mut CadIr,
    definition: &crate::appearance::AppearanceDefinition,
    section_ordinal: usize,
    annotations: &mut Annotations,
    origin: ScopedAppearanceOrigin,
) -> Result<AppearanceId, CodecError> {
    if let Some(existing) = ir.model.appearances.iter().find(|appearance| {
        appearance.name.as_deref() == Some(definition.name.as_str())
            && appearance.base_color == Some(definition.color)
    }) {
        return Ok(existing.id.clone());
    }
    let (namespace, kind, schema) = match origin {
        ScopedAppearanceOrigin::DisplayList => (
            cadmpeg_ir::identity_namespace!("sldprt", "appearance", "displaylist"),
            "displaylist_visual_properties",
            "moVisualProperties_c",
        ),
        ScopedAppearanceOrigin::VisualState => (
            cadmpeg_ir::identity_namespace!("sldprt", "appearance", "visualstate"),
            "visual_states_scoped_appearance",
            "SolidWorks.VisualStates",
        ),
    };
    let id = AppearanceId::compose(
        &namespace,
        cadmpeg_ir::ids::IdentityKey::from(section_ordinal).colon(definition.record_offset),
    );
    crate::annotations::note(
        annotations,
        &id,
        &definition.source_name,
        u64_from_index(definition.record_offset),
        kind,
        Exactness::ByteExact,
    )?;
    ir.model.appearances.push(Appearance {
        id: id.clone(),
        name: Some(definition.name.clone()),
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: Some(schema.into()),
        category: None,
        base_color: Some(definition.color),
        properties: BTreeMap::new(),
        textures: Vec::new(),
        native_ref: None,
    });
    Ok(id)
}

struct DisplayPush {
    persistent_face_bindings: Vec<crate::tessellation::PersistentFaceBinding>,
    face_key_bindings: Vec<crate::tessellation::FaceKeyBinding>,
    matched_feature_sources: BTreeSet<FeatureSourceId>,
    conflicting_display_references: Vec<String>,
    unresolved: Vec<crate::appearance::UnresolvedAppearanceBinding>,
    feature_appearance_sources: BTreeSet<FeatureSourceId>,
    mesh_count: usize,
    withheld_reused_tags: Vec<usize>,
}

type CollectedDisplaySections<'s> = Vec<(
    crate::container::Section<'s>,
    Vec<crate::tessellation::DisplayFace>,
)>;

fn collect_display_sections<'s>(
    ctx: &DecodeContext<'_>,
    scan: &'s ContainerScan<'s>,
) -> Result<(CollectedDisplaySections<'s>, crate::tessellation::Summary), CodecError> {
    let mut display_sections = Vec::new();
    let mut display_summary = crate::tessellation::Summary::default();
    for section in scan.sections() {
        let faces = crate::tessellation::section_display_faces(ctx, section)?;
        let summary = crate::tessellation::summary_for_faces(section.payload(), &faces);
        display_summary.vertices += summary.vertices;
        display_summary.triangles += summary.triangles;
        for (total, count) in display_summary
            .extended_forms
            .iter_mut()
            .zip(summary.extended_forms)
        {
            *total += count;
        }
        display_summary.opaque_extended_tables += summary.opaque_extended_tables;
        display_sections.push((section, faces));
    }
    Ok((display_sections, display_summary))
}

fn display_binding_channels(
    definition: &crate::appearance::AppearanceDefinition,
) -> BTreeMap<cadmpeg_core::text::NonBlankString, String> {
    let mut channels = BTreeMap::new();
    if let Some(key) = cadmpeg_core::text::NonBlankString::new("packed_color_hex".to_owned()) {
        channels.insert(key, definition.packed_hex.clone());
    }
    channels
}

fn retain_unresolved_appearance(
    ir: &mut CadIr,
    unresolved: &crate::appearance::UnresolvedAppearanceBinding,
) {
    let Some(hex) = unresolved.packed_hex.as_deref() else {
        return;
    };
    let Ok(packed) = u32::from_str_radix(hex, 16) else {
        return;
    };
    let [red, green, blue, _] = packed.to_le_bytes();
    let color = cadmpeg_ir::topology::Color::from_rgba8(red, green, blue, 255);
    let appearance_id = cadmpeg_ir::ids::AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "unresolved"),
        cadmpeg_ir::ids::IdentityKey::from(u64_from_index(unresolved.appearance_index))
            .colon(unresolved.source_offset),
    );
    if !ir
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.id == appearance_id)
    {
        ir.model
            .appearances
            .push(cadmpeg_ir::appearance::Appearance {
                id: appearance_id.clone(),
                name: Some("Unresolved appearance".to_owned()),
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: Some("unresolved".to_owned()),
                category: None,
                base_color: Some(color),
                properties: BTreeMap::new(),
                textures: Vec::new(),
                native_ref: None,
            });
    }
    let binding_id = cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "unresolved-binding"),
        cadmpeg_ir::ids::IdentityKey::from(u64_from_index(unresolved.appearance_index))
            .colon(unresolved.source_offset),
    );
    if ir
        .model
        .appearance_bindings
        .iter()
        .any(|binding| binding.id == binding_id)
    {
        return;
    }
    ir.model.appearance_bindings.push(AppearanceBinding {
        id: binding_id,
        target: AppearanceTarget::Unresolved.into(),
        appearance: appearance_id,
        precedence: None,
        source_entity_id: Some(unresolved.identity.clone()),
        object_type: Some(unresolved.owner_class.clone()),
        visible: None,
        channels: unresolved_binding_channels(unresolved),
        native_ref: None,
    });
}

fn unresolved_binding_channels(
    unresolved: &crate::appearance::UnresolvedAppearanceBinding,
) -> BTreeMap<cadmpeg_core::text::NonBlankString, String> {
    let mut channels = BTreeMap::new();
    for (key, value) in [
        ("owner_class", unresolved.owner_class.clone()),
        ("identity", unresolved.identity.clone()),
        ("appearance_index", unresolved.appearance_index.to_string()),
        ("reason", unresolved.reason.clone()),
        ("source_offset", unresolved.source_offset.to_string()),
    ] {
        if let Some(key) = cadmpeg_core::text::NonBlankString::new(key.to_owned()) {
            channels.insert(key, value);
        }
    }
    if let Some(hex) = &unresolved.packed_hex {
        if let Some(key) = cadmpeg_core::text::NonBlankString::new("packed_color_hex".to_owned()) {
            channels.insert(key, hex.clone());
        }
    }
    channels
}

fn push_display_meshes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    display_sections: Vec<(
        crate::container::Section<'_>,
        Vec<crate::tessellation::DisplayFace>,
    )>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    unknowns: &mut Vec<UnknownRecord>,
    eligible_features: &BTreeSet<FeatureSourceId>,
) -> Result<DisplayPush, CodecError> {
    let feature_appearance_sources = crate::appearance::feature_assignments(scan)
        .into_iter()
        .map(|assignment| assignment.feature_source_id)
        .collect::<BTreeSet<_>>();
    let mut matched_feature_sources = BTreeSet::new();
    let mut conflicting_display_references = Vec::new();
    let mut persistent_face_bindings = Vec::new();
    let mut face_key_bindings = Vec::new();
    let mut withheld_reused_tags = Vec::new();
    let mut unresolved = Vec::new();
    let mut mesh_count = 0usize;
    for (display, display_faces) in display_sections {
        if display_faces.is_empty() {
            continue;
        }
        let display_stream = display.source_stream();
        for (table_index, face) in display_faces.iter().enumerate() {
            let candidates = face
                .surface_references
                .iter()
                .map(crate::tessellation::PersistentSurfaceReference::feature_source_id)
                .collect::<BTreeSet<_>>();
            if candidates.len() > 1 {
                conflicting_display_references.push(conflicting_display_reference(
                    display_stream.as_str(),
                    table_index,
                    &candidates,
                ));
                unresolved.push(crate::appearance::UnresolvedAppearanceBinding {
                    owner_class: "DisplayFace".to_owned(),
                    identity: format!("{}::DisplayFace[{table_index}]", display_stream.as_str()),
                    appearance_index: table_index,
                    reason: format!(
                        "conflicting persistent surface references: {}",
                        conflicting_display_references
                            .last()
                            .cloned()
                            .unwrap_or_default()
                    ),
                    source_offset: face.table.start(),
                    packed_hex: None,
                });
            }
        }
        let resolved = crate::appearance::resolve_display_appearances(
            ctx,
            scan,
            display,
            &display_faces,
            eligible_features,
        )?;
        for source in resolved.matched_feature_sources {
            matched_feature_sources.insert(source);
        }
        unresolved.extend(resolved.unresolved);
        let mut display_links = Vec::new();
        let face_keys = (0..display_faces.len())
            .map(|index| {
                crate::tessellation::display_face_key(display.payload(), &display_faces, index)
            })
            .collect::<Vec<_>>();
        let join_verdicts: Vec<crate::tessellation::PersistentJoinVerdict> = if display_faces
            .iter()
            .any(|face| !face.surface_references.is_empty())
        {
            let classes = crate::tessellation::class_intervals(display.payload());
            display_faces
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    crate::tessellation::persistent_join_verdict(
                        display.payload(),
                        &display_faces,
                        index,
                        &classes,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        for ((table_index, display_face), face_key) in
            display_faces.into_iter().enumerate().zip(face_keys)
        {
            let id = format!(
                "sldprt:displaylist:record#{}:{}",
                display.ordinal(),
                table_index
            );
            if let Some(key) = face_key {
                face_key_bindings.push(crate::tessellation::FaceKeyBinding {
                    tessellation: id.clone(),
                    key,
                });
            }
            match join_verdicts.get(table_index) {
                Some(crate::tessellation::PersistentJoinVerdict::Admit(identity)) => {
                    persistent_face_bindings.push(crate::tessellation::PersistentFaceBinding {
                        tessellation: id.clone(),
                        identity: identity.clone(),
                    });
                }
                Some(crate::tessellation::PersistentJoinVerdict::Withhold(
                    crate::tessellation::PersistentJoinWithhold::AmbiguousReusedTag,
                )) => {
                    withheld_reused_tags.push(display_face.table.start());
                }
                Some(crate::tessellation::PersistentJoinVerdict::Withhold(_)) | None => {}
            }
            crate::annotations::note(
                annotations,
                crate::annotations::native_key(&id)?,
                display_stream,
                u64_from_index(display_face.table.start()),
                "displaylist_tessellation",
                Exactness::ByteExact,
            )?;
            display_links.push(id.clone());
            let tessellation_id =
                cadmpeg_ir::tessellation::TessellationId::mint(id).map_err(|error| {
                    CodecError::malformed(format_args!("invalid display tessellation: {error}"))
                })?;
            if let Some(resolved_definition) = resolved.by_face.get(&table_index) {
                let definition = &resolved_definition.definition;
                let source_entity_id =
                    format!("{}::DisplayFace[{table_index}]", display_stream.as_str());
                let appearance = ensure_display_appearance(
                    ir,
                    definition,
                    display.ordinal(),
                    annotations,
                    ScopedAppearanceOrigin::DisplayList,
                )?;
                ir.model.appearance_bindings.push(AppearanceBinding {
                    id: cadmpeg_ir::ids::AppearanceBindingId::compose(
                        &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "binding"),
                        cadmpeg_ir::identity_key!("display:")
                            .then(display.ordinal())
                            .colon(table_index),
                    ),
                    target: AppearanceTarget::Tessellation(tessellation_id.clone()).into(),
                    appearance,
                    precedence: None,
                    source_entity_id: Some(source_entity_id),
                    object_type: Some("DisplayFace".into()),
                    visible: None,
                    channels: display_binding_channels(definition),
                    native_ref: None,
                });
            }
            let mesh = display_face.mesh;
            mesh_count += 1;
            ir.model
                .tessellations
                .push(mesh.into_tessellation(tessellation_id).map_err(|error| {
                    CodecError::malformed(format_args!("invalid display tessellation: {error}"))
                })?);
        }
        let display_id = UnknownId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "displaylist", "record"),
            display.ordinal(),
        );
        crate::annotations::note(
            annotations,
            &display_id,
            display_stream,
            0,
            "displaylist_tessellation",
            Exactness::Unknown,
        )?;
        unknowns.push(UnknownRecord::retained(
            display_id,
            0,
            retained_copy(ctx, display.payload(), "retain SLDPRT display section")?,
            display_links,
        ));
    }
    Ok(DisplayPush {
        persistent_face_bindings,
        face_key_bindings,
        matched_feature_sources,
        conflicting_display_references,
        unresolved,
        feature_appearance_sources,
        mesh_count,
        withheld_reused_tags,
    })
}

fn build_geometry_ir(
    ctx: &DecodeContext<'_>,
    scan: &mut ScannedPart<'_, '_>,
    classification: &crate::dialect::LayerClassification,
    decoded: DecodedBrep,
    form_padding: Option<usize>,
    admitted_entities: &mut u64,
    part: bool,
) -> Result<BuiltIr, CodecError> {
    let geometry_only = ctx.depth() == DecodeDepth::Geometry;
    let length_unit = crate::design_v11::length_unit(scan);
    let equation_managers = (!geometry_only).then(|| crate::design_v11::equation_managers(scan));
    let length_places = crate::design_v11::length_places(scan);
    let DecodedBrep {
        metadata_header,
        mut brep,
        configuration_bodies,
        given_up_partitions,
    } = decoded;
    let mut retention = retention::Retention::default();
    let stats = &brep.stats;
    if stats.unknown_surface_faces != 0
        || stats.unknown_procedural_supports != 0
        || stats.unknown_curve_edges != 0
        || stats.ambiguous_pcurve_parameters != 0
        || stats.off_surface_nurbs_pcurves != 0
        || !stats.surface_solver_capped.is_empty()
        || stats.unresolved_face_colors != 0
        || stats.unclaimed_faces != 0
    {
        // The builder withheld model content that the retained Parasolid
        // blocks still hold.
        for block in scan
            .blocks
            .iter()
            .filter(|block| matches!(block.family, container::PayloadFamily::Parasolid))
        {
            let id = UnknownId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "file", "block"),
                block.offset,
            );
            retention.record(id.as_str(), cadmpeg_core::decode::ArenaClass::Model);
        }
    }
    let appearance_definitions = crate::appearance::definitions(ctx, scan)?;
    let (display_sections, display_summary) = collect_display_sections(ctx, scan)?;
    let mut ir = CadIr::decoded(source_meta(
        scan,
        classification,
        metadata_header.as_ref(),
        display_summary,
    )?);
    ir.tolerances =
        cadmpeg_parasolid::precision::part_tolerances(brep.body_linear_precisions.iter().copied());
    let mut annotations = std::mem::take(&mut brep.annotations);
    let mut pmi_losses = Vec::new();
    let mut history_given_up = Vec::new();
    let mut histories = crate::history::histories(
        ctx,
        scan,
        &mut annotations,
        &mut pmi_losses,
        &mut history_given_up,
    )?;
    retention.give_up(history_given_up);
    let (mut lanes, exact_profiles, mark_owners, mark_spans, configuration_maps, walked_patterns) =
        crate::resolved_features::assembly::lanes(ctx, scan, &mut annotations, &mut pmi_losses)?;
    let stored_marks = if part && !geometry_only {
        crate::rollback::stored_marks(ctx, scan, &lanes, false)?
    } else {
        crate::rollback::StoredMarks::new()
    };
    let rollback = (part && !geometry_only)
        .then(|| crate::rollback::read(scan, &mark_owners, &stored_marks, &mut pmi_losses));
    let mut supplemental_config_lanes =
        crate::resolved_features::assembly::supplemental_config_lanes(ctx, scan, &mut annotations)?;
    crate::resolved_features::classes::bind_history_classes(&mut histories, &lanes);
    crate::resolved_features::walked_patterns::enrich_circular_patterns(
        &mut histories,
        &lanes,
        &walked_patterns,
    )?;
    let linear = ir.tolerances.linear;
    pmi_losses.extend(crate::resolved_features::bindings::bind_scalar_operands(
        ctx, &histories, &mut lanes, linear,
    )?);
    crate::resolved_features::assembly::tag_mark_references(&mut lanes, &mark_spans);
    // `bind_unresolved_detached_sketch_objects` binds these lanes again and
    // reports their loss notes.
    crate::resolved_features::bindings::bind_scalar_operands(
        ctx,
        &histories,
        &mut supplemental_config_lanes,
        linear,
    )?;
    let pmi_dimensions = crate::pmi::dimensions(ctx, scan, &mut annotations, &mut pmi_losses)?;
    let (parameter_histories, configuration_samples) = project_design_history(
        ctx,
        &mut ir,
        DesignHistoryInput {
            histories: &histories,
            lanes: &lanes,
            pmi_dimensions: &pmi_dimensions,
        },
        scan,
        form_padding,
        &mut pmi_losses,
    )?;
    crate::resolved_features::operations::bind_feature_operations(
        &mut ir.model.features,
        &histories,
        &lanes,
        form_padding,
    );
    let refined_lengths = crate::pmi::apply_to_parameters(
        &mut ir.model.parameters,
        &ir.model.features,
        &pmi_dimensions,
        length_unit,
        length_places,
    )?;
    crate::resolved_features::projections::bind_parameter_scalars(
        &mut ir.model.parameters,
        &ir.model.features,
        &histories,
        parameter_identity_lanes(&lanes),
    )?;
    crate::resolved_features::projections::synthesize_display_relation_parameters(
        &mut ir.model.parameters,
        &ir.model.features,
        lanes.iter().chain(supplemental_config_lanes.iter()),
    )?;
    crate::resolved_features::projections::type_display_relation_parameters(
        &mut ir.model.parameters,
        &ir.model.features,
        &lanes,
    )?;
    crate::history::configuration::convert_refined_configuration_values(&mut ir, &refined_lengths);
    crate::history::configuration::align_configuration_parameter_kinds(&mut ir);
    complete_resolved_configuration_parameter_snapshots(&mut ir)?;
    stamp_parameter_baseline(ctx, &mut ir)?;
    let mut sketch_streams_given_up = Vec::new();
    let crate::resolved_features::sketch_projection::ProjectedSketches {
        mut sketches,
        entities: mut sketch_entities,
        constraints: mut sketch_constraints,
    } = crate::resolved_features::sketch_projection::sketches(
        ctx,
        scan,
        &mut annotations,
        &mut pmi_losses,
        &mut sketch_streams_given_up,
    )?;
    retention.give_up(sketch_streams_given_up);
    crate::resolved_features::profiles::bind_sketch_profiles(
        &mut ir.model.features,
        crate::resolved_features::profiles::SketchArenas {
            sketches: &mut sketches,
            sketch_entities: &mut sketch_entities,
            sketch_constraints: &mut sketch_constraints,
            annotations: &mut annotations,
        },
        &ir.model.parameters,
        &histories,
        &lanes,
        &exact_profiles,
    );
    pmi_losses.extend(
        crate::resolved_features::bindings::bind_unresolved_detached_sketch_objects(
            ctx,
            &ir.model.features,
            &histories,
            &mut supplemental_config_lanes,
            linear,
        )?,
    );
    crate::resolved_features::projections::project_compact_edge_selections(
        &mut ir.model.features,
        &[],
        &supplemental_config_lanes,
    )?;
    crate::history::configuration::project_configuration_supplemental_edge_selections(
        &mut ir,
        &supplemental_config_lanes,
    )?;
    let mut plane_bindings =
        crate::resolved_features::compact_reference_planes::PlaneBindings::default();
    plane_bindings.extend(
        crate::resolved_features::profiles::project_compact_sketch_profiles(
            ctx,
            &mut ir.model.features,
            &mut sketches,
            &mut sketch_entities,
            &histories,
            &lanes,
            &mut pmi_losses,
        )?,
    );
    // Marker-backed sketches can originate in either lane family. Their
    // geometry and constraints must use the same complete lane set.
    let base_lane_count = lanes.len();
    lanes.extend(supplemental_config_lanes);
    let all_lanes = lanes;
    let lanes = &all_lanes[..base_lane_count];
    let sketch_lanes = all_lanes.as_slice();
    let lane_cache =
        crate::resolved_features::lane_cache::LaneScanCache::new(&histories, sketch_lanes);
    crate::resolved_features::markers::report_listed_curve_relation_drops(
        sketch_lanes,
        &histories,
        &mut pmi_losses,
    );
    let (spatial_sketches, spatial_sketch_entities) =
        crate::resolved_features::markers::spatial_sketches(
            &mut ir.model.features,
            &histories,
            sketch_lanes,
        );
    ir.model.spatial_sketches = spatial_sketches;
    ir.model.spatial_sketch_entities = spatial_sketch_entities;
    let mut held_handles = crate::resolved_features::profiles::HeldMarkerGeometry::default();
    let solid = crate::resolved_features::stream_readings::SolidEdges::new(
        &brep.edges,
        &brep.vertices,
        &brep.points,
        &brep.curves,
    );
    plane_bindings.extend(
        crate::resolved_features::profiles::project_marker_backed_sketches_with_cache(
            crate::resolved_features::lane_cache::CachedLaneContext {
                cache: Some(&lane_cache),
                plane_frames: None,
            },
            ctx,
            &mut ir.model.features,
            &mut sketches,
            crate::resolved_features::profiles::MarkerSketchEntities {
                projected: &mut sketch_entities,
                held: &mut held_handles,
            },
            crate::resolved_features::profiles::MarkerSources {
                histories: &histories,
                lanes: sketch_lanes,
                solid: &solid,
            },
            &mut pmi_losses,
        )?,
    );
    crate::resolved_features::profiles::project_sketch_block_profiles(
        &mut ir.model.features,
        &mut sketches,
        &mut sketch_entities,
        &histories,
        sketch_lanes,
    );
    crate::history::bind::bind_unique_sketch_feature(&mut ir.model.features, &sketches, &histories);
    crate::resolved_features::component_paths::project_dissected_sketches(
        &mut ir.model.features,
        &sketches,
        &histories,
    );
    crate::resolved_features::axes::bind_profile_revolution_axes(
        &mut ir.model.features,
        &histories,
        lanes,
        &sketches,
        &brep.surfaces,
    );
    crate::resolved_features::bindings::bind_pattern_inputs(
        &mut ir.model.features,
        &histories,
        lanes,
    )?;
    crate::resolved_features::bindings::bind_sweep_profile_inputs(&mut ir.model.features);
    crate::resolved_features::dimensions::project_dimensioned_sketch_geometry(
        &mut sketch_entities,
        &sketches,
        &brep.surfaces,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::dimensions::project_marker_dimensioned_circles(
        &mut sketch_entities,
        &mut sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    let mut relation_points =
        crate::resolved_features::relation_geometry::project_relation_point_geometry(
            &mut sketch_entities,
            &sketches,
            &ir.model.features,
            sketch_lanes,
            &solid,
        );
    crate::resolved_features::dimensions::project_relation_point_dimensioned_circles(
        &mut sketch_entities,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::relation_geometry::project_relation_solved_line_geometry(
        &mut sketch_entities,
        &sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::relation_geometry::project_relation_solved_point_geometry(
        ctx,
        &mut sketch_entities,
        &sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    let crate::resolved_features::profiles::Finalized {
        unbound_readings,
        outside_profile,
    } = crate::resolved_features::profiles::finalize_unread_marker_entities(
        &mut sketch_entities,
        held_handles,
        &mut pmi_losses,
    );
    crate::resolved_features::relation_geometry::project_relation_bindings_with_cache(
        ctx,
        &mut sketch_constraints,
        &sketches,
        &ir.model.features,
        &sketch_entities,
        &ir.model.parameters,
        crate::resolved_features::lane_cache::CachedLanes {
            lanes: sketch_lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext {
                cache: Some(&lane_cache),
                plane_frames: None,
            },
        },
    )?;
    crate::resolved_features::relation_geometry::project_spatial_relation_bindings(
        &mut ir.model.spatial_sketch_constraints,
        &mut ir.model.spatial_sketch_entities,
        &ir.model.spatial_sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    );
    stamp_feature_baseline(ctx, &mut ir)?;
    let mut carriers_given_up = Vec::new();
    let mut attributes = crate::metadata::attributes(
        ctx,
        scan,
        scan.property_reads(),
        &mut annotations,
        &mut pmi_losses,
        &mut carriers_given_up,
    )?;
    retention.give_up(carriers_given_up);
    let custom_properties = crate::history::project::custom_property_attributes(&histories)?;
    attributes.extend(custom_properties);
    ir.model.attributes = attributes;
    ir.model.sketches = sketches;
    ir.model.sketch_entities = sketch_entities;
    ir.model.sketch_constraints = sketch_constraints;

    let brep_entities = brep.neutral_entity_count()?;
    ir.geometry.bodies = brep.bodies;
    ir.geometry.regions = brep.regions;
    ir.geometry.shells = brep.shells;
    ir.geometry.faces = brep.faces;
    ir.geometry.loops = brep.loops;
    ir.geometry.coedges = brep.coedges;
    ir.geometry.edges = brep.edges;
    ir.geometry.vertices = brep.vertices;
    ir.geometry.points = brep.points;
    ir.geometry.surfaces = brep.surfaces;
    ir.geometry.procedural_surfaces = brep.procedural_surfaces;
    ir.geometry.curves = brep.curves;
    ir.geometry
        .procedural_curves
        .append(&mut brep.procedural_curves);
    ir.geometry.pcurves = brep.pcurves;
    *admitted_entities = brep_entities;
    let face_bridge_sequences = std::mem::take(&mut brep.face_bridge_sequences);
    let edge_use_sequences = std::mem::take(&mut brep.edge_use_sequences);
    let vertex_use_sequences = std::mem::take(&mut brep.vertex_use_sequences);
    let topology_index = crate::swift::TopologyIdentityIndex::from_model(
        crate::swift::PrimaryTopology {
            bodies: &ir.geometry.bodies,
            faces: &ir.geometry.faces,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
        },
        &face_bridge_sequences,
        &edge_use_sequences,
        &vertex_use_sequences,
    );
    let face_atoms = std::mem::take(&mut brep.face_atoms);
    let mut face_identities = Vec::new();
    for atom in face_atoms {
        face_identities.push((atom.face, atom.identity));
    }
    let mut face_producers = Vec::new();
    for (target, identity) in &face_identities {
        face_producers.push((
            target.as_str().to_owned(),
            identity.feature_source_id.value(),
        ));
    }
    for identity in &brep.native_face_identities {
        if identity.values.len() == 4 {
            face_producers.push((identity.target.as_str().to_owned(), identity.values[1]));
        }
    }
    let body_modifiers = std::mem::take(&mut brep.body_modifiers)
        .into_iter()
        .filter_map(|modifier| {
            modifier
                .target
                .map(|target| (target, modifier.feature_source_id.value()))
        })
        .collect::<Vec<_>>();
    let output_sources = crate::history::bind::FeatureOutputSources {
        face_producers: &face_producers,
        body_modifiers: &body_modifiers,
    };
    crate::history::bind::derive_feature_outputs(
        &mut ir.model.features,
        &histories,
        output_sources,
        &ir.geometry.faces,
        &ir.geometry.shells,
        &ir.geometry.regions,
        |_| true,
    )?;
    let topology_selection_inputs = crate::history::selections::TopologySelectionInputs {
        bodies: &ir.geometry.bodies,
        faces: &ir.geometry.faces,
        surfaces: &ir.geometry.surfaces,
        edges: &ir.geometry.edges,
        curves: &ir.geometry.curves,
        lanes: &all_lanes,
        face_identities: &face_identities,
    };
    crate::history::selections::bind_topology_selections(
        &mut ir.model.features,
        &histories,
        &topology_selection_inputs,
    )?;
    crate::resolved_features::bindings::bind_mirror_surface_planes(
        &mut ir.model.features,
        &histories,
        &all_lanes,
        &face_identities,
        &ir.geometry.faces,
        &ir.geometry.surfaces,
    )?;
    crate::resolved_features::holes::project_profiled_hole_constructions(
        ctx,
        &mut ir.model.features,
        &ir.model.sketch_entities,
        &histories,
        &all_lanes,
    )?;
    crate::resolved_features::holes::project_hole_position_sketches(
        &mut ir.model.features,
        &ir.model.sketches,
        &ir.model.sketch_entities,
        &histories,
        &all_lanes,
    )?;
    crate::resolved_features::holes::project_spatial_hole_position_sketches(
        &mut ir.model.features,
        &ir.model.spatial_sketches,
        &ir.model.spatial_sketch_entities,
        &ir.geometry.surfaces,
        &histories,
        &all_lanes,
    );
    crate::resolved_features::holes::project_generated_hole_axes(
        &mut ir.model.features,
        &histories,
        &all_lanes,
        &face_identities,
        &ir.geometry.faces,
        &ir.geometry.surfaces,
    );
    crate::resolved_features::holes::project_topological_hole_constructions(
        &mut ir.model.features,
        &crate::resolved_features::holes::HoleTopology {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
    )?;
    crate::resolved_features::holes::project_hole_axes_with_cache(
        ctx,
        &mut ir.model.features,
        &ir.model.sketch_entities,
        &crate::resolved_features::holes::HoleTopology {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
        &histories,
        crate::resolved_features::lane_cache::CachedLanes {
            lanes: &all_lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext {
                cache: Some(&lane_cache),
                plane_frames: None,
            },
        },
    )?;
    crate::resolved_features::holes::project_hole_topology_axes(
        ctx,
        &mut ir.model.features,
        &crate::resolved_features::holes::HoleTopology {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
    )?;
    crate::resolved_features::holes::project_bore_backed_position_sketches(
        &mut ir.model.features,
        &mut ir.model.sketches,
        &mut ir.model.sketch_entities,
        &ir.geometry.surfaces,
        &histories,
        &all_lanes,
    );
    crate::resolved_features::relation_geometry::project_relation_bindings_with_cache(
        ctx,
        &mut ir.model.sketch_constraints,
        &ir.model.sketches,
        &ir.model.features,
        &ir.model.sketch_entities,
        &ir.model.parameters,
        crate::resolved_features::lane_cache::CachedLanes {
            lanes: &all_lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext {
                cache: Some(&lane_cache),
                plane_frames: None,
            },
        },
    )?;
    crate::resolved_features::sweeps::bind(
        &mut ir.model.features,
        &histories,
        &all_lanes,
        crate::resolved_features::sweeps::Geometry {
            sketches: &ir.model.sketches,
            entities: &mut ir.model.sketch_entities,
            spatial_entities: &mut ir.model.spatial_sketch_entities,
        },
        &mut pmi_losses,
    );
    crate::resolved_features::lofts::bind_guides(
        &mut ir.model.features,
        &[],
        &histories,
        &all_lanes,
        &mut pmi_losses,
    );
    crate::history::bind::bind_bound_sketch_profiles(&mut ir.model.features, &ir.model.sketches);
    crate::history::bind::order_features_for_regeneration(ctx, &mut ir.model.features)?;
    let given_up_configurations = configurations_given_up(&ir, scan, &given_up_partitions);
    let active_given_up = container::active_configuration_index(scan)
        .is_some_and(|index| given_up_partitions.contains(&index));
    let (current_bodies, stored_bodies) =
        configuration_body_roles(&ir, &configuration_bodies, active_given_up);
    assign_configuration_bodies(&mut ir, configuration_bodies, Some(scan))?;
    let (configuration_losses, configuration_points) =
        crate::history::configuration::project_configuration_sketch_states_with_cache(
            ctx,
            &mut ir,
            &histories,
            crate::resolved_features::lane_cache::CachedLanes {
                lanes: &all_lanes,
                context: crate::resolved_features::lane_cache::CachedLaneContext {
                    cache: Some(&lane_cache),
                    plane_frames: None,
                },
            },
            &exact_profiles,
            &mut annotations,
            &mut plane_bindings,
        )?;
    pmi_losses.extend(configuration_losses);
    relation_points.extend(configuration_points);
    pmi_losses.extend(relation_points.into_notes());
    crate::resolved_features::stream_readings::note_stream_readings(
        &ir.model,
        &unbound_readings,
        &mut pmi_losses,
    );
    crate::history::configuration::bind_configuration_topology_selections(
        &mut ir,
        &histories,
        &all_lanes,
        &face_identities,
        output_sources,
    )?;
    mark_active_configuration(&mut ir);
    crate::resolved_features::projections::project_unbound_cosmetic_thread_faces(
        ctx,
        &mut ir.model.features,
        &histories,
        &all_lanes,
        &ir.geometry.faces,
        &ir.geometry.surfaces,
    )?;
    crate::resolved_features::projections::project_unbound_offset_plane_faces(
        &mut ir.model.features,
        &ir.geometry.faces,
        &ir.geometry.surfaces,
    );
    crate::history::configuration::inherit_configuration_reference_plane_states(ctx, &mut ir)?;
    sync_active_configuration_resolutions(&mut ir)?;
    crate::resolved_features::walked_patterns::bind_seeds(
        &mut ir,
        &histories,
        lanes,
        &walked_patterns,
        &mut pmi_losses,
    );
    crate::history::bind::order_model_features_for_regeneration(ctx, &mut ir)?;
    ir.model.pmi = crate::swift::annotations(
        ctx,
        scan,
        &mut annotations,
        Some(&topology_index),
        &face_identities,
        &histories,
        &mut pmi_losses,
    )?;
    stamp_feature_baseline(ctx, &mut ir)?;
    let native_appearance_plan = crate::appearance::visual_states::resolve(
        ctx,
        scan,
        crate::appearance::visual_states::Inputs {
            ir: &ir,
            histories: &histories,
            lanes: &all_lanes,
            faces: &brep.native_face_identities,
            bodies: &brep.native_body_identities,
        },
    )?;
    let mut native = crate::native::SldprtNative {
        feature_histories: histories,
        feature_input_lanes: all_lanes,
        pmi_dimensions,
    };
    assign_native_configuration_indices(&ir, &mut native);
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_native_configuration_sha256"),
            crate::history::hash::native_configuration_hash(ctx, &native.feature_histories)?,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_native_history_sha256"),
            crate::history::hash::history_hash(ctx, &native.feature_histories)?,
        );
    }
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        admitted_entities,
        "admit SLDPRT entities",
    )?;
    native.store(
        ctx,
        ir.native.namespace_mut(cadmpeg_ir::codec_id!("sldprt")),
    )?;
    let mut unknowns = brep.unknowns;
    for owned_face_color in brep.face_colors {
        let annotation_source = &owned_face_color.source_stream;
        let site = owned_face_color.site_key.as_deref().or_else(|| {
            owned_face_color
                .value
                .target
                .as_deref()
                .and_then(|target| target.split_once('@').map(|(_, site)| site))
        });
        let qualified_site = site.map_or_else(String::new, |site| format!("@{site}"));
        let face_color = owned_face_color.value;
        // The site qualifier is admitted once here and appended as a key tail,
        // so the colour id and its binding below share one proof.
        let site = cadmpeg_ir::ids::IdentityKeyTail::try_new(qualified_site).map_err(|error| {
            CodecError::malformed(format_args!(
                "SLDPRT colour site qualifier is not identity key text: {error}"
            ))
        })?;
        let id = AppearanceId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "entity53"),
            cadmpeg_ir::ids::IdentityKey::from(face_color.color_attr).with_tail(&site),
        );
        crate::annotations::note(
            &mut annotations,
            &id,
            annotation_source,
            u64_from_index(face_color.offset),
            "00_53_color",
            Exactness::ByteExact,
        )?;
        if !ir
            .model
            .appearances
            .iter()
            .any(|appearance| appearance.id == id)
        {
            ir.model.appearances.push(Appearance {
                id: id.clone(),
                name: None,
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: Some("entity-53".into()),
                category: None,
                base_color: Some(face_color.color),
                textures: Vec::new(),
                properties: BTreeMap::new(),
                native_ref: None,
            });
        }
        if let Some(target) = face_color.target {
            let binding_id = cadmpeg_ir::ids::AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "binding"),
                cadmpeg_ir::identity_key!("face:")
                    .then(face_color.face_attr)
                    .colon(face_color.color_attr)
                    .with_tail(&site),
            );
            let target = cadmpeg_ir::ids::FaceId::mint(target).map_err(|error| {
                CodecError::malformed(format_args!(
                    "SLDPRT colour target is not an identity: {error}"
                ))
            })?;
            if !ir
                .model
                .appearance_bindings
                .iter()
                .any(|binding| binding.id == binding_id)
            {
                ir.model.appearance_bindings.push(AppearanceBinding {
                    id: binding_id,
                    target: AppearanceTarget::Face(target).into(),
                    appearance: id,
                    precedence: None,
                    source_entity_id: Some(face_color.face_attr.to_string()),
                    object_type: Some("Face".into()),
                    visible: None,
                    channels: BTreeMap::new(),
                    native_ref: None,
                });
            }
        }
    }
    for (index, definition) in appearance_definitions.into_iter().enumerate() {
        let id = AppearanceId::compose(
            &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "material"),
            index,
        );
        crate::annotations::note(
            &mut annotations,
            &id,
            &definition.source_name,
            u64_from_index(definition.record_offset),
            "moVisualProperties_c",
            Exactness::ByteExact,
        )?;
        ir.model.appearances.push(Appearance {
            id,
            name: Some(definition.name),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: Some("moVisualProperties_c".to_string()),
            category: None,
            base_color: Some(definition.color),
            textures: Vec::new(),
            properties: BTreeMap::new(),
            native_ref: None,
        });
    }
    let push = push_display_meshes(
        ctx,
        scan,
        display_sections,
        &mut ir,
        &mut annotations,
        &mut unknowns,
        &native_appearance_plan.feature_sources,
    )?;
    let mut matched_feature_sources = native_appearance_plan.feature_sources.clone();
    for source in &push.matched_feature_sources {
        matched_feature_sources.insert(*source);
    }
    let persistent_face_bindings = push.persistent_face_bindings;
    let face_key_bindings = push.face_key_bindings;
    let conflicting_display_references = push.conflicting_display_references;
    let feature_appearance_sources = push.feature_appearance_sources;
    for start in push.withheld_reused_tags {
        pmi_losses.push(SldprtLossCode::TessellationReusedTagAmbiguous.note(format!(
            "sldprt display-face table at byte {start} carries conflicting reused class tags; its persistent join is withheld."
        )));
    }
    for unresolved in push.unresolved {
        let hex = unresolved
            .packed_hex
            .as_deref()
            .map_or(String::new(), |hex| format!(" packed_hex={hex}"));
        let message = format!(
            "unresolved appearance binding: owner_class={} identity={} appearance_index={} reason={} source_offset={}{hex}",
            unresolved.owner_class,
            unresolved.identity,
            unresolved.appearance_index,
            unresolved.reason,
            unresolved.source_offset,
        );
        pmi_losses.push(SldprtLossCode::AppearanceAssignmentUnresolved.note(message));
        retain_unresolved_appearance(&mut ir, &unresolved);
    }
    for unresolved in &native_appearance_plan.unresolved_details {
        let hex = unresolved
            .packed_hex
            .as_deref()
            .map_or(String::new(), |hex| format!(" packed_hex={hex}"));
        let message = format!(
            "unresolved appearance binding: owner_class={} identity={} appearance_index={} reason={} source_offset={}{hex}",
            unresolved.owner_class,
            unresolved.identity,
            unresolved.appearance_index,
            unresolved.reason,
            unresolved.source_offset,
        );
        pmi_losses.push(SldprtLossCode::NativeAppearanceScopeUnresolved.note(message));
        retain_unresolved_appearance(&mut ir, unresolved);
    }
    if let Some(message) = appearance_assignment_loss_message(
        &feature_appearance_sources,
        &matched_feature_sources,
        &conflicting_display_references,
    ) {
        pmi_losses.push(SldprtLossCode::AppearanceAssignmentUnresolved.note(message));
    }
    // The display tables are the active configuration's faces (spec §8).
    let mut assigned_tessellations = crate::tessellation::assign_face_key_owners(
        &mut ir,
        &brep.face_keys,
        &face_key_bindings,
        &stored_bodies,
    );
    assigned_tessellations.extend(crate::tessellation::assign_persistent_owners(
        &mut ir,
        &face_identities,
        &persistent_face_bindings,
        &stored_bodies,
    ));
    let remaining_assignments = crate::tessellation::assign_unique_surface_owners(
        ctx,
        &mut ir,
        &stored_bodies,
        &mut pmi_losses,
    )?;
    assigned_tessellations.extend(remaining_assignments);
    if native_appearance_plan.unresolved > 0 {
        pmi_losses.push(
            SldprtLossCode::NativeAppearanceScopeUnresolved.note(format!(
                "{} native appearance ownership or display-state relation(s) remain unresolved.",
                native_appearance_plan.unresolved
            )),
        );
    }
    let mut scoped_color_faces = Vec::new();
    for (face_index, (face_id, choice)) in native_appearance_plan.faces.iter().enumerate() {
        let Some(definition) = choice.definition.as_ref() else {
            continue;
        };
        let Some(face) = ir.geometry.faces.iter().find(|face| &face.id == face_id) else {
            continue;
        };
        if face.color.is_some() && choice.rank < 4 {
            continue;
        }
        if face.color.is_some_and(|color| color != definition.color) && choice.rank == 4 {
            pmi_losses.push(
                SldprtLossCode::NativeAppearanceScopeUnresolved
                    .note("Conflicting face appearances remain unresolved."),
            );
            continue;
        }
        let appearance = ensure_display_appearance(
            &mut ir,
            definition,
            choice.ordinal,
            &mut annotations,
            ScopedAppearanceOrigin::VisualState,
        )?;
        if let Some(face) = ir
            .geometry
            .faces
            .iter_mut()
            .find(|face| &face.id == face_id)
        {
            face.color = Some(definition.color);
            scoped_color_faces.push(face_id.clone());
        }
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: cadmpeg_ir::ids::AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "native-binding"),
                cadmpeg_ir::ids::IdentityKey::from(choice.ordinal)
                    .colon(definition.record_offset)
                    .colon(face_index),
            ),
            target: AppearanceTarget::Face(face_id.clone()).into(),
            appearance,
            precedence: None,
            source_entity_id: Some(format!(
                "{}:{}",
                definition.source_name.as_str(),
                definition.record_offset
            )),
            object_type: Some("Native scoped face".into()),
            visible: None,
            channels: display_binding_channels(definition),
            native_ref: None,
        });
    }
    let mut annotation_builder = AnnotationBuilder::resume(annotations);
    for id in scoped_color_faces {
        annotation_builder.field_exactness(&id, "color", Exactness::Derived)?;
    }
    for id in assigned_tessellations {
        annotation_builder.field_exactness(&id, "of", Exactness::Derived)?;
    }
    let mut annotations = annotation_builder.build();
    crate::metadata::mass_properties::append(ctx, &mut ir, &mut pmi_losses)?;
    let retained = crate::history::extrude_direction::retain_contradicted_directions(&mut ir);
    for extrusion in &retained.reversals {
        pmi_losses.push(SldprtLossCode::FeatureExtrudeReversalContradicted.note(format!(
            "Extrusion {extrusion} travels along the profile normal, as its solid shows, against the reversal flag its record states."
        )));
    }
    if !retained.assumed.is_empty() {
        pmi_losses.push(SldprtLossCode::FeatureExtrudeReversalAssumed.note(format!(
            "{} extrusion(s) travel against the profile normal on the reversal flag their records state alone, as the solid neither holds nor contradicts that travel: {}. Assumed: the flag gives the side of a one-direction extrusion that adds material.",
            retained.assumed.len(),
            retained.assumed.join(", ")
        )));
    }
    for states in &retained.configuration_reversals {
        let configuration = &states.configuration;
        let witness = if states.active {
            "as the solid of that configuration shows"
        } else {
            "as the active solid contradicts that flag for the same extrusion"
        };
        for extrusion in &states.extrusions {
            pmi_losses.push(SldprtLossCode::FeatureExtrudeReversalContradicted.note(format!(
                "Extrusion {extrusion} travels along the profile normal in configuration {configuration}, against the reversal flag its record states there, {witness}."
            )));
        }
    }
    for states in &retained.configuration_assumed {
        let witness = if states.active {
            "as no test of the active solid holds or contradicts that travel"
        } else {
            "as the decoder tests no solid of that configuration for that travel"
        };
        pmi_losses.push(SldprtLossCode::FeatureExtrudeReversalAssumed.note(format!(
            "{} extrusion(s) travel against the profile normal in configuration {} on the reversal flag their records state there alone, {witness}: {}. Assumed: the flag gives the side of a one-direction extrusion that adds material.",
            states.extrusions.len(),
            states.configuration,
            states.extrusions.join(", ")
        )));
    }
    if retained.changed {
        stamp_feature_baseline(ctx, &mut ir)?;
    }
    crate::resolved_features::projections::note_blend_edge_generators(
        &ir.model.features,
        &native.feature_input_lanes,
        &native.feature_histories,
        &crate::resolved_features::side_generators::SideGenerators::derive(
            &ir.model,
            &native.feature_histories,
            &native.feature_input_lanes,
        ),
        &mut pmi_losses,
    );
    let projection = if let (Some(rollback), Some(equations)) = (rollback, equation_managers) {
        project_design(
            ctx,
            &mut ir,
            crate::design_v11::Part {
                histories: &native.feature_histories,
                parameter_histories: &parameter_histories,
                configuration_samples: &configuration_samples,
                lanes: &native.feature_input_lanes,
                configuration_maps: &configuration_maps,
                bodies: current_bodies,
                persistent: crate::design_v11::Persistent {
                    faces: &brep.native_face_identities,
                    bodies: &brep.native_body_identities,
                },
                length: length_unit,
                equations,
                length_places,
                rollback,
                outside_profile: &outside_profile,
                given_up_configurations: &given_up_configurations,
                scan: Some(&*scan),
                marks: &stored_marks,
            },
            &mut pmi_losses,
        )?
    } else if geometry_only && part {
        crate::design_v11::Projection {
            retired: crate::design_v11::state_current_model(
                ctx,
                &mut ir,
                &native.feature_histories,
                length_unit,
                current_bodies,
            )?,
            ..Default::default()
        }
    } else {
        crate::design_v11::Projection::default()
    };
    drop(stored_marks);

    match scan {
        ScannedPart::Owned(scan) => {
            for source_block in &mut scan.blocks {
                let member = container::Section::Block(source_block);
                if geometry_only {
                    retention.unreplayed_states(member);
                }
                let id = member.native_id();
                if unknowns.iter().any(|record| record.id() == &id) {
                    continue;
                }
                crate::annotations::note_member_record(&mut annotations, member)?;
                unknowns.push(UnknownRecord::retained(
                    id,
                    0,
                    std::mem::take(&mut source_block.payload),
                    Vec::new(),
                ));
            }
            for source_stream in &mut scan.compound_streams {
                let member = container::Section::Compound(source_stream);
                if geometry_only {
                    retention.unreplayed_states(member);
                }
                let id = member.native_id();
                crate::annotations::note_member_record(&mut annotations, member)?;
                unknowns.push(UnknownRecord::retained(
                    id,
                    0,
                    std::mem::take(&mut source_stream.payload),
                    Vec::new(),
                ));
            }
        }
        ScannedPart::Retained(source) => {
            for member in source.scan.sections() {
                if geometry_only {
                    retention.unreplayed_states(member);
                }
                let id = member.native_id();
                if matches!(member, container::Section::Block(_))
                    && unknowns.iter().any(|record| record.id() == &id)
                {
                    continue;
                }
                crate::annotations::note_member_record(&mut annotations, member)?;
                let bytes = retained_copy(ctx, member.stored_payload(), "retain SLDPRT member")?;
                unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
            }
        }
    }
    let mut opaque_links = BTreeMap::<&str, Vec<String>>::new();
    for surface in &ir.geometry.surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(record),
        }) = &surface.geometry
        {
            opaque_links
                .entry(record.as_str())
                .or_default()
                .push(surface.id.as_str().to_owned());
        }
    }
    for curve in &ir.geometry.curves {
        if let cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
            record: Some(record),
        }) = &curve.geometry
        {
            opaque_links
                .entry(record.as_str())
                .or_default()
                .push(curve.id.as_str().to_owned());
        }
    }
    for (record_id, links) in opaque_links {
        let Some(source) = unknowns
            .iter_mut()
            .find(|record| record.id().as_str() == record_id)
        else {
            return Err(CodecError::malformed(format_args!(
                "opaque geometry record {record_id} was not retained"
            )));
        };
        source.links_mut().extend(links);
    }
    preserve_source_image(ctx, scan, &mut annotations, &mut unknowns)?;
    if geometry_only {
        finish_geometry_only(&mut ir, &mut retention);
        retired_states::retire(
            &mut ir,
            &mut annotations,
            &mut unknowns,
            &projection.retired,
            &mut pmi_losses,
        );
        return Ok((ir, annotations, unknowns, retention, pmi_losses));
    }
    finish_design_projection(
        ctx,
        &mut ir,
        &mut annotations,
        &mut unknowns,
        projection,
        &mut pmi_losses,
    )?;
    stamp_configuration_baseline(ctx, &mut ir)?;
    snapshot_active_configuration(&mut ir);
    pmi_losses.extend(plane_bindings.note(&ir.model.sketches));
    pmi_losses.extend(
        crate::resolved_features::axes::revolution_axis_off_profile_plane_note(
            &ir.model.features,
            ir.model.configurations.iter().flat_map(|configuration| {
                configuration
                    .feature_states
                    .iter()
                    .map(|(id, state)| (id, &state.definition))
            }),
            &ir.model.sketches,
        ),
    );
    // Sort arenas for the order-sensitive loss scans that follow.
    ir.finalize();
    stamp_sketch_baseline(ctx, &mut ir, &native.feature_input_lanes)?;
    Ok((ir, annotations, unknowns, retention, pmi_losses))
}

/// State the v11 design of a part document beside its v10 records, with the
/// rollback position its stored marks give, and remove from the model what
/// it says of the records that moved into the states of configurations that
/// are not active. A projection that fails is given up as one part: the
/// design layer stays as it was, and no record is removed.
fn project_design(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    part: crate::design_v11::Part<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<crate::design_v11::Projection, CodecError> {
    let mut projection = crate::design_v11::Projection::default();
    cadmpeg_ir::design::projection::project_layer(ctx, "sldprt", ir, losses, |ir, losses| {
        let stated = crate::design_v11::project(ctx, ir, part, losses)?;
        ctx.charge_entities(u64_from_index(stated.added), "admit SLDPRT design records")?;
        projection = stated;
        Ok(())
    })?;
    Ok(projection)
}

fn finish_design_projection(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    unknowns: &mut [UnknownRecord],
    projection: crate::design_v11::Projection,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    retired_states::retire(ir, annotations, unknowns, &projection.retired, losses);
    annotations
        .append(projection.annotations)
        .map_err(CodecError::from)?;
    if projection.retired.is_empty() {
        return Ok(());
    }
    stamp_feature_baseline(ctx, ir)
}

/// The bodies of the active configuration, and the bodies that only the
/// partitions of other configurations hold. Where the active configuration's
/// partition was given up, no decoded body is the active configuration's.
fn configuration_body_roles(
    ir: &CadIr,
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
    active_given_up: bool,
) -> (
    Vec<cadmpeg_ir::ids::BodyId>,
    HashSet<cadmpeg_ir::ids::BodyId>,
) {
    if active_given_up {
        let others = partition_bodies(configuration_bodies, |_| true);
        return (Vec::new(), others.into_iter().cloned().collect());
    }
    (
        active_partition_bodies(ir, configuration_bodies),
        stored_partition_bodies(ir, configuration_bodies),
    )
}

/// The bodies of the active configuration: those of the active Parasolid
/// partition where the decode holds several, else every decoded body.
fn active_partition_bodies(
    ir: &CadIr,
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
) -> Vec<cadmpeg_ir::ids::BodyId> {
    let decoded = ir.geometry.bodies.iter().map(|body| body.id.clone());
    let Some(active) = active_partition(ir, configuration_bodies) else {
        return decoded.collect();
    };
    let held = partition_bodies(configuration_bodies, |index| index == active);
    decoded.filter(|body| held.contains(body)).collect()
}

/// The bodies that only the partitions of configurations that are not active
/// hold; none where the decode holds one partition or cannot tell the active
/// one.
fn stored_partition_bodies(
    ir: &CadIr,
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
) -> HashSet<cadmpeg_ir::ids::BodyId> {
    let Some(active) = active_partition(ir, configuration_bodies) else {
        return HashSet::new();
    };
    let current = partition_bodies(configuration_bodies, |index| index == active);
    partition_bodies(configuration_bodies, |index| index != active)
        .into_iter()
        .filter(|body| !current.contains(body))
        .cloned()
        .collect()
}

/// The index of the active Parasolid partition, where the decode holds
/// several partitions and the active one among them.
fn active_partition(
    ir: &CadIr,
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
) -> Option<usize> {
    let partitions = configuration_bodies
        .iter()
        .map(|(index, _)| *index)
        .collect::<BTreeSet<_>>();
    if partitions.len() < 2 {
        return None;
    }
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get("active_parasolid_block"))
        .and_then(|section| crate::container::configuration_index(section))
        .filter(|index| partitions.contains(index))
}

/// The bodies of the partitions whose index `select` admits.
fn partition_bodies(
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
    select: impl Fn(usize) -> bool,
) -> HashSet<&cadmpeg_ir::ids::BodyId> {
    configuration_bodies
        .iter()
        .filter(|(index, _)| select(*index))
        .flat_map(|(_, bodies)| bodies)
        .collect()
}

fn assign_native_configuration_indices(ir: &CadIr, native: &mut crate::native::SldprtNative) {
    for configuration in &ir.model.configurations {
        let Some(native_ref) = configuration.native_ref.as_deref() else {
            continue;
        };
        for history in &mut native.feature_histories {
            let mut found = false;
            for record in &mut history.configurations {
                if record.id == native_ref {
                    record.source_index = configuration.source_index;
                    found = true;
                    break;
                }
            }
            if found {
                break;
            }
        }
    }
}

fn source_meta(
    scan: &ContainerScan,
    classification: &crate::dialect::LayerClassification,
    header: Option<&StreamHeader>,
    display: crate::tessellation::Summary,
) -> Result<SourceMeta, CodecError> {
    let mut attributes = BTreeMap::new();
    attributes.insert(
        cadmpeg_core::nonblank_literal!("outer_version"),
        format!("0x{:08x}", scan.version),
    );
    if display.vertices > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("displaylist_vertices"),
            display.vertices.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_literal!("displaylist_triangles"),
            display.triangles.to_string(),
        );
    }
    if let Some(site) = container::select_active_parasolid_site(scan) {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("active_parasolid_block"),
            site.source_stream().as_str().to_owned(),
        );
    } else {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_active_partition_unresolved"),
            "true".into(),
        );
    }
    if let Some(header) = header {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("parasolid_schema"),
            header.schema.value().to_owned(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_literal!("parasolid_description"),
            header.description.clone(),
        );
    }
    add_preview_metadata(scan, &mut attributes);
    add_solidworks_xml_metadata(scan, &mut attributes)?;
    Ok(SourceMeta::classified(
        classification.layers().clone(),
        attributes,
    ))
}

fn add_preview_metadata(
    scan: &ContainerScan,
    attributes: &mut BTreeMap<cadmpeg_core::text::NonBlankString, String>,
) {
    let mut png_index = 0;
    let mut bmp_index = 0;
    for section in scan.sections() {
        let payload = section.payload();
        match container::payload_family(payload) {
            container::PayloadFamily::PngPreview => {
                if payload.get(8..16) != Some(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']) {
                    continue;
                }
                let Some(width) = View::u32_be_at(payload, 16) else {
                    continue;
                };
                let Some(height) = View::u32_be_at(payload, 20) else {
                    continue;
                };
                let Some(fields) = payload.get(24..29) else {
                    continue;
                };
                let key = |field: &str| {
                    cadmpeg_core::nonblank_literal!("png_preview_{png_index}_{field}")
                };
                attributes.insert(key("width"), width.to_string());
                attributes.insert(key("height"), height.to_string());
                attributes.insert(key("bit_depth"), fields[0].to_string());
                attributes.insert(key("color_type"), fields[1].to_string());
                attributes.insert(key("compression"), fields[2].to_string());
                attributes.insert(key("filter"), fields[3].to_string());
                attributes.insert(key("interlace"), fields[4].to_string());
                png_index += 1;
            }
            container::PayloadFamily::BmpThumbnail => {
                let (Some(width), Some(height)) =
                    (View::i32_le_at(payload, 8), View::i32_le_at(payload, 12))
                else {
                    continue;
                };
                let (Some(planes), Some(bits_per_pixel), Some(compression)) = (
                    View::u16_le_at(payload, 16),
                    View::u16_le_at(payload, 18),
                    View::u32_le_at(payload, 20),
                ) else {
                    continue;
                };
                let key = |field: &str| {
                    cadmpeg_core::nonblank_literal!("bmp_thumbnail_{bmp_index}_{field}")
                };
                attributes.insert(key("width"), width.to_string());
                attributes.insert(key("height"), height.to_string());
                attributes.insert(key("planes"), planes.to_string());
                attributes.insert(key("bit_count"), bits_per_pixel.to_string());
                attributes.insert(key("compression"), compression.to_string());
                bmp_index += 1;
            }
            _ => {}
        }
    }
}

fn add_solidworks_xml_metadata(
    scan: &ContainerScan,
    attributes: &mut BTreeMap<cadmpeg_core::text::NonBlankString, String>,
) -> Result<(), CodecError> {
    let active_configuration_name = container::active_configuration_name_ref(scan);
    if let Some(envelope) = container::solidworks_envelope(scan) {
        for (key, value) in [
            (
                cadmpeg_core::nonblank_literal!("sw_creation_time_unix"),
                envelope.creation_time.as_ref(),
            ),
            (
                cadmpeg_core::nonblank_literal!("sw_path"),
                envelope.path.as_ref(),
            ),
            (
                cadmpeg_core::nonblank_literal!("sw_name"),
                envelope.model_name.as_ref(),
            ),
        ] {
            if let Some(value) = value {
                attributes.insert(key, value.clone());
            }
        }
        if let Some(value) = active_configuration_name {
            attributes.insert(
                cadmpeg_core::nonblank_literal!("sw_configuration_name"),
                value.to_owned(),
            );
        }
        for (key, value) in &envelope.configuration_attributes {
            let name = cadmpeg_core::text::NonBlankString::new(key.to_owned())
                .ok_or_else(|| CodecError::Malformed("invalid SLDPRT configuration key".into()))?;
            attributes.insert(name, value.clone());
        }
    }
    Ok(())
}

fn append_topology_record_losses(
    stats: &crate::brep::graph::Stats,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if stats.unresolved_topology_vertices > 0 {
        losses.push(SldprtLossCode::TopologyVertexRecordUnresolved.note(format!(
            "{} referenced VERTEX record(s) lack a uniquely framed record with a verified owner class and IR-supported tolerance.",
            stats.unresolved_topology_vertices,
        )));
    }
    for (count, code, family) in [
        (
            stats.unresolved_topology_points,
            SldprtLossCode::GeometryPointRecordAmbiguous,
            "POINT",
        ),
        (
            stats.unresolved_topology_loops,
            SldprtLossCode::TopologyLoopRecordAmbiguous,
            "LOOP",
        ),
        (
            stats.unresolved_topology_fins,
            SldprtLossCode::TopologyFinRecordAmbiguous,
            "FIN",
        ),
    ] {
        if count > 0 {
            losses.push(code.note(format!(
                "{count} referenced {family} record(s) were withheld because complete records conflict and no current occurrence is selected."
            )));
        }
    }
    if stats.withheld_fin_partners > 0 {
        losses.push(SldprtLossCode::TopologyFinPartnerUnresolved.note(format!(
            "{} edge(s) with no edge record were withheld because an unwalked boundary-dummy canonical FIN lacks reciprocal partner corroboration of both ring-order endpoints or a mutual twin FIN contradicts the ring-order endpoint; no dummy enters a public face loop.",
            stats.withheld_fin_partners,
        )));
    }
}

fn build_geometry_report(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    decoded: &mut Brep,
    classification: &crate::dialect::LayerClassification,
    notes: Vec<String>,
) -> Result<DecodeBody, CodecError> {
    let mut losses = brep_losses(decoded)?;
    append_parasolid_container_losses(scan, &mut losses);
    append_swift_pmi_losses(ctx, scan, &mut losses)?;
    classification.append_losses(&mut losses);
    Ok(DecodeBody {
        transfer: cadmpeg_ir::report::decode::DecodeTransfer::full(true),
        coverage: crate::archive::coverage(scan, ctx)?,
        losses,
        notes,
        transfer_ledger: cadmpeg_ir::report::decode::TransferLedger::default(),
    })
}

/// The losses of a decoded Parasolid B-rep: its withheld and untyped content,
/// then the losses the builder charged.
pub(crate) fn brep_losses(
    decoded: &mut Brep,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut taken = decoded.take_losses()?;
    let s = &decoded.stats;
    let mut losses = Vec::new();

    if s.unknown_surface_faces > 0 || s.unknown_procedural_supports > 0 {
        let mut message = Vec::new();
        if s.unknown_surface_faces > 0 {
            message.push(format!(
                "{} face(s) rest on a support surface whose stored carrier this codec does not \
                 type; the face, its loops, and trims are emitted with an unknown-geometry \
                 surface linking to the preserved record bytes. Topology is transferred; the \
                 underlying surface shape is not.",
                s.unknown_surface_faces
            ));
        }
        if s.unknown_procedural_supports > 0 {
            message.push(format!(
                "{} untyped surface carrier(s) are retained as opaque hidden supports of exact \
                 procedural constructions.",
                s.unknown_procedural_supports
            ));
        }
        losses.push(SldprtLossCode::GeometryFaceSupportSurfaceUntyped.note(message.join(" ")));
    }
    losses.append(&mut taken);
    if s.unknown_curve_edges > 0 {
        losses.push(
            SldprtLossCode::GeometryEdgeSupportCurveUntyped.note(format!(
                "{} edge(s) reference an untyped support curve; topology references an opaque \
                 curve carrier linked to the retained partition.",
                s.unknown_curve_edges
            )),
        );
    }
    if s.tolerant_edges_without_curve > 0 {
        losses.push(
            SldprtLossCode::GeometryTolerantEdgeCurveUnread.note(format!(
                "{} tolerant edge(s) have no fin curve that decodes; the edges have topology and \
                 vertices but no curve.",
                s.tolerant_edges_without_curve
            )),
        );
    }
    if s.marker_conflict_edges > 0 {
        losses.push(SldprtLossCode::GeometryCurveMarkerConflict.note(format!(
            "{} edge(s) have no parameter range because the compact curve records of their \
             curve attribute disagree on orientation.",
            s.marker_conflict_edges
        )));
    }
    if s.ambiguous_pcurve_parameters > 0 {
        losses.push(SldprtLossCode::GeometryPcurveAmbiguous.note(format!(
            "{} pcurve(s) were withheld because more than one geometric parameter satisfies the \
             stored edge or ruling geometry; the decoder does not choose by residual order.",
            s.ambiguous_pcurve_parameters
        )));
    }
    if !s.surface_solver_capped.is_empty() {
        losses.push(
            SldprtLossCode::GeometrySurfaceSolverWorkCapped.note(format!(
                "{} coedge pcurve(s) were skipped because a NURBS surface solve exceeded the local \
             work cap SURFACE_SOLVER_LOCAL_WORK ({}): {}.",
                s.surface_solver_capped.count(),
                crate::brep::evaluation::SURFACE_SOLVER_LOCAL_WORK,
                s.surface_solver_capped,
            )),
        );
    }
    if s.off_surface_nurbs_pcurves > 0 {
        losses.push(SldprtLossCode::TopologyPcurveCarrierOffSurface.note(format!(
            "{} NURBS edge carrier(s) have vertex ranges off their bound B-spline surface; pcurve derivation is withheld because the defect is upstream of parameter-space geometry.",
            s.off_surface_nurbs_pcurves
        )));
    }
    append_topology_record_losses(s, &mut losses);
    if s.unresolved_face_colors > 0 {
        losses.push(SldprtLossCode::AppearanceFaceColorUnresolved.note(format!(
            "{} face-color binding(s) were withheld because the current face and link records do not select one consistent framed color record.",
            s.unresolved_face_colors
        )));
    }
    if s.synthetic_body_grouping {
        losses
            .push(SldprtLossCode::TopologyBodyHierarchyDerived.note(derived_note(s.derived_kind)));
    }
    Ok(losses)
}

/// The note of the derived body hierarchies, naming where their bodies take
/// their kind.
fn derived_note(kind: crate::brep::graph::DerivedKind) -> String {
    let crate::brep::graph::DerivedKind {
        agreed,
        disagree,
        absent,
    } = kind;
    match (agreed, disagree, absent) {
        (true, false, false) => {
            return "The body records do not link up with the faces; one body/region/shell hierarchy was derived, with the kind they state.".to_owned();
        }
        (false, true, false) => {
            return "The body records do not link up with the faces and state more than one kind; one body/region/shell hierarchy was derived, classified from its faces.".to_owned();
        }
        (false, false, _) => {
            return "No body record names a region; one body/region/shell hierarchy was derived."
                .to_owned();
        }
        _ => {}
    }
    let sources: Vec<&str> = [
        (
            agreed,
            "with the kind the body records state where they agree",
        ),
        (
            disagree,
            "classified from their faces where the body records state more than one kind",
        ),
        (
            absent,
            "classified from their faces where no body record names a region",
        ),
    ]
    .into_iter()
    .filter_map(|(present, text)| present.then_some(text))
    .collect();
    let (last, rest) = sources.split_last().unwrap_or((&"", &[]));
    format!(
        "The body records do not link up with the faces; body/region/shell hierarchies were derived, {}, and {last}.",
        rest.join(", ")
    )
}

/// The source metadata of a decode that projects no Parasolid geometry: the
/// outer version, the metadata the XML members of `scan` state, and the
/// active Parasolid site, which is retained undecoded.
fn unprojected_source_meta(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    classification: &crate::dialect::LayerClassification,
    retention: &mut retention::Retention,
    annotations: &mut Annotations,
    unknowns: &mut Vec<UnknownRecord>,
) -> Result<SourceMeta, CodecError> {
    let mut attributes = BTreeMap::new();
    attributes.insert(
        cadmpeg_core::nonblank_literal!("outer_version"),
        format!("0x{:08x}", scan.version),
    );
    add_solidworks_xml_metadata(scan, &mut attributes)?;

    if let Some(site) = container::select_active_parasolid_site(scan) {
        let id = site.section.native_id();
        // This route retains the body stream without projecting its geometry.
        retention.record(id.as_str(), cadmpeg_core::decode::ArenaClass::Model);
        if ctx.depth() == DecodeDepth::Geometry {
            retention.unreplayed_states(site.section);
        }
        let offset = match site.section {
            container::Section::Block(block) => u64_from_index(block.offset),
            container::Section::Compound(_) => 0,
        };
        attributes.insert(
            cadmpeg_core::nonblank_literal!("active_parasolid_block"),
            site.source_stream().as_str().to_owned(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_literal!("parasolid_schema"),
            site.header.schema.value().to_owned(),
        );
        crate::annotations::note(
            annotations,
            &id,
            site.source_stream(),
            0,
            "parasolid_stream",
            Exactness::Unknown,
        )?;
        unknowns.push(UnknownRecord::retained(
            id,
            offset,
            retained_copy(ctx, site.payload, "retain SLDPRT active site")?,
            Vec::new(),
        ));
    }

    Ok(SourceMeta::classified(
        classification.layers().clone(),
        attributes,
    ))
}

/// The document of a container decode. Its scope holds no model, so it
/// states the source metadata, the active Parasolid site, and the source
/// image, and reads no model record.
fn build_container_ir(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    classification: &crate::dialect::LayerClassification,
) -> Result<(CadIr, Annotations, Vec<UnknownRecord>, retention::Retention), CodecError> {
    let mut ir = CadIr::empty();
    ir.tolerances = cadmpeg_parasolid::precision::part_tolerances([]);
    let mut retention = retention::Retention::default();
    let mut unknowns = Vec::new();
    let mut annotations = Annotations::default();
    ir.source = Some(unprojected_source_meta(
        ctx,
        scan,
        classification,
        &mut retention,
        &mut annotations,
        &mut unknowns,
    )?);
    preserve_source_image(ctx, scan, &mut annotations, &mut unknowns)?;
    Ok((ir, annotations, unknowns, retention))
}

fn build_metadata_ir(
    ctx: &DecodeContext<'_>,
    scan: &ScannedPart<'_, '_>,
    classification: &crate::dialect::LayerClassification,
    form_padding: Option<usize>,
    admitted_entities: &mut u64,
    part: bool,
    given_up: &[GivenUpPart],
) -> Result<BuiltIr, CodecError> {
    let geometry_only = ctx.depth() == DecodeDepth::Geometry;
    let length_unit = crate::design_v11::length_unit(scan);
    let equation_managers = (!geometry_only).then(|| crate::design_v11::equation_managers(scan));
    let length_places = crate::design_v11::length_places(scan);
    let mut ir = CadIr::empty();
    ir.tolerances = cadmpeg_parasolid::precision::part_tolerances([]);
    let mut retention = retention::Retention::default();
    let mut unknowns = Vec::new();
    let mut annotations = Annotations::default();
    let mut pmi_losses = Vec::new();
    let mut history_given_up = Vec::new();
    let mut histories = crate::history::histories(
        ctx,
        scan,
        &mut annotations,
        &mut pmi_losses,
        &mut history_given_up,
    )?;
    retention.give_up(history_given_up);
    let (mut lanes, exact_profiles, mark_owners, mark_spans, configuration_maps, walked_patterns) =
        crate::resolved_features::assembly::lanes(ctx, scan, &mut annotations, &mut pmi_losses)?;
    let stored_marks = if part && !geometry_only {
        crate::rollback::stored_marks(ctx, scan, &lanes, true)?
    } else {
        crate::rollback::StoredMarks::new()
    };
    let rollback = (part && !geometry_only)
        .then(|| crate::rollback::read(scan, &mark_owners, &stored_marks, &mut pmi_losses));
    let mut supplemental_config_lanes =
        crate::resolved_features::assembly::supplemental_config_lanes(ctx, scan, &mut annotations)?;
    crate::resolved_features::classes::bind_history_classes(&mut histories, &lanes);
    crate::resolved_features::walked_patterns::enrich_circular_patterns(
        &mut histories,
        &lanes,
        &walked_patterns,
    )?;
    let linear = ir.tolerances.linear;
    pmi_losses.extend(crate::resolved_features::bindings::bind_scalar_operands(
        ctx, &histories, &mut lanes, linear,
    )?);
    crate::resolved_features::assembly::tag_mark_references(&mut lanes, &mark_spans);
    // `bind_unresolved_detached_sketch_objects` binds these lanes again and
    // reports their loss notes.
    crate::resolved_features::bindings::bind_scalar_operands(
        ctx,
        &histories,
        &mut supplemental_config_lanes,
        linear,
    )?;
    let pmi_dimensions = crate::pmi::dimensions(ctx, scan, &mut annotations, &mut pmi_losses)?;
    ir.model.pmi = crate::swift::annotations(
        ctx,
        scan,
        &mut annotations,
        None,
        &[],
        &histories,
        &mut pmi_losses,
    )?;
    let mut sketch_streams_given_up = Vec::new();
    let crate::resolved_features::sketch_projection::ProjectedSketches {
        sketches,
        entities: sketch_entities,
        constraints: sketch_constraints,
    } = crate::resolved_features::sketch_projection::sketches(
        ctx,
        scan,
        &mut annotations,
        &mut pmi_losses,
        &mut sketch_streams_given_up,
    )?;
    retention.give_up(sketch_streams_given_up);
    let mut carriers_given_up = Vec::new();
    let mut model_attributes = crate::metadata::attributes(
        ctx,
        scan,
        scan.property_reads(),
        &mut annotations,
        &mut pmi_losses,
        &mut carriers_given_up,
    )?;
    retention.give_up(carriers_given_up);
    let custom_properties = crate::history::project::custom_property_attributes(&histories)?;
    model_attributes.extend(custom_properties);
    ir.model.attributes = model_attributes;
    ir.model.sketches = sketches;
    ir.model.sketch_entities = sketch_entities;
    ir.model.sketch_constraints = sketch_constraints;
    ir.source = Some(unprojected_source_meta(
        ctx,
        scan,
        classification,
        &mut retention,
        &mut annotations,
        &mut unknowns,
    )?);
    let (parameter_histories, configuration_samples) = project_design_history(
        ctx,
        &mut ir,
        DesignHistoryInput {
            histories: &histories,
            lanes: &lanes,
            pmi_dimensions: &pmi_dimensions,
        },
        scan,
        form_padding,
        &mut pmi_losses,
    )?;
    crate::resolved_features::operations::bind_feature_operations(
        &mut ir.model.features,
        &histories,
        &lanes,
        form_padding,
    );
    let refined_lengths = crate::pmi::apply_to_parameters(
        &mut ir.model.parameters,
        &ir.model.features,
        &pmi_dimensions,
        length_unit,
        length_places,
    )?;
    crate::resolved_features::projections::bind_parameter_scalars(
        &mut ir.model.parameters,
        &ir.model.features,
        &histories,
        parameter_identity_lanes(&lanes),
    )?;
    crate::resolved_features::projections::synthesize_display_relation_parameters(
        &mut ir.model.parameters,
        &ir.model.features,
        lanes.iter().chain(supplemental_config_lanes.iter()),
    )?;
    crate::resolved_features::projections::type_display_relation_parameters(
        &mut ir.model.parameters,
        &ir.model.features,
        &lanes,
    )?;
    crate::history::configuration::convert_refined_configuration_values(&mut ir, &refined_lengths);
    crate::history::configuration::align_configuration_parameter_kinds(&mut ir);
    complete_resolved_configuration_parameter_snapshots(&mut ir)?;
    stamp_parameter_baseline(ctx, &mut ir)?;
    crate::resolved_features::profiles::bind_sketch_profiles(
        &mut ir.model.features,
        crate::resolved_features::profiles::SketchArenas {
            sketches: &mut ir.model.sketches,
            sketch_entities: &mut ir.model.sketch_entities,
            sketch_constraints: &mut ir.model.sketch_constraints,
            annotations: &mut annotations,
        },
        &ir.model.parameters,
        &histories,
        &lanes,
        &exact_profiles,
    );
    pmi_losses.extend(
        crate::resolved_features::bindings::bind_unresolved_detached_sketch_objects(
            ctx,
            &ir.model.features,
            &histories,
            &mut supplemental_config_lanes,
            linear,
        )?,
    );
    crate::resolved_features::projections::project_compact_edge_selections(
        &mut ir.model.features,
        &[],
        &supplemental_config_lanes,
    )?;
    crate::history::configuration::project_configuration_supplemental_edge_selections(
        &mut ir,
        &supplemental_config_lanes,
    )?;
    let mut plane_bindings =
        crate::resolved_features::compact_reference_planes::PlaneBindings::default();
    plane_bindings.extend(
        crate::resolved_features::profiles::project_compact_sketch_profiles(
            ctx,
            &mut ir.model.features,
            &mut ir.model.sketches,
            &mut ir.model.sketch_entities,
            &histories,
            &lanes,
            &mut pmi_losses,
        )?,
    );
    // Marker-backed sketches can originate in either lane family. Their
    // geometry and constraints must use the same complete lane set.
    let base_lane_count = lanes.len();
    lanes.extend(supplemental_config_lanes);
    let all_lanes = lanes;
    let lanes = &all_lanes[..base_lane_count];
    let sketch_lanes = all_lanes.as_slice();
    crate::resolved_features::markers::report_listed_curve_relation_drops(
        sketch_lanes,
        &histories,
        &mut pmi_losses,
    );
    let (spatial_sketches, spatial_sketch_entities) =
        crate::resolved_features::markers::spatial_sketches(
            &mut ir.model.features,
            &histories,
            sketch_lanes,
        );
    ir.model.spatial_sketches = spatial_sketches;
    ir.model.spatial_sketch_entities = spatial_sketch_entities;
    let mut held_handles = crate::resolved_features::profiles::HeldMarkerGeometry::default();
    plane_bindings.extend(
        crate::resolved_features::profiles::project_marker_backed_sketches(
            ctx,
            &mut ir.model.features,
            &mut ir.model.sketches,
            crate::resolved_features::profiles::MarkerSketchEntities {
                projected: &mut ir.model.sketch_entities,
                held: &mut held_handles,
            },
            crate::resolved_features::profiles::MarkerSources {
                histories: &histories,
                lanes: sketch_lanes,
                solid: &crate::resolved_features::stream_readings::SolidEdges::default(),
            },
            &mut pmi_losses,
        )?,
    );
    crate::resolved_features::profiles::project_sketch_block_profiles(
        &mut ir.model.features,
        &mut ir.model.sketches,
        &mut ir.model.sketch_entities,
        &histories,
        sketch_lanes,
    );
    crate::history::bind::bind_unique_sketch_feature(
        &mut ir.model.features,
        &ir.model.sketches,
        &histories,
    );
    crate::resolved_features::component_paths::project_dissected_sketches(
        &mut ir.model.features,
        &ir.model.sketches,
        &histories,
    );
    crate::resolved_features::axes::bind_profile_revolution_axes(
        &mut ir.model.features,
        &histories,
        lanes,
        &ir.model.sketches,
        &ir.geometry.surfaces,
    );
    crate::resolved_features::bindings::bind_pattern_inputs(
        &mut ir.model.features,
        &histories,
        lanes,
    )?;
    crate::resolved_features::bindings::bind_sweep_profile_inputs(&mut ir.model.features);
    crate::resolved_features::dimensions::project_dimensioned_sketch_geometry(
        &mut ir.model.sketch_entities,
        &ir.model.sketches,
        &ir.geometry.surfaces,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::relation_geometry::project_spatial_relation_bindings(
        &mut ir.model.spatial_sketch_constraints,
        &mut ir.model.spatial_sketch_entities,
        &ir.model.spatial_sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    );
    let mut relation_points =
        crate::resolved_features::relation_geometry::project_relation_point_geometry(
            &mut ir.model.sketch_entities,
            &ir.model.sketches,
            &ir.model.features,
            sketch_lanes,
            &crate::resolved_features::stream_readings::SolidEdges::default(),
        );
    crate::resolved_features::dimensions::project_relation_point_dimensioned_circles(
        &mut ir.model.sketch_entities,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::relation_geometry::project_relation_solved_line_geometry(
        &mut ir.model.sketch_entities,
        &ir.model.sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::relation_geometry::project_relation_solved_point_geometry(
        ctx,
        &mut ir.model.sketch_entities,
        &ir.model.sketches,
        &ir.model.features,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::relation_geometry::project_relation_bindings(
        ctx,
        &mut ir.model.sketch_constraints,
        &ir.model.sketches,
        &ir.model.features,
        &ir.model.sketch_entities,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::holes::project_profiled_hole_constructions(
        ctx,
        &mut ir.model.features,
        &ir.model.sketch_entities,
        &histories,
        lanes,
    )?;
    crate::resolved_features::holes::project_hole_position_sketches(
        &mut ir.model.features,
        &ir.model.sketches,
        &ir.model.sketch_entities,
        &histories,
        lanes,
    )?;
    crate::resolved_features::holes::project_spatial_hole_position_sketches(
        &mut ir.model.features,
        &ir.model.spatial_sketches,
        &ir.model.spatial_sketch_entities,
        &ir.geometry.surfaces,
        &histories,
        lanes,
    );
    crate::resolved_features::holes::project_topological_hole_constructions(
        &mut ir.model.features,
        &crate::resolved_features::holes::HoleTopology {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
    )?;
    crate::resolved_features::holes::project_hole_axes(
        ctx,
        &mut ir.model.features,
        &ir.model.sketch_entities,
        &crate::resolved_features::holes::HoleTopology {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
        &histories,
        lanes,
    )?;
    crate::resolved_features::holes::project_hole_topology_axes(
        ctx,
        &mut ir.model.features,
        &crate::resolved_features::holes::HoleTopology {
            surfaces: &ir.geometry.surfaces,
            faces: &ir.geometry.faces,
            loops: &ir.geometry.loops,
            coedges: &ir.geometry.coedges,
            edges: &ir.geometry.edges,
            vertices: &ir.geometry.vertices,
            points: &ir.geometry.points,
        },
    )?;
    crate::resolved_features::holes::project_bore_backed_position_sketches(
        &mut ir.model.features,
        &mut ir.model.sketches,
        &mut ir.model.sketch_entities,
        &ir.geometry.surfaces,
        &histories,
        lanes,
    );
    let crate::resolved_features::profiles::Finalized {
        unbound_readings,
        outside_profile,
    } = crate::resolved_features::profiles::finalize_unread_marker_entities(
        &mut ir.model.sketch_entities,
        held_handles,
        &mut pmi_losses,
    );
    crate::resolved_features::relation_geometry::project_relation_bindings(
        ctx,
        &mut ir.model.sketch_constraints,
        &ir.model.sketches,
        &ir.model.features,
        &ir.model.sketch_entities,
        &ir.model.parameters,
        sketch_lanes,
    )?;
    crate::resolved_features::projections::project_unbound_cosmetic_thread_faces(
        ctx,
        &mut ir.model.features,
        &histories,
        lanes,
        &ir.geometry.faces,
        &ir.geometry.surfaces,
    )?;
    crate::resolved_features::projections::project_unbound_offset_plane_faces(
        &mut ir.model.features,
        &ir.geometry.faces,
        &ir.geometry.surfaces,
    );
    sync_active_configuration_resolutions(&mut ir)?;
    crate::resolved_features::sweeps::bind(
        &mut ir.model.features,
        &histories,
        sketch_lanes,
        crate::resolved_features::sweeps::Geometry {
            sketches: &ir.model.sketches,
            entities: &mut ir.model.sketch_entities,
            spatial_entities: &mut ir.model.spatial_sketch_entities,
        },
        &mut pmi_losses,
    );
    crate::resolved_features::lofts::bind_guides(
        &mut ir.model.features,
        &[],
        &histories,
        sketch_lanes,
        &mut pmi_losses,
    );
    crate::history::bind::bind_bound_sketch_profiles(&mut ir.model.features, &ir.model.sketches);
    crate::history::bind::order_features_for_regeneration(ctx, &mut ir.model.features)?;
    let (configuration_losses, configuration_points) =
        crate::history::configuration::project_configuration_sketch_states(
            ctx,
            &mut ir,
            &histories,
            lanes,
            &exact_profiles,
            &mut annotations,
            &mut plane_bindings,
        )?;
    pmi_losses.extend(configuration_losses);
    relation_points.extend(configuration_points);
    pmi_losses.extend(relation_points.into_notes());
    crate::resolved_features::stream_readings::note_stream_readings(
        &ir.model,
        &unbound_readings,
        &mut pmi_losses,
    );
    crate::history::configuration::inherit_configuration_reference_plane_states(ctx, &mut ir)?;
    crate::resolved_features::walked_patterns::bind_seeds(
        &mut ir,
        &histories,
        lanes,
        &walked_patterns,
        &mut pmi_losses,
    );
    crate::history::bind::order_model_features_for_regeneration(ctx, &mut ir)?;
    stamp_feature_baseline(ctx, &mut ir)?;
    let (display_sections, _) = collect_display_sections(ctx, scan)?;
    let eligible = BTreeSet::new();
    let push = push_display_meshes(
        ctx,
        scan,
        display_sections,
        &mut ir,
        &mut annotations,
        &mut unknowns,
        &eligible,
    )?;
    for unresolved in push.unresolved {
        let hex = unresolved
            .packed_hex
            .as_deref()
            .map_or(String::new(), |hex| format!(" packed_hex={hex}"));
        let message = format!(
            "unresolved appearance binding: owner_class={} identity={} appearance_index={} reason={} source_offset={}{hex}",
            unresolved.owner_class,
            unresolved.identity,
            unresolved.appearance_index,
            unresolved.reason,
            unresolved.source_offset,
        );
        pmi_losses.push(SldprtLossCode::AppearanceAssignmentUnresolved.note(message));
        retain_unresolved_appearance(&mut ir, &unresolved);
    }
    let _assigned = crate::tessellation::assign_persistent_owners(
        &mut ir,
        &[],
        &push.persistent_face_bindings,
        &HashSet::new(),
    );
    let mut owner_losses = Vec::new();
    let _assigned_unique = crate::tessellation::assign_unique_surface_owners(
        ctx,
        &mut ir,
        &HashSet::new(),
        &mut owner_losses,
    )?;
    pmi_losses.append(&mut owner_losses);
    if push.mesh_count > 0 {
        pmi_losses.push(
            SldprtLossCode::TessellationDisplayWithoutGeometry.note(format!(
                "{} DisplayLists tessellation mesh(es) transferred without B-rep geometry; ownership is unresolved and geometry_transferred is false.",
                push.mesh_count
            )),
        );
    }
    let native = crate::native::SldprtNative {
        feature_histories: histories,
        feature_input_lanes: all_lanes,
        pmi_dimensions,
    };
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        admitted_entities,
        "admit SLDPRT entities",
    )?;
    native.store(
        ctx,
        ir.native.namespace_mut(cadmpeg_ir::codec_id!("sldprt")),
    )?;
    bind_active_configuration_partition(&mut ir);
    mark_active_configuration(&mut ir);
    crate::resolved_features::projections::note_blend_edge_generators(
        &ir.model.features,
        &native.feature_input_lanes,
        &native.feature_histories,
        &crate::resolved_features::side_generators::SideGenerators::derive(
            &ir.model,
            &native.feature_histories,
            &native.feature_input_lanes,
        ),
        &mut pmi_losses,
    );
    preserve_source_image(ctx, scan, &mut annotations, &mut unknowns)?;
    if geometry_only {
        if part {
            crate::design_v11::state_current_model(
                ctx,
                &mut ir,
                &native.feature_histories,
                length_unit,
                Vec::new(),
            )?;
        }
        finish_geometry_only(&mut ir, &mut retention);
        return Ok((ir, annotations, unknowns, retention, pmi_losses));
    }
    if let (Some(rollback), Some(equations)) = (rollback, equation_managers) {
        let bodies = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect();
        let given_up_configurations =
            configurations_given_up(&ir, scan, &partitions_given_up(given_up));
        let projection = project_design(
            ctx,
            &mut ir,
            crate::design_v11::Part {
                histories: &native.feature_histories,
                parameter_histories: &parameter_histories,
                configuration_samples: &configuration_samples,
                lanes: &native.feature_input_lanes,
                configuration_maps: &configuration_maps,
                bodies,
                persistent: crate::design_v11::Persistent {
                    faces: &[],
                    bodies: &[],
                },
                length: length_unit,
                equations,
                length_places,
                rollback,
                outside_profile: &outside_profile,
                given_up_configurations: &given_up_configurations,
                scan: Some(scan),
                marks: &stored_marks,
            },
            &mut pmi_losses,
        )?;
        finish_design_projection(
            ctx,
            &mut ir,
            &mut annotations,
            &mut unknowns,
            projection,
            &mut pmi_losses,
        )?;
    }
    stamp_configuration_baseline(ctx, &mut ir)?;
    snapshot_active_configuration(&mut ir);
    pmi_losses.extend(plane_bindings.note(&ir.model.sketches));
    pmi_losses.extend(
        crate::resolved_features::axes::revolution_axis_off_profile_plane_note(
            &ir.model.features,
            ir.model.configurations.iter().flat_map(|configuration| {
                configuration
                    .feature_states
                    .iter()
                    .map(|(id, state)| (id, &state.definition))
            }),
            &ir.model.sketches,
        ),
    );
    // Sort arenas for the order-sensitive loss scans that follow.
    ir.finalize();
    stamp_sketch_baseline(ctx, &mut ir, &native.feature_input_lanes)?;
    Ok((ir, annotations, unknowns, retention, pmi_losses))
}

#[derive(Clone, Copy)]
struct DesignHistoryInput<'a> {
    histories: &'a [crate::records::FeatureHistory],
    lanes: &'a [crate::records::FeatureInputLane],
    pmi_dimensions: &'a [crate::records::PmiDimension],
}

fn project_design_history(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: DesignHistoryInput<'_>,
    scan: &ContainerScan,
    form_padding: Option<usize>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<
    (
        Vec<crate::records::FeatureHistory>,
        crate::history::configuration::ConfigurationSamples,
    ),
    cadmpeg_core::CodecError,
> {
    let DesignHistoryInput {
        histories,
        lanes,
        pmi_dimensions,
    } = input;
    let length_unit = crate::design_v11::length_unit(scan);
    let mut semantic_projection = histories.to_vec();
    let scene_feature_classes = crate::tessellation::scene_feature_classes(scan);
    crate::history::enrich_scene_classes(&mut semantic_projection, &scene_feature_classes);
    losses.extend(crate::history::configuration::enrich_history_semantic(
        ctx,
        &mut semantic_projection,
        lanes,
        pmi_dimensions,
        crate::history::configuration::HistoryEnrichment::Read,
        length_unit,
    )?);
    ir.model.semantic_annotations =
        crate::history::project::project_semantic_notes(&semantic_projection)?;
    crate::history::project::project_feature_model(&semantic_projection)?
        .install(&mut ir.model, losses)?;
    crate::resolved_features::bindings::bind_pattern_inputs(
        &mut ir.model.features,
        &semantic_projection,
        lanes,
    )?;
    crate::history::configuration::project_compact_and_generated(
        ctx,
        &mut ir.model.features,
        &semantic_projection,
        lanes,
    )?;
    ir.model.configurations =
        crate::history::project::project_configurations(&semantic_projection)?;
    let mut parameter_projection = histories.to_vec();
    crate::resolved_features::direct_edits::enrich_history_move_face_translations(
        &mut parameter_projection,
        lanes,
    );
    let configurations = ir
        .model
        .configurations
        .iter()
        .map(|configuration| (configuration.name.as_deref(), configuration.source_index))
        .collect::<Vec<_>>();
    if let Some(active) = active_configuration_position(ir.source.as_ref(), &configurations) {
        if let Some((_, lane)) = crate::history::configuration::configuration_lane_assignments(
            &ir.model.configurations,
            lanes,
        )
        .into_iter()
        .find(|(configuration, _)| *configuration == active)
        {
            crate::history::configuration::enrich_history_parameters_values_only(
                &mut parameter_projection,
                &lanes[lane..=lane],
            );
        }
    }
    crate::history::configuration::enrich_history_parameters_values_only(
        &mut parameter_projection,
        lanes,
    );
    crate::resolved_features::holes::
        enrich_history_cosmetic_thread_diameters_without_hole_constructions(&mut parameter_projection, lanes, |_, _| {})?;
    crate::pmi::enrich_history_parameters(&mut parameter_projection, pmi_dimensions);
    ir.model.parameters =
        crate::history::parameters::project_parameters(ctx, &parameter_projection)?;
    let projection = crate::history::configuration::project_configuration_design_states(
        ctx,
        ir,
        histories,
        lanes,
        pmi_dimensions,
        form_padding,
        length_unit,
    )?;
    if projection.unprojected > 0 {
        losses.push(
            crate::history::configuration::configuration_projection_capped_loss(
                projection.unprojected,
                crate::history::configuration::configuration_projection_work_limit(
                    ir.model.configurations.len(),
                    histories,
                ),
            ),
        );
    }
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_feature_local_sha256"),
            crate::history::hash::feature_hash(ctx, &ir.model)?,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_native_history_sha256"),
            crate::history::hash::history_hash(ctx, histories)?,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_native_configuration_sha256"),
            crate::history::hash::native_configuration_hash(ctx, histories)?,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_parameter_local_sha256"),
            crate::history::hash::parameter_hash(ctx, &ir.model.parameters)?,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_native_parameter_sha256"),
            crate::history::hash::native_parameter_hash(ctx, histories)?,
        );
    }

    if !projection.unmatched.is_empty() {
        losses.push(
            crate::loss::SldprtLossCode::DesignConfigurationParameterUnread.note(format!(
                "{} lane dimensions have no identity in the combined parameter roster: {}",
                projection.unmatched.count(),
                projection.unmatched,
            )),
        );
    }
    Ok((parameter_projection, projection.observed))
}

fn parameter_identity_lanes(
    lanes: &[crate::records::FeatureInputLane],
) -> Vec<&crate::records::FeatureInputLane> {
    let eligible = || {
        lanes
            .iter()
            .filter(|lane| !crate::resolved_features::assembly::is_supplemental_config_lane(lane))
    };
    let has_global = eligible().any(|lane| lane.configuration.is_none());
    let single_scoped = !has_global && eligible().count() == 1;
    let mut selected = Vec::new();
    for lane in eligible() {
        if (has_global && lane.configuration.is_none())
            || (single_scoped && lane.configuration.is_some())
        {
            selected.push(lane);
        }
    }
    selected
}

fn stamp_parameter_baseline(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    let hash = crate::history::hash::parameter_hash(ctx, &ir.model.parameters)?;
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_parameter_local_sha256"),
            hash,
        );
    }
    Ok(())
}

fn complete_resolved_configuration_parameter_snapshots(ir: &mut CadIr) -> Result<(), CodecError> {
    for configuration in &mut ir.model.configurations {
        if configuration.parameter_values.is_empty() && configuration.feature_states.is_empty() {
            continue;
        }
        for parameter in &ir.model.parameters {
            let Some(value) = parameter.value.as_ref() else {
                continue;
            };
            if !parameter.dependencies.is_empty()
                || configuration.parameter_values.contains_key(&parameter.id)
            {
                continue;
            }
            let id = cadmpeg_ir::features::ParameterId::mint(parameter.id.as_str().to_owned())
                .map_err(CodecError::malformed)?;
            let value = value.clone();
            configuration.parameter_values.insert(id, value);
        }
    }
    Ok(())
}

fn mark_active_configuration(ir: &mut CadIr) {
    let configurations = ir
        .model
        .configurations
        .iter()
        .map(|configuration| (configuration.name.as_deref(), configuration.source_index))
        .collect::<Vec<_>>();
    let selected = active_configuration_position(ir.source.as_ref(), &configurations);
    for (position, configuration) in ir.model.configurations.iter_mut().enumerate() {
        configuration.active = selected == Some(position);
    }
}

/// The position of the active configuration among `configurations`, each
/// given by its name and partition index, as the document's active
/// configuration name, else its active Parasolid block, selects it. A lone
/// configuration is active unless the active partition is unresolved; where
/// the active block names no configuration, only a lone one without an index.
pub(crate) fn active_configuration_position(
    source: Option<&cadmpeg_ir::document::SourceMeta>,
    configurations: &[(Option<&str>, Option<u32>)],
) -> Option<usize> {
    let attribute = |key: &str| source.and_then(|source| source.attributes.get(key));
    let active_name = attribute("sw_configuration_name").map(String::as_str);
    let active_index = attribute("active_parasolid_block")
        .and_then(|section| crate::container::configuration_index(section));
    let unique = |matches: &mut dyn Iterator<Item = usize>| {
        matches.next().filter(|_| matches.next().is_none())
    };
    if let Some(name) = active_name {
        return unique(
            &mut configurations
                .iter()
                .enumerate()
                .filter(|(_, (candidate, _))| *candidate == Some(name))
                .map(|(position, _)| position),
        );
    }
    if let Some(index) = active_index {
        let index = u32::try_from(index).ok()?;
        return unique(
            &mut configurations
                .iter()
                .enumerate()
                .filter(|(_, (_, candidate))| *candidate == Some(index))
                .map(|(position, _)| position),
        )
        .or_else(|| matches!(configurations, [(_, None)]).then_some(0));
    }
    if attribute("sldprt_active_partition_unresolved").map(String::as_str) == Some("true") {
        return None;
    }
    (configurations.len() == 1).then_some(0)
}

/// The design state the decoder states for an active configuration whose
/// native records state none: the value of every valued parameter and the
/// state of every feature of the model.
pub(crate) struct ModelSnapshot {
    pub(crate) parameter_values: BTreeMap<
        cadmpeg_ir::features::ParameterId,
        cadmpeg_ir::features::parameters::ParameterValue,
    >,
    pub(crate) feature_states: BTreeMap<
        cadmpeg_ir::features::FeatureId,
        cadmpeg_ir::features::parameters::ConfigurationFeatureState,
    >,
}

pub(crate) fn model_snapshot(model: &cadmpeg_ir::document::Model) -> ModelSnapshot {
    ModelSnapshot {
        parameter_values: model
            .parameters
            .iter()
            .filter_map(|parameter| Some((parameter.id.clone(), parameter.value.clone()?)))
            .collect(),
        feature_states: model
            .features
            .iter()
            .map(|feature| (feature.id.clone(), feature.configuration_state()))
            .collect(),
    }
}

fn configuration_to_snapshot(model: &cadmpeg_ir::document::Model) -> Option<usize> {
    let mut active = model
        .configurations
        .iter()
        .enumerate()
        .filter(|(_, configuration)| configuration.active)
        .map(|(index, _)| index);
    let configuration_index = active.next()?;
    if active.next().is_some() {
        return None;
    }
    let configuration = &model.configurations[configuration_index];
    (configuration.parameter_values.is_empty() && configuration.feature_states.is_empty())
        .then_some(configuration_index)
}

fn snapshot_active_configuration(ir: &mut CadIr) {
    let Some(configuration_index) = configuration_to_snapshot(&ir.model) else {
        return;
    };
    let snapshot = model_snapshot(&ir.model);
    let configuration = &mut ir.model.configurations[configuration_index];
    configuration.parameter_values = snapshot.parameter_values;
    configuration.feature_states = snapshot.feature_states;
    note_configuration_snapshot(ir, configuration_index);
}

fn note_configuration_snapshot(ir: &mut CadIr, configuration_index: usize) {
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_configuration_snapshot_synthesized"),
            ir.model.configurations[configuration_index]
                .id
                .as_str()
                .to_owned(),
        );
    }
}

fn finish_geometry_only(ir: &mut CadIr, retention: &mut retention::Retention) {
    if let Some(configuration_index) = configuration_to_snapshot(&ir.model) {
        note_configuration_snapshot(ir, configuration_index);
    }
    if ir.populated_arena(ArenaClass::Design).is_some() {
        retention.undelivered_embedded_design();
    }
    ir.model.drop_omitted_arenas();
}

fn sync_active_configuration_resolutions(ir: &mut CadIr) -> Result<(), cadmpeg_core::CodecError> {
    let mut active = ir
        .model
        .configurations
        .iter()
        .enumerate()
        .filter(|(_, configuration)| configuration.active)
        .map(|(index, _)| index);
    let Some(configuration_index) = active.next() else {
        return Ok(());
    };
    if active.next().is_some() {
        return Ok(());
    }
    let (features, configurations) = (&ir.model.features, &mut ir.model.configurations);
    let configuration = &mut configurations[configuration_index];
    for feature in features
        .iter()
        .filter(|feature| feature.suppressed != Some(true))
    {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Hole {
                placements: resolved_placements,
                shape: resolved_shape,
                extent: resolved_extent,
                bottom: resolved_bottom,
                taper_angle: resolved_taper_angle,
                ..
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        let Some(state) = configuration.feature_states.get_mut(&feature.id) else {
            continue;
        };
        if state.evaluation.is_suppressed() {
            continue;
        }
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Hole {
                placements,
                shape,
                extent,
                bottom,
                taper_angle,
                ..
            },
        ) = &mut state.definition
        else {
            continue;
        };
        let copied_placements = if placements.is_none() {
            resolved_placements.as_deref().map(<[_]>::to_vec)
        } else {
            None
        };
        let incomplete = shape.diameter().is_none()
            || extent.as_ref().is_none_or(|extent| {
                matches!(
                    extent,
                    cadmpeg_ir::features::extents::LinearTermination::Unresolved {}
                )
            })
            || matches!(
                shape.construction(),
                cadmpeg_ir::features::holes::HoleConstruction::Form { kind, .. }
                    if kind.is_unresolved()
            );
        let resolved_construction = resolved_shape.construction();
        let resolved_diameter = resolved_shape.diameter();
        let resolved_complete = resolved_diameter.is_some()
            && resolved_extent.as_ref().is_some_and(|extent| {
                !matches!(
                    extent,
                    cadmpeg_ir::features::extents::LinearTermination::Unresolved {}
                )
            })
            && !matches!(
                resolved_construction,
                cadmpeg_ir::features::holes::HoleConstruction::Form {
                    kind: cadmpeg_ir::features::holes::HoleKind::Unresolved(_)
                        | cadmpeg_ir::features::holes::HoleKind::PartialCounterbore(..)
                        | cadmpeg_ir::features::holes::HoleKind::PartialCountersink(..),
                    ..
                }
            );
        let apply_resolution = incomplete && resolved_complete;
        let mut replacement = if apply_resolution
            && !matches!(
                (shape.construction(), resolved_construction),
                (
                    cadmpeg_ir::features::holes::HoleConstruction::Form { .. },
                    cadmpeg_ir::features::holes::HoleConstruction::Form { .. }
                )
            ) {
            Some(resolved_construction.clone())
        } else {
            None
        };
        let copied_extent = if apply_resolution {
            resolved_extent.clone()
        } else {
            None
        };
        if let Some(copied_placements) = copied_placements {
            *placements = Some(copied_placements);
        }
        if apply_resolution {
            shape
                .try_edit(|construction, _, diameter| {
                    if let Some(replacement) = replacement.take() {
                        *construction = replacement;
                    } else if let (
                        cadmpeg_ir::features::holes::HoleConstruction::Form { kind, .. },
                        cadmpeg_ir::features::holes::HoleConstruction::Form {
                            kind: resolved_kind,
                            ..
                        },
                    ) = (construction, resolved_construction)
                    {
                        *kind = *resolved_kind;
                    }
                    *diameter = resolved_diameter;
                })
                .map_err(cadmpeg_core::CodecError::malformed)?;
            *extent = copied_extent;
            *bottom = *resolved_bottom;
            *taper_angle = *resolved_taper_angle;
        }
    }
    let (features, configurations) = (&ir.model.features, &mut ir.model.configurations);
    let configuration = &mut configurations[configuration_index];
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::CosmeticThread {
                face: resolved_face,
                diameter: resolved_diameter,
                extent: resolved_extent,
                ..
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        let complete = match resolved_face {
            cadmpeg_ir::features::selections::FaceSelection::Faces(selected)
            | cadmpeg_ir::features::selections::FaceSelection::Resolved {
                faces: selected, ..
            } => !selected.is_empty(),
            _ => false,
        };
        if !complete {
            continue;
        }
        let Some(state) = configuration.feature_states.get_mut(&feature.id) else {
            continue;
        };
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::CosmeticThread {
                face,
                diameter,
                extent,
                ..
            },
        ) = &mut state.definition
        else {
            continue;
        };
        if diameter == resolved_diameter
            && extent == resolved_extent
            && matches!(
                face,
                cadmpeg_ir::features::selections::FaceSelection::Unresolved
                    | cadmpeg_ir::features::selections::FaceSelection::Native(_)
            )
        {
            *face = resolved_face.clone();
        }
    }
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::DatumOffsetPlane {
                reference:
                    Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face {
                        face:
                            resolved_face @ cadmpeg_ir::features::selections::FaceSelection::Faces(
                                selected,
                            ),
                    }),
                distance: resolved_distance,
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        if selected.is_empty() {
            continue;
        }
        let Some(state) = configuration.feature_states.get_mut(&feature.id) else {
            continue;
        };
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::DatumOffsetPlane {
                reference:
                    reference @ Some(cadmpeg_ir::features::datums::DatumPlaneReference::ResolvedPlane {
                        ..
                    }),
                distance,
            },
        ) = &mut state.definition
        else {
            continue;
        };
        if distance == resolved_distance {
            *reference = Some(cadmpeg_ir::features::datums::DatumPlaneReference::Face {
                face: resolved_face.clone(),
            });
        }
    }
    for feature in features {
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Pattern {
                seeds: resolved_seeds,
                pattern: resolved_pattern,
            },
        ) = feature.evaluation.definition()
        else {
            continue;
        };
        if !matches!(
            resolved_pattern.definition(),
            cadmpeg_ir::features::patterns::PatternTransform::Mirror { .. }
        ) {
            continue;
        }
        let Some(state) = configuration.feature_states.get_mut(&feature.id) else {
            continue;
        };
        let cadmpeg_ir::features::FeatureDefinition::Operation(
            cadmpeg_ir::features::FeatureOperation::Pattern { seeds, pattern },
        ) = &mut state.definition
        else {
            continue;
        };
        if seeds == resolved_seeds && pattern.is_unresolved() {
            *pattern = resolved_pattern.clone();
        }
    }

    Ok(())
}

fn stamp_feature_baseline(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    let hash = crate::history::hash::feature_hash(ctx, &ir.model)?;
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_feature_local_sha256"),
            hash,
        );
    }
    Ok(())
}

fn assign_configuration_bodies(
    ir: &mut CadIr,
    configuration_bodies: Vec<(usize, Vec<cadmpeg_ir::ids::BodyId>)>,
    scan: Option<&ContainerScan<'_>>,
) -> Result<(), CodecError> {
    let mut partition_map = BTreeMap::<u32, Vec<cadmpeg_ir::ids::BodyId>>::new();
    for (index, bodies) in configuration_bodies {
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let merged = partition_map.entry(index).or_default();
        for body in bodies {
            if !merged.contains(&body) {
                merged.push(body);
            }
        }
    }

    if let Some(scan) = scan.filter(|scan| container::has_manifest_configuration_rows(scan)) {
        for configuration in &mut ir.model.configurations {
            let index = configuration
                .name
                .as_deref()
                .and_then(
                    |name| match container::manifest_configuration_index(scan, name) {
                        container::ManifestConfigurationIndex::Resolved(index) => Some(index),
                        container::ManifestConfigurationIndex::Absent
                        | container::ManifestConfigurationIndex::Unresolved => None,
                    },
                )
                .and_then(|index| u32::try_from(index).ok())
                .filter(|index| partition_map.contains_key(index));
            configuration.source_index = index;
            configuration.bodies = None;
        }
    }
    let mut source_counts = BTreeMap::<u32, usize>::new();
    for source_index in ir
        .model
        .configurations
        .iter()
        .filter_map(|configuration| configuration.source_index)
    {
        if let Some(count) = source_counts.get_mut(&source_index) {
            *count += 1;
        } else {
            source_counts.insert(source_index, 1);
        }
    }
    for configuration in &mut ir.model.configurations {
        let Some(source_index) = configuration.source_index else {
            continue;
        };
        if source_counts.get(&source_index) == Some(&1) {
            // A native record without a decoded partition keeps its body
            // membership unresolved instead of resolving to an empty set.
            if let Some(bodies) = partition_map.remove(&source_index) {
                configuration.bodies = Some(
                    cadmpeg_ir::features::selections::DistinctMembers::try_from(bodies)?,
                );
            }
        }
    }
    if !scan.is_some_and(container::has_manifest_configuration_rows) {
        if let Some((active_index, position)) = bind_active_configuration_partition(ir) {
            if let Some(bodies) = partition_map.remove(&active_index) {
                ir.model.configurations[position].bodies = Some(
                    cadmpeg_ir::features::selections::DistinctMembers::try_from(bodies)?,
                );
            }
        }
    }
    for (source_index, bodies) in partition_map {
        let name = scan
            .and_then(|scan| {
                usize::try_from(source_index)
                    .ok()
                    .and_then(|index| container::manifest_configuration_name(scan, index))
            })
            .filter(|_| !source_counts.contains_key(&source_index))
            .map_or_else(|| format!("Config-{source_index}"), str::to_owned);
        let ordinal = match ir
            .model
            .configurations
            .iter()
            .map(|configuration| configuration.ordinal)
            .max()
        {
            Some(highest) => highest.checked_add(1).ok_or_else(|| {
                CodecError::malformed("SLDPRT partition configuration ordinal overflows")
            })?,
            None => 0,
        };
        ir.model
            .configurations
            .push(cadmpeg_ir::features::parameters::DesignConfiguration {
                id: cadmpeg_ir::features::ConfigurationId::compose(
                    &cadmpeg_ir::identity_namespace!("sldprt", "model", "configuration"),
                    cadmpeg_ir::identity_key!("partition:").then(source_index),
                ),
                ordinal,
                active: false,
                source_index: Some(source_index),
                name: name.into(),
                material: None,
                properties: std::collections::BTreeMap::new(),
                bodies: Some(cadmpeg_ir::features::selections::DistinctMembers::try_from(
                    bodies,
                )?),
                parameter_values: std::collections::BTreeMap::new(),
                parameter_overrides: BTreeMap::new(),
                feature_states: std::collections::BTreeMap::new(),
                native_ref: None,
            });
    }
    Ok(())
}

/// Bind the active partition to the configuration the document selects as
/// active, by its name or as the lone configuration without an index, when
/// no configuration holds that partition, without inferring body membership.
fn bind_active_configuration_partition(ir: &mut CadIr) -> Option<(u32, usize)> {
    let active_index = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("active_parasolid_block"))
        .and_then(|section| crate::container::configuration_index(section))
        .and_then(|index| u32::try_from(index).ok())?;
    if ir
        .model
        .configurations
        .iter()
        .any(|configuration| configuration.source_index == Some(active_index))
    {
        return None;
    }
    let selectors = ir
        .model
        .configurations
        .iter()
        .map(|configuration| (configuration.name.as_deref(), configuration.source_index))
        .collect::<Vec<_>>();
    let position = active_configuration_position(ir.source.as_ref(), &selectors)?;
    if ir.model.configurations[position].source_index.is_some() {
        return None;
    }

    // The container's active block and the selected configuration establish
    // the partition identity even when that block yielded no decoded body
    // list. Body membership remains unresolved until a decoded partition
    // supplies its body identities.
    ir.model.configurations[position].source_index = Some(active_index);
    Some((active_index, position))
}

fn stamp_configuration_baseline(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    let hash = crate::history::hash::configuration_hash(ctx, &ir.model.configurations)?;
    let parameter_value_hash =
        crate::history::hash::configuration_parameter_value_hash(ctx, &ir.model.configurations)?;
    let feature_state_hash =
        crate::history::hash::configuration_feature_state_hash(ctx, &ir.model.configurations)?;
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_configuration_local_sha256"),
            hash,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_configuration_parameter_values_local_sha256"),
            parameter_value_hash,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_configuration_feature_states_local_sha256"),
            feature_state_hash,
        );
    }
    Ok(())
}

/// Record the sketch baselines the write path compares against.
///
/// Neutral sketch and constraint digests use `_local_sha256` (projected
/// geometry through libm). `sldprt_native_sketch_sha256` has no suffix: it
/// digests lane fields that are strings, integers, or verbatim `f64` bit
/// patterns from the payload.
fn stamp_sketch_baseline(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    lanes: &[crate::records::FeatureInputLane],
) -> Result<(), CodecError> {
    let neutral_hash = crate::resolved_features::hashes::sketch_hash(ctx, ir)?;
    let constraint_hash = crate::resolved_features::hashes::constraint_hash(ctx, ir)?;
    let native_hash = crate::resolved_features::hashes::lane_hash(ctx, lanes)?;
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_sketch_local_sha256"),
            neutral_hash,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_native_sketch_sha256"),
            native_hash,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("sldprt_neutral_sketch_constraint_local_sha256"),
            constraint_hash,
        );
    }
    Ok(())
}

/// Record the B-rep partition, metadata object and PMI baselines the write
/// path compares against; see [`brep_local_sha256`].
pub(crate) fn stamp_local_digests(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    ir.finalize();
    let brep_hash = brep_local_sha256_in_place(ctx, ir)?;
    let tolerance_hash = crate::writer::linear_tolerance_local_sha256(ir)?;
    if let Some(source) = &mut ir.source {
        source.attributes.insert(
            cadmpeg_core::nonblank_literal!("brep_local_sha256"),
            brep_hash,
        );
        source.attributes.insert(
            cadmpeg_core::nonblank_const!(crate::writer::LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE),
            tolerance_hash,
        );
    }
    let has_swobjects_semantics = ir.model.attributes.iter().any(|attribute| {
        attribute.id.as_str().starts_with("sldprt:metadata:")
            && !crate::metadata::is_saved_property_attribute(attribute)
    }) || ir
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.schema.as_deref() == Some("moVisualProperties_c"));
    if has_swobjects_semantics {
        match (
            crate::writer::swobjects_local_sha256(ctx, ir),
            crate::writer::swobjects_material_local_sha256(ctx, ir),
        ) {
            (Ok(swobjects_hash), Ok(material_hash)) => {
                let identity_hash =
                    crate::writer::swobjects_metadata_identity_local_sha256(ctx, ir)?;
                if let Some(source) = &mut ir.source {
                    source.attributes.insert(
                        cadmpeg_core::nonblank_const!(
                            crate::writer::SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE
                        ),
                        swobjects_hash,
                    );
                    source.attributes.insert(
                        cadmpeg_core::nonblank_const!(
                            crate::writer::SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE
                        ),
                        material_hash,
                    );
                    source.attributes.insert(
                        cadmpeg_core::nonblank_const!(
                            crate::writer::SWOBJECTS_METADATA_IDENTITY_LOCAL_DIGEST_ATTRIBUTE
                        ),
                        identity_hash,
                    );
                }
            }
            (Err(error @ CodecError::ResourceLimit(_)), _)
            | (_, Err(error @ CodecError::ResourceLimit(_))) => return Err(error),
            _ => {}
        }
    }
    if !ir.model.pmi.is_empty() {
        if let Ok(hash) = crate::writer::pmi_local_sha256(ir) {
            if let Some(source) = &mut ir.source {
                source.attributes.insert(
                    cadmpeg_core::nonblank_const!(crate::writer::PMI_LOCAL_DIGEST_ATTRIBUTE),
                    hash,
                );
            }
        }
    }
    Ok(())
}

/// The machine-local content digest recorded as the SLDPRT `brep_local_sha256`
/// codec digest.
///
/// A bitwise digest over the decoded B-rep alone: geometry, topology, and face
/// appearances, with names, colors, tessellations, history, and every native
/// record excluded. [`crate::writer::retained_partition`] compares it to decide
/// whether the retained Parasolid partition may be replayed verbatim while the
/// rest of the document is written. It carries every limitation
/// [`cadmpeg_ir::hash::document_local_sha256`] states.
pub(crate) fn brep_local_sha256(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<String, CodecError> {
    // Admit only B-rep arenas so a new design, presentation, or product arena
    // cannot silently change retained-partition eligibility.
    let mut geometry = cadmpeg_ir::document::Topology::default();
    let mut model = cadmpeg_ir::document::Model::default();
    geometry.bodies.clone_from(&ir.geometry.bodies);
    geometry.regions.clone_from(&ir.geometry.regions);
    geometry.shells.clone_from(&ir.geometry.shells);
    geometry.faces.clone_from(&ir.geometry.faces);
    geometry.loops.clone_from(&ir.geometry.loops);
    geometry.coedges.clone_from(&ir.geometry.coedges);
    geometry.edges.clone_from(&ir.geometry.edges);
    geometry.vertices.clone_from(&ir.geometry.vertices);
    geometry.points.clone_from(&ir.geometry.points);
    geometry.surfaces.clone_from(&ir.geometry.surfaces);
    geometry.curves.clone_from(&ir.geometry.curves);
    geometry.pcurves.clone_from(&ir.geometry.pcurves);
    geometry
        .procedural_surfaces
        .clone_from(&ir.geometry.procedural_surfaces);
    geometry
        .procedural_curves
        .clone_from(&ir.geometry.procedural_curves);
    model.appearances.clone_from(&ir.model.appearances);
    model
        .appearance_bindings
        .clone_from(&ir.model.appearance_bindings);
    brep_partition_sha256(ctx, ir.tolerances, geometry, model).0
}

/// [`brep_local_sha256`] without the deep clone, for the decode stamp path.
///
/// Moves the structurally untouched B-rep arenas out of `ir`, hashes the same
/// normalized partition [`brep_local_sha256`] builds, and moves them back in
/// their original order. The two arenas the normalization filters —
/// `appearances` and `appearance_bindings` — are moved into admitted partitions. Body display fields
/// move into a vector and back, so `ir` is bit-identical afterwards and both entry
/// points produce the same digest for the same document.
fn brep_local_sha256_in_place(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<String, CodecError> {
    use std::mem::take;

    let mut appearance_partition =
        digest_partition::DigestPartition::split(&mut ir.model.appearances, |appearance| {
            ir.model.appearance_bindings.iter().any(|binding| {
                matches!(binding.target.entity, AppearanceTarget::Face(_))
                    && binding.appearance == appearance.id
            })
        });
    let mut binding_partition =
        digest_partition::DigestPartition::split(&mut ir.model.appearance_bindings, |binding| {
            matches!(binding.target.entity, AppearanceTarget::Face(_))
        });
    let mut saved_body_display = Vec::new();
    for body in &mut ir.geometry.bodies {
        saved_body_display.push((take(&mut body.name), body.color));
    }
    let mut geometry = cadmpeg_ir::document::Topology::default();
    let mut model = cadmpeg_ir::document::Model::default();
    geometry.bodies = take(&mut ir.geometry.bodies);
    geometry.regions = take(&mut ir.geometry.regions);
    geometry.shells = take(&mut ir.geometry.shells);
    geometry.faces = take(&mut ir.geometry.faces);
    geometry.loops = take(&mut ir.geometry.loops);
    geometry.coedges = take(&mut ir.geometry.coedges);
    geometry.edges = take(&mut ir.geometry.edges);
    geometry.vertices = take(&mut ir.geometry.vertices);
    geometry.points = take(&mut ir.geometry.points);
    geometry.surfaces = take(&mut ir.geometry.surfaces);
    geometry.curves = take(&mut ir.geometry.curves);
    geometry.pcurves = take(&mut ir.geometry.pcurves);
    geometry.procedural_surfaces = take(&mut ir.geometry.procedural_surfaces);
    geometry.procedural_curves = take(&mut ir.geometry.procedural_curves);
    model.appearances = appearance_partition.take_kept();
    model.appearance_bindings = binding_partition.take_kept();
    let (hash, mut geometry, mut model) =
        brep_partition_sha256(ctx, ir.tolerances, geometry, model);
    ir.geometry.bodies = take(&mut geometry.bodies);
    for (body, (name, color)) in ir.geometry.bodies.iter_mut().zip(saved_body_display) {
        body.name = name;
        body.color = color;
    }
    ir.geometry.regions = take(&mut geometry.regions);
    ir.geometry.shells = take(&mut geometry.shells);
    ir.geometry.faces = take(&mut geometry.faces);
    ir.geometry.loops = take(&mut geometry.loops);
    ir.geometry.coedges = take(&mut geometry.coedges);
    ir.geometry.edges = take(&mut geometry.edges);
    ir.geometry.vertices = take(&mut geometry.vertices);
    ir.geometry.points = take(&mut geometry.points);
    ir.geometry.surfaces = take(&mut geometry.surfaces);
    ir.geometry.curves = take(&mut geometry.curves);
    ir.geometry.pcurves = take(&mut geometry.pcurves);
    ir.geometry.procedural_surfaces = take(&mut geometry.procedural_surfaces);
    ir.geometry.procedural_curves = take(&mut geometry.procedural_curves);
    ir.model.appearances = appearance_partition.restore(take(&mut model.appearances))?;
    ir.model.appearance_bindings =
        binding_partition.restore(take(&mut model.appearance_bindings))?;
    hash
}

#[cfg(test)]
mod digest_tests {
    use super::brep_local_sha256_in_place;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId};
    use cadmpeg_ir::topology::{Body, BodyKind};
    use std::collections::BTreeMap;

    fn named_body_document() -> CadIr {
        let mut ir = CadIr::empty();
        ir.geometry.bodies.push(Body {
            id: BodyId::mint("synthetic:test:id#digest-body").unwrap(),
            kind: BodyKind::default(),
            transform: None,
            name: Some("digest body".to_owned()),
            color: None,
            visible: None,
            native_ref: None,
            unstated: None,
        });
        ir
    }

    fn appearance(id: &str) -> Appearance {
        Appearance {
            id: AppearanceId::mint(id).unwrap(),
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: BTreeMap::new(),
            textures: Vec::new(),
            native_ref: None,
        }
    }

    fn binding(id: &str, target: AppearanceTarget, appearance: &str) -> AppearanceBinding {
        AppearanceBinding {
            id: AppearanceBindingId::mint(id).unwrap(),
            target: target.into(),
            appearance: AppearanceId::mint(appearance).unwrap(),
            precedence: None,
            source_entity_id: None,
            object_type: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        }
    }

    #[test]
    fn digest_restores_body_display_fields() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"digest", &arena, &DecodePolicy::service()).unwrap();
        let mut ir = named_body_document();
        let original = ir.geometry.bodies[0].clone();
        brep_local_sha256_in_place(&ctx, &mut ir).unwrap();
        assert_eq!(ir.geometry.bodies[0], original);
    }

    #[test]
    fn digest_hash_refusal_restores_the_moved_model() {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(b"digest", &arena, &policy).unwrap();
        let mut ir = named_body_document();
        ir.model
            .appearances
            .push(appearance("synthetic:test:id#face-appearance"));
        ir.model.appearance_bindings.push(binding(
            "synthetic:test:id#face-binding",
            AppearanceTarget::Face(FaceId::mint("synthetic:test:id#digest-face").unwrap()),
            "synthetic:test:id#face-appearance",
        ));
        let original = ir.clone();
        let CodecError::ResourceLimit(limit) =
            brep_local_sha256_in_place(&ctx, &mut ir).unwrap_err()
        else {
            panic!("digest must refuse recursion");
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::RecursionDepth
        );
        assert_eq!(ir, original);
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(first)) if first == limit)
        );
    }

    #[test]
    fn digest_restores_appearance_order() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"digest", &arena, &DecodePolicy::service()).unwrap();
        let mut ir = CadIr::empty();
        ir.model
            .appearances
            .push(appearance("synthetic:test:id#body-appearance"));
        ir.model
            .appearances
            .push(appearance("synthetic:test:id#face-appearance"));
        ir.model.appearance_bindings.push(binding(
            "synthetic:test:id#body-binding",
            AppearanceTarget::Body(BodyId::mint("synthetic:test:id#digest-body").unwrap()),
            "synthetic:test:id#body-appearance",
        ));
        ir.model.appearance_bindings.push(binding(
            "synthetic:test:id#face-binding",
            AppearanceTarget::Face(FaceId::mint("synthetic:test:id#digest-face").unwrap()),
            "synthetic:test:id#face-appearance",
        ));
        let appearances = ir.model.appearances.clone();
        let bindings = ir.model.appearance_bindings.clone();
        let expected_hash = super::brep_local_sha256(&ctx, &ir).unwrap();
        let actual_hash = brep_local_sha256_in_place(&ctx, &mut ir).unwrap();
        assert_eq!(actual_hash, expected_hash);
        assert_eq!(ir.model.appearances, appearances);
        assert_eq!(ir.model.appearance_bindings, bindings);
    }
}

/// Normalize and hash one B-rep partition; both digest entry points share it.
///
/// Returns the normalized model with the hash so an in-place caller can move
/// its arenas back; only `bodies` (display fields stripped), `appearances`,
/// and `appearance_bindings` (both filtered to face bindings) are mutated.
fn brep_partition_sha256(
    ctx: &DecodeContext<'_>,
    tolerances: cadmpeg_ir::units::Tolerances,
    geometry: cadmpeg_ir::document::Topology,
    model: cadmpeg_ir::document::Model,
) -> (
    Result<String, CodecError>,
    cadmpeg_ir::document::Topology,
    cadmpeg_ir::document::Model,
) {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut normalized = CadIr::empty();
    normalized.tolerances = tolerances;
    normalized.geometry = geometry;
    normalized.model = model;
    normalized.geometry.bodies.iter_mut().for_each(|body| {
        body.name = None;
        body.color = None;
    });
    normalized
        .model
        .appearance_bindings
        .retain(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)));
    let bindings = &normalized.model.appearance_bindings;
    normalized.model.appearances.retain(|appearance| {
        bindings
            .iter()
            .any(|binding| binding.appearance == appearance.id)
    });
    (
        cadmpeg_ir::hash::canonical_json_sha256(ctx, &normalized).map_err(Into::into),
        normalized.geometry,
        normalized.model,
    )
}

fn preserve_source_image(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    annotations: &mut Annotations,
    unknowns: &mut Vec<UnknownRecord>,
) -> Result<(), CodecError> {
    let id = UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "file", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    );
    crate::annotations::note(
        annotations,
        &id,
        &cadmpeg_ir::stream_name!("source"),
        0,
        "source_image",
        Exactness::ByteExact,
    )?;
    unknowns.push(UnknownRecord::retained(
        id,
        0,
        retained_copy(ctx, scan.source_image, "retain SLDPRT source image")?,
        Vec::new(),
    ));
    Ok(())
}

/// Builds the metadata-only report from the same classification the report
/// carries, including recoverable layer-identity collisions.
fn build_container_report(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    classification: &crate::dialect::LayerClassification,
    notes: Vec<String>,
    display_meshes: usize,
    parasolid_owner_unread: bool,
    site_given_up: bool,
) -> Result<DecodeBody, CodecError> {
    let parasolid_sources = scan
        .blocks
        .iter()
        .filter(|b| b.family == container::PayloadFamily::Parasolid)
        .count()
        + scan
            .compound_streams
            .iter()
            .filter(|stream| !stream.ps_streams.is_empty())
            .count();
    let payload_sources = scan.blocks.len() + scan.compound_streams.len();

    // A given-up Parasolid site, or a given-up section that the choice of
    // the active partition needs, states the lost geometry in its give-up.
    let geometry_given_up =
        site_given_up || !container::unread_active_partition_sections(scan).is_empty();
    let mut losses = Vec::new();
    if !geometry_given_up {
        losses.push(
            SldprtLossCode::GeometryParasolidNotTransferred.note(format!(
            "Parasolid B-rep geometry was not transferred: no partition/deltas stream resolved \
             into a topology graph. {payload_sources} payload source(s) were enumerated, \
             {parasolid_sources} carrying Parasolid streams."
        )),
        );
        losses.push(SldprtLossCode::TopologyGraphNotTransferred.note(
            "B-rep topology graph (body/region/shell/face/loop/coedge/edge/vertex) was not built \
             for this file."
                .to_string(),
        ));
    }
    losses.push(if display_meshes > 0 {
        SldprtLossCode::MaterialMetadataNotTransferred.note(format!(
            "Body-bound appearances were not transferred because no body graph exists; \
                 {display_meshes} DisplayLists mesh(es) retained without owners."
        ))
    } else {
        SldprtLossCode::MaterialMetadataNotTransferred.note(
            "Body-bound appearances and tessellation were not transferred because no body graph \
                 exists."
                .to_string(),
        )
    });

    // A given-up part that holds or can hold a Parasolid stream carries its
    // own loss; the container is not stated to lack one.
    if !parasolid_owner_unread && !container::has_parasolid_body_stream(scan) {
        losses.push(
            SldprtLossCode::ContainerNoParasolidStream.note(
                "no Parasolid partition/deltas stream was located in the container".to_string(),
            ),
        );
    }
    append_parasolid_container_losses(scan, &mut losses);
    append_swift_pmi_losses(ctx, scan, &mut losses)?;
    classification.append_losses(&mut losses);

    Ok(DecodeBody {
        transfer: cadmpeg_ir::report::decode::DecodeTransfer::full(false),
        coverage: crate::archive::coverage(scan, ctx)?,
        losses,
        notes,
        transfer_ledger: cadmpeg_ir::report::decode::TransferLedger::default(),
    })
}

fn append_parasolid_container_losses(
    scan: &ContainerScan<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for deviation in &scan.noncanonical {
        losses.push(SldprtLossCode::ContainerNoncanonical.note(deviation.clone()));
    }
    losses.extend(active_partition_unread(scan, None));
    let mut capped = crate::loss::NamedCount::default();
    for section in scan.sections().filter(|section| section.ps_probe_capped()) {
        capped.push(section.source_stream().as_str());
    }
    if capped.is_empty() {
        return;
    }
    losses.push(SldprtLossCode::ContainerParasolidProbeCapped.note(format!(
        "{} section(s) stopped the legacy Parasolid zlib probe at PROBE_WORK_PER_PAYLOAD_BYTE \
         ({}) times the payload length; later zlib members in those sections were not tried: \
         {capped}.",
        capped.count(),
        crate::parasolid::PROBE_WORK_PER_PAYLOAD_BYTE,
    )));
}

fn append_swift_pmi_losses(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let unsupported = crate::swift::unsupported_annotation_classes(ctx, scan)?;
    if unsupported.is_empty() {
        return Ok(());
    }
    let count = unsupported.values().sum::<usize>();
    let classes = unsupported
        .iter()
        .map(|(class, class_count)| format!("{class} ({class_count})"))
        .collect::<Vec<_>>()
        .join(", ");
    let message =
        format!("{count} SWIFT semantic annotation(s) have no neutral PMI definition: {classes}.");
    losses.push(SldprtLossCode::PmiSwiftAnnotationUnsupported.note(message));
    Ok(())
}

#[cfg(test)]
mod tests;
