// SPDX-License-Identifier: Apache-2.0
//! High-level `.sldprt` decoding.
//!
//! [`decode_without_digests`] scans the outer [`crate::container`], groups related Parasolid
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

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, DecodeDepth, Product, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::{CadIr, SourceMeta};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, FaceId, ProductDefinitionId, UnknownId};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::topology::Color;

use crate::design_read::configurations::Configuration;
use crate::design_read::nodes::Role;
use crate::design_read::DesignRead;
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
use crate::brep::site::Brep;
use crate::brep::xt_host::{decode_bodies, decode_bodies_with_solves};
use crate::container::{self, ActiveParasolidSite, ContainerScan};
use crate::parasolid::StreamHeader;
use crate::records::ObjectId;
use crate::resolved_features::scalars::FeatureObjectNames;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves;

#[derive(Default)]
struct DecodedBrep {
    /// Representative stream header whose body is common to every merged site.
    /// This can be present for an unresolved merge without selecting a site.
    metadata_header: Option<StreamHeader>,
    brep: Brep,
    configuration_bodies: Vec<(usize, Vec<cadmpeg_ir::ids::BodyId>)>,
    /// The configurations whose partition the decode gave up.
    given_up_partitions: BTreeSet<usize>,
    /// The solves of the active site's decode, which the replay of the saved
    /// states continues.
    solves: ReplaySolves,
}

/// Decode one seekable `.sldprt` or `.sldasm` stream into IR and diagnostics,
/// without the codec digests of the patch path ([`record_digests`]).
///
/// The function reads and retains the complete source image. Container framing
/// or I/O failures return [`CodecError`]; unsupported model records are reported
/// through the decode body when a partial result can be represented.
pub(crate) fn decode_without_digests(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let mut scan = container::scan(ctx, root)?;
    let (decoded, _) = decode_scanned(ctx, token, ScannedPart::Owned(&mut scan))?;
    Ok(decoded)
}

/// Records the codec digests of the patch path (`docs/formats/sldprt.md`
/// §12) for the document `decoded` holds.
pub(crate) fn record_digests(
    ctx: &DecodeContext<'_>,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    stamp_local_digests(ctx, &mut decoded.ir)?;
    crate::codec_digests::move_to_sidecar(decoded)
}

/// Decodes a written SLDPRT byte slice under `limits` for read-back
/// comparison, skipping local-digest and canonical-JSON digest calculation
/// that read-back ignores.
pub(crate) fn decode_for_read_back(
    token: NativeToken,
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
        options.demand,
    )?;
    let result = decode_without_digests(&ctx, token, root)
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

/// The decode of a retained source, with what it read of the design.
pub(crate) fn decode_retained(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    source: &crate::writer::RetainedImage<'_>,
) -> Result<(Decoded, DesignRead), CodecError> {
    decode_scanned(ctx, token, ScannedPart::Retained(source))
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
    token: NativeToken,
    scan: ScannedPart<'_, '_>,
) -> Result<(Decoded, DesignRead), CodecError> {
    let assembly = crate::assembly::read(ctx, &scan)?;
    let placed_virtual = assembly
        .as_ref()
        .map(crate::assembly::AssemblyProjection::virtual_site_keys)
        .unwrap_or_default();
    let part = assembly.is_none();
    let (mut decoded, read) = decode_scan(ctx, token, scan, &placed_virtual, part)?;
    if let Some(assembly) = assembly {
        assembly.apply(ctx, token, &mut decoded)?;
    }
    // The root is stated once, after the assembly projection has added its
    // definitions, so an assembly states its own root and no bare part root.
    // A scoped root lists only the bodies of its current states and its
    // unproduced bodies.
    // Local digests are stamped after the root is complete.
    let current = if !ctx.wants(Product::ModelingHistory) && part {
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
    crate::codec_digests::move_to_sidecar(&mut decoded)?;
    Ok((decoded, read))
}

fn decode_scan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: ScannedPart<'_, '_>,
    placed_virtual: &BTreeSet<String>,
    part: bool,
) -> Result<(Decoded, DesignRead), CodecError> {
    decode_scan_with_workers(
        ctx,
        token,
        scan,
        placed_virtual,
        part,
        cadmpeg_core::parallelism(),
    )
}

/// Decode the part content of one scanned document with at most `max_workers`
/// threads. `placed_virtual` holds the site keys of the virtual component
/// sections the assembly places; `part` states that the document is a part,
/// whose design the decode states.
fn decode_scan_with_workers(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    mut scan: ScannedPart<'_, '_>,
    placed_virtual: &BTreeSet<String>,
    part: bool,
    max_workers: usize,
) -> Result<(Decoded, DesignRead), CodecError> {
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
        let decoded = decode_result(
            ctx,
            decode_digest,
            ir,
            report,
            annotations,
            unknowns,
            retention,
        )?;
        return Ok((decoded, DesignRead::default()));
    }

    let streams = active_body_streams(&scan);
    let mut fallback_losses = Vec::new();
    let (decoded, overlapped) = if streams.is_empty() && placed_virtual.is_empty() {
        (None, None)
    } else {
        ctx.charge_entities(u64_from_index(streams.len()), "admit SLDPRT body streams")?;
        if max_workers > 1 && should_overlap_prefix(&scan) {
            let checkpoint = ctx.checkpoint();
            let container_scan: &ContainerScan<'_> = &scan;
            let (decoded_res, overlapped) = std::thread::scope(|scope| {
                let prefix_handle =
                    scope.spawn(|| build_overlapped_prefix(&checkpoint, container_scan));
                let decoded_res = try_decode_brep(
                    ctx,
                    &scan,
                    &streams,
                    placed_virtual,
                    &classification,
                    &mut fallback_losses,
                    &mut given_up,
                );
                let overlapped = prefix_handle.join().ok();
                (decoded_res, overlapped)
            });
            (decoded_res?, overlapped)
        } else {
            (
                try_decode_brep(
                    ctx,
                    &scan,
                    &streams,
                    placed_virtual,
                    &classification,
                    &mut fallback_losses,
                    &mut given_up,
                )?,
                None,
            )
        }
    };
    let skipped_deltas = part
        && ctx.depth() == DecodeDepth::Design
        && !ctx.wants(Product::StoredStates)
        && streams
            .iter()
            .any(|stream| contains_ascii_case_insensitive(&stream.header.description, "deltas"));
    let (decoded, report) = decoded.unzip();
    let BuiltIr {
        ir,
        read,
        annotations,
        unknowns,
        mut retention,
        mut pmi_losses,
        omitted,
        native,
    } = build_ir(
        ctx,
        token,
        &mut scan,
        &classification,
        (decoded, overlapped, &given_up),
        &mut admitted_entities,
        part,
    )?;
    let site_given_up = parasolid_site_given_up(&given_up);
    retention.give_up(given_up);
    let mut report = match report {
        Some(report) => report,
        None => {
            let mut report = build_container_report(
                ctx,
                &scan,
                &classification,
                container::notes(&scan),
                ir.model.tessellations.len(),
                parasolid_owner_unread,
                site_given_up,
            )?;
            report.losses.append(&mut fallback_losses);
            report
        }
    };
    report.losses.append(&mut pmi_losses);
    append_tessellation_losses(&ir, &mut report);
    append_mesh_body_losses(&ir, &native, &mut report);
    if skipped_deltas {
        report.omit(Product::StoredStates);
    }
    for product in omitted {
        report.omit(product);
    }
    if ctx.wants(Product::ModelingHistory) {
        design_losses(ctx, &ir, &read, &mut report, Some(&native))?;
    }
    let decoded = decode_result(
        ctx,
        decode_digest,
        ir,
        report,
        annotations,
        unknowns,
        retention,
    )?;
    Ok((decoded, read))
}

/// IR, what the decode read of its design, annotations, retained records with
/// their untyped marks, and losses that one decode route built.
struct BuiltIr {
    ir: CadIr,
    read: DesignRead,
    annotations: Annotations,
    unknowns: Vec<UnknownRecord>,
    retention: retention::Retention,
    pmi_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    omitted: Vec<Product>,
    native: crate::native::SldprtNative,
}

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

/// Reports native `SolidWorks` graphics-body or mesh-body feature records whose
/// geometry did not transfer through Parasolid B-rep or Parasolid `MESH` records.
fn append_mesh_body_losses(
    ir: &CadIr,
    native: &crate::native::SldprtNative,
    report: &mut DecodeBody,
) {
    const GRAPHICS_FOLDER_CLASS: &str = "moFeatGraphicsBodyFolder_c";
    const MESH_CLASSES: &[&str] = &[
        "moMeshBodyFeatureFolder_c",
        "moMeshFeatureContainer_c",
        "moMeshBodyFeature_c",
        "moCompMeshFeatureFacetVertex_c",
    ];
    let has_graphics_folder = native.feature_input_lanes.iter().any(|lane| {
        lane.classes
            .iter()
            .any(|class| class.name == GRAPHICS_FOLDER_CLASS)
    }) || native.feature_histories.iter().any(|history| {
        history
            .features
            .iter()
            .any(|feature| feature.input_class.as_deref() == Some(GRAPHICS_FOLDER_CLASS))
    });
    let lane_mesh_body_count = native
        .feature_input_lanes
        .iter()
        .flat_map(|lane| &lane.classes)
        .filter(|class| class.name == "moMeshBodyFeature_c")
        .count();
    let history_mesh_body_count = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|feature| feature.input_class.as_deref() == Some("moMeshBodyFeature_c"))
        .count();
    let mesh_body_count = lane_mesh_body_count.max(history_mesh_body_count);
    let has_mesh_feature_class = native.feature_input_lanes.iter().any(|lane| {
        lane.classes
            .iter()
            .any(|class| MESH_CLASSES.contains(&class.name.as_str()))
    }) || native.feature_histories.iter().any(|history| {
        history.features.iter().any(|feature| {
            feature
                .input_class
                .as_deref()
                .is_some_and(|class| MESH_CLASSES.contains(&class))
        })
    });
    if !has_graphics_folder && mesh_body_count == 0 && !has_mesh_feature_class {
        return;
    }

    let has_polygonal = ir.geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(_))
        )
    });
    if has_polygonal && !has_graphics_folder {
        return;
    }
    if report
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::GeometryMeshBodyNotTransferred.kind())
    {
        return;
    }

    let has_brep_bodies = !ir.geometry.bodies.is_empty();
    let display_meshes = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| {
            matches!(
                mesh.of,
                cadmpeg_ir::tessellation::Meshed::Unresolved
                    | cadmpeg_ir::tessellation::Meshed::Display { .. }
            )
        })
        .count();

    if has_graphics_folder {
        let message = if display_meshes > 0 && !has_brep_bodies {
            format!(
                "SolidWorks graphics body feature(s) do not transfer as B-rep geometry; \
                 {display_meshes} DisplayLists tessellation mesh(es) remain as display geometry"
            )
        } else {
            "SolidWorks graphics body feature(s) do not transfer as B-rep geometry".to_owned()
        };
        report
            .losses
            .push(SldprtLossCode::GeometryMeshBodyNotTransferred.note(message));
        return;
    }

    if !has_polygonal && !has_brep_bodies && (mesh_body_count > 0 || has_mesh_feature_class) {
        let reported_count = mesh_body_count.max(1);
        let message = if display_meshes > 0 {
            format!(
                "{reported_count} SolidWorks mesh body feature(s) do not transfer without resolved \
                 Parasolid MESH geometry; {display_meshes} DisplayLists tessellation mesh(es) \
                 remain as display geometry"
            )
        } else {
            format!(
                "{reported_count} SolidWorks mesh body feature(s) do not transfer without resolved \
                 Parasolid MESH geometry"
            )
        };
        report
            .losses
            .push(SldprtLossCode::GeometryMeshBodyNotTransferred.note(message));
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
    if !ctx.wants_native("sldprt") {
        let dropped = unknowns
            .iter()
            .filter(|record| record.links().is_empty())
            .map(|record| record.id().as_str())
            .collect::<HashSet<_>>();
        source_fidelity
            .annotations
            .retain_entities(|id| !dropped.contains(id));
        unknowns.retain(|record| !record.links().is_empty());
    }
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

#[cfg(test)]
pub(crate) fn append_design_losses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    read: &DesignRead,
    report: &mut DecodeBody,
) -> Result<(), CodecError> {
    let native = match ir.native.namespace_any("sldprt") {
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

    design_losses(ctx, ir, read, report, native.as_ref())
}

fn design_losses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    read: &DesignRead,
    report: &mut DecodeBody,
    native: Option<&crate::native::SldprtNative>,
) -> Result<(), CodecError> {
    let active_configurations = read
        .configurations
        .iter()
        .filter(|configuration| configuration.active)
        .count();
    if !read.configurations.is_empty() && active_configurations != 1 {
        report.losses.push(SldprtLossCode::ConfigActiveIdentityUnresolved.note(format!(
                "active configuration identity is unresolved; {active_configurations} of {} configuration records are active.",
                read.configurations.len()
            )));
    }
    let active_partition = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("active_parasolid_block"))
        .and_then(|section| crate::container::configuration_index(section))
        .and_then(|index| u32::try_from(index).ok());
    let active_partition_mismatch = active_partition.filter(|active_partition| {
        read.configurations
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
    let inferred_configurations = read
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
            &read.configurations,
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
        read.configurations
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
    let empty_configuration_names = read
        .configurations
        .iter()
        .filter(|configuration| configuration.name.as_deref().is_none_or(str::is_empty))
        .count();
    let configuration_ordinal_counts = count_keys(
        read.configurations
            .iter()
            .map(|configuration| configuration.ordinal),
    );
    let configuration_name_counts = count_keys(
        read.configurations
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
    for configuration in &read.configurations {
        if has_incoherent_refs(
            configuration.bodies.as_deref().unwrap_or_default(),
            &model_body_ids,
        ) {
            incoherent_configuration_bodies += 1;
        }
    }
    let unresolved_configuration_bodies = read
        .configurations
        .iter()
        .filter(|configuration| {
            configuration.bodies.is_none()
                && (ctx.wants(Product::StoredStates) || configuration.active)
                && configuration
                    .native_ref
                    .as_deref()
                    .is_none_or(|record| retired_states::stored_state(ir, record).is_none())
        })
        .count();
    if unresolved_configuration_bodies > 0 || incoherent_configuration_bodies > 0 {
        report.losses.push(SldprtLossCode::ConfigIncoherentBodyRefs.note(format!(
                "{unresolved_configuration_bodies} configuration record(s) have unresolved body membership; {incoherent_configuration_bodies} configuration record(s) contain missing or repeated body references."
            )));
    }

    let histories = native
        .as_ref()
        .map_or(&[][..], |native| native.feature_histories.as_slice());
    let (feature_names, global_parameter_owners) = crate::history::parameters::owners(histories)?;
    let configuration_values = read
        .configurations
        .iter()
        .filter_map(|configuration| read.values.get(&configuration.id))
        .collect::<Vec<_>>();
    let incomplete_parameters = read
        .parameters
        .iter()
        .filter(|parameter| {
            parameter.value.is_none()
                && (read.configurations.is_empty()
                    || configuration_values.len() < read.configurations.len()
                    || configuration_values
                        .iter()
                        .any(|values| !values.contains_key(&parameter.id)))
        })
        .count();
    let unresolved_parameter_references =
        crate::history::parameters::parameters_with_unresolved_references(
            &read.parameters,
            &feature_names,
            &global_parameter_owners,
        );
    let unevaluable_parameter_expressions =
        crate::history::parameters::parameters_with_unevaluable_expressions(
            ctx,
            &read.parameters,
            &feature_names,
            &global_parameter_owners,
            &configuration_values,
        )?;
    let incoherent_parameter_dependencies =
        crate::history::parameters::parameters_with_incoherent_dependencies(
            &read.parameters,
            &feature_names,
            &global_parameter_owners,
        );
    let incoherent_parameter_values =
        crate::history::parameters::parameters_with_incoherent_evaluated_values(
            ctx,
            &read.parameters,
            &feature_names,
            &global_parameter_owners,
            &configuration_values,
        )?;
    if incomplete_parameters > 0
        || unresolved_parameter_references > 0
        || unevaluable_parameter_expressions > 0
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
             {incoherent_parameter_dependencies} parameter \
             record(s) have dependency edges inconsistent with their expressions; \
             {incoherent_parameter_values} dependency-driven parameter(s) disagree with their \
             evaluated expressions."
            )));
    }
    let empty_parameter_names = read
        .parameters
        .iter()
        .filter(|parameter| parameter.name.is_empty())
        .count();
    let parameter_name_counts = count_keys(
        read.parameters
            .iter()
            .filter(|parameter| !parameter.name.is_empty())
            .map(|parameter| (&parameter.owner, parameter.name.as_str())),
    );
    let parameter_ordinal_counts = count_keys(
        read.parameters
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
    for pmi in read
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
    let native_pmi_subtypes = read
        .parameters
        .iter()
        .filter(|parameter| {
            parameter.pmi.as_ref().is_some_and(|pmi| {
                matches!(
                    pmi.subtype,
                    crate::design_read::parameters::PmiDimensionSubtype::Native(_)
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
        report.losses.push(SldprtLossCode::HistoryIncompleteReferences.note(format!(
            "{incomplete_history_references} feature history record(s) contain duplicate identities or unresolved parent, dependency, dimension, or child references.{detail}"
        )));
    }
    let tag_scoped_sources = native.as_ref().map_or(0, |native| {
        crate::history::project::tag_scoped_history_source_ids(&native.feature_histories)
    });
    if tag_scoped_sources > 0 {
        report.losses.push(SldprtLossCode::HistorySourceIdTagScoped.note(format!(
            "{tag_scoped_sources} KeyWords identifier(s) name history elements of more than one tag; each element is identified by its tag and identifier, and a reference by identifier alone to such an identifier stays unresolved."
        )));
    }
    let unprojected_relations = match native.as_ref() {
        Some(native) => unprojected_sketch_relation_records(read, native),
        None => 0,
    };
    if unprojected_relations > 0 {
        report.losses.push(SldprtLossCode::SketchRelationUnprojected.note(format!(
                "{unprojected_relations} native sketch relation record(s) have no projected neutral constraint."
            )));
    }
    let multiply_projected_relations = match native.as_ref() {
        Some(native) => multiply_projected_sketch_relation_records(read, native),
        None => 0,
    };
    if multiply_projected_relations > 0 {
        report.losses.push(SldprtLossCode::SketchRelationMultiplyProjected.note(format!(
                "{multiply_projected_relations} native sketch relation record(s) are claimed by multiple neutral objects."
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

    Ok(())
}

/// Whether the file flags the configuration of the `id` property `id`, the
/// partition `source_index` and the place `ordinal` as needing a rebuild.
pub(crate) fn configuration_source_needs_update(
    source: Option<&cadmpeg_ir::document::SourceMeta>,
    (id, ordinal): (Option<&str>, u32),
    source_index: Option<u32>,
) -> bool {
    let slot = id
        .and_then(|value| value.parse::<u32>().ok())
        .or(source_index)
        .unwrap_or(ordinal);
    source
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
                .filter(|class| {
                    class.role() == FeatureInputClassRole::Feature
                        && native_object_class(&class.name).tree_node().is_none()
                })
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

fn unprojected_sketch_relation_records(
    read: &DesignRead,
    native: &crate::native::SldprtNative,
) -> usize {
    use crate::resolved_features::relation_table;
    let constraint_ids = read
        .sketch_constraints
        .iter()
        .map(|constraint| constraint.id.as_str())
        .collect::<HashSet<_>>();
    let sketch_feature_refs = read
        .nodes
        .iter()
        .filter(|node| {
            matches!(
                node.role,
                Role::Sketch(_) | Role::Dissected(_) | Role::SpatialSketch(_)
            )
        })
        .map(|node| node.native_ref.as_str())
        .collect::<HashSet<_>>();
    let projected = read
        .sketch_constraints
        .iter()
        .filter_map(|constraint| constraint.native_ref.as_deref())
        .chain(
            read.sketch_entities
                .iter()
                .filter_map(|entity| entity.native_ref.as_deref()),
        )
        .chain(
            read.spatial_sketch_entities
                .iter()
                .filter_map(|entity| entity.native_ref.as_deref()),
        )
        .chain(
            read.spatial_sketch_constraints
                .iter()
                .filter_map(|constraint| constraint.native_ref.as_deref()),
        )
        .collect::<HashSet<_>>();
    let owned_instances = crate::resolved_features::relation_geometry::owned_relation_parameters(
        &read.nodes,
        &read.parameters,
        &native.feature_input_lanes,
    );

    let mut total = 0;
    for lane in &native.feature_input_lanes {
        let markers_by_id = lane
            .sketch_entities
            .iter()
            .map(|marker| (marker.id(), marker))
            .collect::<HashMap<_, _>>();
        let record_markers = crate::resolved_features::sketch_lists::record_markers(lane);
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
                && !record_markers.contains(marker.id())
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
    read: &DesignRead,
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
        let record_markers = crate::resolved_features::sketch_lists::record_markers(lane);
        for marker in &lane.sketch_entities {
            if !record_markers.contains(marker.id())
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
        read.sketch_constraints
            .iter()
            .filter_map(|constraint| constraint.native_ref.as_deref())
            .chain(
                read.sketch_entities
                    .iter()
                    .filter_map(|entity| entity.native_ref.as_deref()),
            )
            .chain(
                read.spatial_sketch_entities
                    .iter()
                    .filter_map(|entity| entity.native_ref.as_deref()),
            )
            .chain(
                read.spatial_sketch_constraints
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

/// The diagnostic of one face-scope appearance record whose target face stores
/// no colour (`sldprt.md` §8).
fn assumed_face_target_message(assumed: &crate::appearance::AssumedFaceTarget) -> String {
    format!(
        "assumed appearance target: owner_class={} identity={} reason=the face it names stores no colour source_offset={} packed_hex={}",
        assumed.owner_class, assumed.identity, assumed.source_offset, assumed.packed_hex
    )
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
            if !container::is_site_body_stream(scan, section, &stream.header) {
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
pub(crate) fn is_local_bodies_section(name: &str) -> bool {
    let name = name.replace('\\', "/");
    let mut parts = name.rsplit('/');
    parts
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("LocalBodies"))
        && parts
            .next()
            .is_some_and(|folder| contains_ascii_case_insensitive(folder, "FeatureBodies"))
}

/// Minimum byte length of one `Config-<N>-FeatureBodies/LocalBodies` entry
/// with an empty name and empty chained section (spec §3.3):
/// MFC `CString` header (4) + flag (4) + pad (1) + span (4) + zero (1) +
/// chain length (4).
const MIN_LOCAL_BODY_ENTRY_LEN: usize = 18;

/// Parse the per-entry `in_partition` flags of a `Config-<N>-FeatureBodies/LocalBodies`
/// section, keyed by each chained section's `chain_len` offset (`stream.offset`).
///
/// Returns `None` when the section does not follow the framed entry layout
/// through `payload.len()` (spec §3.3).
fn local_bodies_entry_flags(payload: &[u8]) -> Option<BTreeMap<usize, u32>> {
    let entry_count = usize::try_from(View::u32_le_at(payload, 0)?).ok()?;
    if entry_count > payload.len() / MIN_LOCAL_BODY_ENTRY_LEN {
        return None;
    }
    let mut flags = BTreeMap::new();
    let mut pos = 4usize;
    for _ in 0..entry_count {
        if payload.get(pos..pos.checked_add(3)?) != Some(&[0xff, 0xfe, 0xff]) {
            return None;
        }
        pos = pos.checked_add(3)?;
        let mut units = usize::from(*payload.get(pos)?);
        pos = pos.checked_add(1)?;
        if units == 0xff {
            units = usize::from(View::u16_le_at(payload, pos)?);
            pos = pos.checked_add(2)?;
        }
        pos = pos.checked_add(units.checked_mul(2)?)?;
        let flag = View::u32_le_at(payload, pos)?;
        let pad = *payload.get(pos.checked_add(4)?)?;
        let section_span = View::u32_le_at(payload, pos.checked_add(5)?)?;
        let zero = *payload.get(pos.checked_add(9)?)?;
        let chain_len_at = pos.checked_add(10)?;
        let chain_len = View::u32_le_at(payload, chain_len_at)?;
        if pad != 0 || zero != 0 || section_span != chain_len.checked_add(5)? {
            return None;
        }
        let next = chain_len_at
            .checked_add(4)?
            .checked_add(usize::try_from(chain_len).ok()?)?;
        if next > payload.len() {
            return None;
        }
        flags.insert(chain_len_at, flag);
        pos = next;
    }
    (pos == payload.len()).then_some(flags)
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

/// Partition the `LocalBodies` streams of `configuration` for a partition that
/// already holds geometry: entries with stored flag `0` are untouched bodies to
/// merge; entries with flag `1` are inputs already represented in the partition;
/// entries with any other flag or unmatched offset are counted as untaken.
/// Sections that do not match the framed entry layout are skipped.
fn untouched_local_body_streams<'a>(
    scan: &'a ContainerScan<'_>,
    configuration: usize,
) -> (Vec<(String, ActiveParasolidSite<'a>)>, usize) {
    let mut untouched = Vec::new();
    let mut unresolved = 0usize;
    for section in scan.sections() {
        let name = section.name().unwrap_or("");
        if !is_local_bodies_section(name) || configuration_index(name) != Some(configuration) {
            continue;
        }
        let streams: Vec<_> = section
            .ps_streams()
            .iter()
            .filter(|stream| !crate::parasolid::is_body_stream(&stream.header))
            .collect();
        if streams.is_empty() {
            continue;
        }
        let Some(flags) = local_bodies_entry_flags(section.payload()) else {
            continue;
        };
        for stream in streams {
            match flags.get(&stream.offset) {
                Some(0) => untouched.push((
                    format!("{}+{}", section.site_key(), stream.offset),
                    ActiveParasolidSite {
                        section,
                        payload: &stream.payload,
                        offset: stream.offset,
                        header: &stream.header,
                    },
                )),
                Some(1) => {}
                Some(_) | None => unresolved += 1,
            }
        }
    }
    (untouched, unresolved)
}

/// Decode each imported-feature body stream in `streams` as its own qualified
/// site and merge it into `decoded`.
fn merge_local_stream_list(
    ctx: &DecodeContext<'_>,
    streams: &[(String, ActiveParasolidSite<'_>)],
    decoded: &mut Brep,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<(), CodecError> {
    if streams.is_empty() {
        return Ok(());
    }
    ctx.charge_entities(
        u64_from_index(streams.len()),
        "admit SLDPRT imported body streams",
    )?;
    for (site, stream) in streams {
        match ctx
            .run_part(|| decode_bodies(ctx, &[stream.body_stream()], stream.source_stream()))?
        {
            Ok(mut bodies) => {
                bodies.qualify_ids(ctx, site)?;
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

/// Add the untouched imported-feature bodies (stored flag `0`) of
/// `configuration` to a partition that already holds geometry (spec §3.3).
fn merge_untouched_local_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    configuration: usize,
    decoded: &mut Brep,
    given_up: &mut Vec<GivenUpPart>,
    is_active: bool,
) -> Result<(), CodecError> {
    let (streams, unresolved) = untouched_local_body_streams(scan, configuration);
    merge_local_stream_list(ctx, &streams, decoded, given_up)?;
    if unresolved > 0 {
        let code = if is_active {
            SldprtLossCode::GeometryImportedBodiesNotTransferred
        } else {
            SldprtLossCode::ConfigStateImportedBodiesNotTransferred
        };
        decoded.losses.push(code.note(format!(
            "configuration index {configuration}: {unresolved} imported body stream(s) of its \
             Config-{configuration}-FeatureBodies carry an unrecognized entry flag or offset \
             alongside a populated partition and are not decoded."
        )));
    }
    Ok(())
}

/// The plain streams that hold imported-feature bodies in every
/// configuration, each with its own site key (spec §3.3).
pub(crate) fn all_local_body_streams<'a>(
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
    merge_local_stream_list(ctx, &streams, decoded, given_up)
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
    let solves = ReplaySolves::default();
    let mut decoded_sites = Vec::new();
    for (site, indices) in &sites {
        let first = indices[0];
        let replayed = ctx.wants(Product::StoredStates)
            && active_site.as_ref() == Some(site)
            && indices.iter().any(|&index| {
                contains_ascii_case_insensitive(&streams[index].header.description, "deltas")
            });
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
                .map(|index| streams[*index].body_stream())
                .collect::<Vec<_>>();
            decode_bodies_with_solves(
                ctx,
                &bodies,
                streams[first].source_stream(),
                replayed.then_some(&solves),
            )
        };
        match ctx.run_part(decode)? {
            Ok(decoded) => decoded_sites.push((site.clone(), first, decoded)),
            Err(error) => {
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                given_up.push(ctx.give_up_part(site_part(streams, indices), cause, error)?);
            }
        }
    }
    let given_up_partitions = partitions_given_up(scan, given_up);
    if decoded_sites.is_empty() {
        let mut decoded = Brep::default();
        merge_virtual_component_bodies(ctx, scan, placed_virtual, &mut decoded, given_up)?;
        given_up.append(&mut decoded.given_up);
        if decoded.bodies.is_empty() {
            fallback_losses.extend(decoded.take_losses());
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
                solves,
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
    let has_local_bodies = !all_local_body_streams(scan).is_empty();
    // Imported bodies stand in for an empty partition/deltas model, and for an
    // empty partition without deltas where imported-feature bodies exist
    // (spec §3.3).
    let is_empty_model = |site: &str, decoded: &Brep| {
        let described = |name: &str| {
            sites[site].iter().any(|index| {
                contains_ascii_case_insensitive(&streams[*index].header.description, name)
            })
        };
        let geometry_free =
            decoded.faces.is_empty() && decoded.surfaces.is_empty() && decoded.points.is_empty();
        decoded.stats.source_entity_records == 0
            && described("partition")
            && (described("deltas") || (has_local_bodies && geometry_free))
    };
    let selected_is_empty_model = is_empty_model(
        &decoded_sites[selected_site].0,
        &decoded_sites[selected_site].2,
    );
    let selected_has_geometry = states_content(&decoded_sites[selected_site].2);
    let any_site_has_geometry = decoded_sites
        .iter()
        .any(|(_, _, decoded)| states_content(decoded));
    let takes_local_bodies =
        selected_is_empty_model && (resolved_active_site.is_some() || !any_site_has_geometry);
    if resolved_active_site.is_some() {
        if !selected_is_empty_model && !selected_has_geometry {
            let (site, _, decoded) = &mut decoded_sites[selected_site];
            fallback_losses.extend(decoded.take_losses());
            given_up.append(&mut decoded.given_up);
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
        let any_empty_model = decoded_sites
            .iter()
            .any(|(site, _, decoded)| is_empty_model(site, decoded));
        if !any_site_has_geometry && !any_empty_model {
            for (site, _, decoded) in &mut decoded_sites {
                decoded.qualify_ids(ctx, site)?;
                fallback_losses.extend(decoded.take_losses());
                given_up.append(&mut decoded.given_up);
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
        decoded.qualify_ids(ctx, &selected_site_key)?;
    }
    bind_opaque_geometry(&mut decoded, &streams[selected].section.native_id());
    let active_config = container::active_configuration_index(scan);
    let selected_config =
        configuration_index(streams[selected].source_stream().as_str()).or_else(|| {
            resolved_active_site
                .is_some()
                .then_some(active_config)
                .flatten()
        });
    let taken = takes_local_bodies.then_some(selected_config).flatten();
    if takes_local_bodies {
        merge_local_bodies(ctx, scan, taken, &mut decoded, given_up)?;
    } else if selected_has_geometry {
        if let Some(index) = selected_config {
            let is_active = resolved_active_site.is_some() || Some(index) == active_config;
            merge_untouched_local_bodies(ctx, scan, index, &mut decoded, given_up, is_active)?;
        }
    }
    let mut configuration_bodies = Vec::new();
    if let Some(index) = configuration_index(streams[selected].source_stream().as_str()) {
        configuration_bodies.push((index, copy_body_ids(&decoded.bodies)));
    }
    for (site, first, mut alternate) in decoded_sites {
        let alternate_has_geometry = states_content(&alternate);
        alternate.qualify_ids(ctx, &site)?;
        bind_opaque_geometry(&mut alternate, &streams[first].section.native_id());
        if let Some(index) = configuration_index(streams[first].source_stream().as_str()) {
            if alternate_has_geometry {
                merge_untouched_local_bodies(
                    ctx,
                    scan,
                    index,
                    &mut alternate,
                    given_up,
                    Some(index) == active_config,
                )?;
            }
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
    given_up.append(&mut decoded.given_up);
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
            solves,
        },
        report,
    )))
}

/// The part a Parasolid site is: its streams decoded together.
const PARASOLID_SITE_PART: &str = "parasolid-site";

/// The configuration index of `section` where it holds a configuration's
/// Parasolid partition or configuration body stream.
fn partition_configuration(scan: &ContainerScan<'_>, section: &str) -> Option<usize> {
    (container::is_partition_section(section) || scan.is_configuration_body(section))
        .then(|| container::configuration_index(section))
        .flatten()
}

/// Whether `parts` gives up a Parasolid site.
fn parasolid_site_given_up(parts: &[GivenUpPart]) -> bool {
    parts.iter().any(|part| part.kind() == PARASOLID_SITE_PART)
}

/// The configurations whose partition section is a given-up part: a stream,
/// a block, the Parasolid streams of an owner, or a Parasolid site.
fn partitions_given_up(scan: &ContainerScan<'_>, parts: &[GivenUpPart]) -> BTreeSet<usize> {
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
        .filter_map(|section| partition_configuration(scan, section))
        .collect()
}

/// The native ids of the configurations whose partition was given up: by
/// their manifest index where the scan read manifest rows, else by their
/// source index.
fn configurations_given_up(
    configurations: &[Configuration],
    scan: &ContainerScan<'_>,
    partitions: &BTreeSet<usize>,
) -> BTreeSet<String> {
    if partitions.is_empty() {
        return BTreeSet::new();
    }
    let manifest = container::has_manifest_configuration_rows(scan);
    configurations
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
            .map(|stream| {
                crate::brep::xt_host::BodyStream::new(
                    stream.payload,
                    stream.header,
                    section
                        .source_stream()
                        .clone()
                        .with_suffix(format_args!("/{}", stream.part_stream().as_str())),
                )
                .with_mesh_file(stream.mesh_file())
            })
            .collect::<Vec<_>>();
        match decode_bodies(ctx, &bodies, section.source_stream()) {
            Ok(mut brep) => {
                brep.qualify_ids(ctx, &section.site_key())?;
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

/// Bind the site's opaque record identity to every untyped surface and curve,
/// and link the parts the site's decode gave up to that record.
fn bind_opaque_geometry(brep: &mut Brep, source: &UnknownId) {
    for surface in &mut brep.surfaces {
        if let Some(record @ None) = crate::brep::site::surface_opaque_record(&mut surface.geometry)
        {
            *record = Some(source.clone());
        }
    }
    for curve in &mut brep.curves {
        if let Some(record @ None) = crate::brep::site::curve_opaque_record(&mut curve.geometry) {
            *record = Some(source.clone());
        }
    }
    for procedural in &mut brep.procedural_curves {
        procedural.edit_definition(|definition| {
            if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Unknown {
                record: record @ None,
                ..
            } = definition
            {
                *record = Some(source.clone());
            }
        });
    }
    for procedural in &mut brep.procedural_surfaces {
        procedural.edit_definition(|definition| {
            if let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Unknown {
                record: record @ None,
                ..
            } = definition
            {
                *record = Some(source.clone());
            }
        });
    }
    brep.given_up = std::mem::take(&mut brep.given_up)
        .into_iter()
        .map(|part| part.contained_in(source.clone().into()))
        .collect();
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
    target.tessellations.append(&mut source.tessellations);
    target.attributes.append(&mut source.attributes);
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
    target.given_up.append(&mut source.given_up);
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
    target.stats.withheld_fin_links += source.stats.withheld_fin_links;
    target.stats.withheld_faces += source.stats.withheld_faces;
    target.stats.withheld_vertex_loop_faces += source.stats.withheld_vertex_loop_faces;
    target.stats.withheld_ambiguous_fin_faces += source.stats.withheld_ambiguous_fin_faces;
    target.stats.withheld_ring_edges += source.stats.withheld_ring_edges;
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

type DisplayAppearanceKey = (String, [u64; 4]);

fn canonical_color_bits(color: Color) -> [u64; 4] {
    [color.r, color.g, color.b, color.a].map(|component| {
        let value = component.get();
        (if value == 0.0 { 0.0 } else { value }).to_bits()
    })
}

struct DisplayAppearanceIndex {
    by_key: HashMap<DisplayAppearanceKey, AppearanceId, FastBuildHasher>,
}

impl DisplayAppearanceIndex {
    fn from_ir(ir: &CadIr) -> Self {
        let mut by_key = HashMap::with_capacity_and_hasher(
            ir.model.appearances.len(),
            FastBuildHasher::default(),
        );
        for appearance in &ir.model.appearances {
            if let (Some(name), Some(color)) = (appearance.name.as_deref(), appearance.base_color) {
                by_key
                    .entry((name.to_owned(), canonical_color_bits(color)))
                    .or_insert_with(|| appearance.id.clone());
            }
        }
        Self { by_key }
    }

    fn record(&mut self, name: &str, color: Color, id: &AppearanceId) {
        self.by_key
            .entry((name.to_owned(), canonical_color_bits(color)))
            .or_insert_with(|| id.clone());
    }

    fn get(&self, name: &str, color: Color) -> Option<&AppearanceId> {
        self.by_key
            .get(&(name.to_owned(), canonical_color_bits(color)))
    }
}

fn ensure_display_appearance(
    ir: &mut CadIr,
    definition: &crate::appearance::AppearanceDefinition,
    section_ordinal: usize,
    annotations: &mut Annotations,
    origin: ScopedAppearanceOrigin,
    index: &mut DisplayAppearanceIndex,
) -> Result<AppearanceId, CodecError> {
    if let Some(existing) = index.get(&definition.name, definition.color) {
        return Ok(existing.clone());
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
    index.record(&definition.name, definition.color, &id);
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
    display_appearances: DisplayAppearanceIndex,
}

type CollectedDisplaySections<'s> = Vec<(
    crate::container::Section<'s>,
    Vec<crate::tessellation::DisplayFace>,
)>;

fn collect_display_sections<'s>(
    ctx: &DecodeContext<'_>,
    scan: &'s ContainerScan<'s>,
) -> Result<CollectedDisplaySections<'s>, CodecError> {
    collect_display_sections_with_workers(ctx, scan, cadmpeg_core::parallelism())
}

fn collect_display_sections_with_workers<'s>(
    ctx: &DecodeContext<'_>,
    scan: &'s ContainerScan<'s>,
    max_workers: usize,
) -> Result<CollectedDisplaySections<'s>, CodecError> {
    let sections: Vec<_> = scan.sections().collect();
    let workers = max_workers.min(sections.len());
    let mut display_sections = if workers > 1 && sections.len() >= 4 {
        ctx.fork_prefix(workers, &sections, |fork_ctx, &section| {
            crate::tessellation::section_display_faces(fork_ctx, section)
                .ok()
                .map(|faces| (section, faces))
        })
    } else {
        Vec::new()
    };
    for &section in &sections[display_sections.len()..] {
        let faces = crate::tessellation::section_display_faces(ctx, section)?;
        display_sections.push((section, faces));
    }
    Ok(display_sections)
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
    appearance_ids: &mut HashSet<AppearanceId, FastBuildHasher>,
    binding_ids: &mut HashSet<AppearanceBindingId, FastBuildHasher>,
    display_appearances: &mut DisplayAppearanceIndex,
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
    if appearance_ids.insert(appearance_id.clone()) {
        display_appearances.record("Unresolved appearance", color, &appearance_id);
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
            });
    }
    let binding_id = cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "unresolved-binding"),
        cadmpeg_ir::ids::IdentityKey::from(u64_from_index(unresolved.appearance_index))
            .colon(unresolved.source_offset),
    );
    if !binding_ids.insert(binding_id.clone()) {
        return;
    }
    ir.model.appearance_bindings.push(AppearanceBinding {
        id: binding_id,
        target: AppearanceTarget::Unresolved.into(),
        appearance: appearance_id,
        precedence: None,
        source_entity_id: Some(unresolved_source_entity(unresolved)),
        visible: None,
        channels: unresolved_binding_channels(unresolved),
        native_ref: None,
    });
}

/// The source identity of the owner of `unresolved`. An owner that the file
/// leaves unnamed is identified by its class and the offset of its record.
fn unresolved_source_entity(unresolved: &crate::appearance::UnresolvedAppearanceBinding) -> String {
    if unresolved.identity.trim().is_empty() {
        format!("{}@{}", unresolved.owner_class, unresolved.source_offset)
    } else {
        unresolved.identity.clone()
    }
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

struct DisplayMeshTarget<'a> {
    ir: &'a mut CadIr,
    annotations: &'a mut Annotations,
    unknowns: &'a mut Vec<UnknownRecord>,
    eligible_features: &'a BTreeSet<FeatureSourceId>,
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
    push_display_meshes_with_schedule(
        ctx,
        scan,
        display_sections,
        DisplayMeshTarget {
            ir,
            annotations,
            unknowns,
            eligible_features,
        },
        cadmpeg_core::parallelism::Schedule::default(),
    )
}

fn push_display_meshes_with_schedule(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    display_sections: Vec<(
        crate::container::Section<'_>,
        Vec<crate::tessellation::DisplayFace>,
    )>,
    target: DisplayMeshTarget<'_>,
    schedule: cadmpeg_core::parallelism::Schedule,
) -> Result<DisplayPush, CodecError> {
    let DisplayMeshTarget {
        ir,
        annotations,
        unknowns,
        eligible_features,
    } = target;
    let mut display_appearances = DisplayAppearanceIndex::from_ir(ir);
    let features = crate::appearance::feature_assignments(scan);
    let feature_appearance_sources = features
        .iter()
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
            &features,
            display,
            &display_faces,
            eligible_features,
        )?;
        for source in resolved.matched_feature_sources {
            matched_feature_sources.insert(source);
        }
        unresolved.extend(resolved.unresolved);
        let mut display_links = Vec::new();
        let has_refs = display_faces
            .iter()
            .any(|face| !face.surface_references.is_empty());
        let parallel_faces = display_faces.len() >= 64 && !schedule.runs_serially();
        let (face_keys, join_verdicts) = if parallel_faces {
            let classes = has_refs.then(|| crate::tessellation::class_intervals(display.payload()));
            let face_intervals = classes
                .as_deref()
                .map(crate::tessellation::FaceTessIntervals::from_classes);
            let ordered = schedule.ordered(
                display_faces.len(),
                |index| {
                    let key = crate::tessellation::display_face_key(
                        display.payload(),
                        &display_faces,
                        index,
                    );
                    let verdict = face_intervals.as_ref().map(|intervals| {
                        crate::tessellation::persistent_join_verdict_indexed(
                            display.payload(),
                            &display_faces,
                            index,
                            intervals,
                        )
                    });
                    (key, verdict)
                },
                || Some(()),
                |(), index| {
                    let key = crate::tessellation::display_face_key(
                        display.payload(),
                        &display_faces,
                        index,
                    );
                    let verdict = face_intervals.as_ref().map(|intervals| {
                        crate::tessellation::persistent_join_verdict_indexed(
                            display.payload(),
                            &display_faces,
                            index,
                            intervals,
                        )
                    });
                    (key, verdict)
                },
            );
            let mut face_keys = Vec::with_capacity(display_faces.len());
            let mut join_verdicts =
                Vec::with_capacity(if has_refs { display_faces.len() } else { 0 });
            for (key, verdict) in ordered.serial.into_iter().chain(ordered.parallel) {
                face_keys.push(key);
                if let Some(verdict) = verdict {
                    join_verdicts.push(verdict);
                }
            }
            (face_keys, join_verdicts)
        } else {
            let face_keys = (0..display_faces.len())
                .map(|index| {
                    crate::tessellation::display_face_key(display.payload(), &display_faces, index)
                })
                .collect::<Vec<_>>();
            let join_verdicts: Vec<crate::tessellation::PersistentJoinVerdict> = if has_refs {
                let classes = crate::tessellation::class_intervals(display.payload());
                let face_intervals = crate::tessellation::FaceTessIntervals::from_classes(&classes);
                display_faces
                    .iter()
                    .enumerate()
                    .map(|(index, _)| {
                        crate::tessellation::persistent_join_verdict_indexed(
                            display.payload(),
                            &display_faces,
                            index,
                            &face_intervals,
                        )
                    })
                    .collect()
            } else {
                Vec::new()
            };
            (face_keys, join_verdicts)
        };
        let built_meshes = if parallel_faces {
            type BuiltDisplayMesh = (
                usize,
                String,
                Result<
                    (
                        cadmpeg_ir::tessellation::TessellationId,
                        cadmpeg_ir::tessellation::Tessellation,
                    ),
                    CodecError,
                >,
            );
            let ordinal = display.ordinal();
            let mut slots: Vec<Option<(usize, crate::tessellation::DisplayFace)>> =
                display_faces.into_iter().enumerate().map(Some).collect();
            let workers = schedule.workers.min(slots.len().div_ceil(32)).max(1);
            let chunk_size = slots.len().div_ceil(workers).max(1);
            let mut outputs: Vec<Option<BuiltDisplayMesh>> =
                std::iter::repeat_with(|| None).take(slots.len()).collect();
            std::thread::scope(|scope| {
                for (slot_chunk, out_chunk) in slots
                    .chunks_mut(chunk_size)
                    .zip(outputs.chunks_mut(chunk_size))
                {
                    scope.spawn(move || {
                        for (slot, out) in slot_chunk.iter_mut().zip(out_chunk.iter_mut()) {
                            let Some((table_index, display_face)) = slot.take() else {
                                continue;
                            };
                            let table_start = display_face.table.start();
                            let id = format!("sldprt:displaylist:record#{ordinal}:{table_index}");
                            let built = cadmpeg_ir::tessellation::TessellationId::mint(id.clone())
                                .map_err(|error| {
                                    CodecError::malformed(format_args!(
                                        "invalid display tessellation: {error}"
                                    ))
                                })
                                .and_then(|tessellation_id| {
                                    let tessellation = display_face
                                        .mesh
                                        .into_tessellation(tessellation_id.clone())
                                        .map_err(|error| {
                                            CodecError::malformed(format_args!(
                                                "invalid display tessellation: {error}"
                                            ))
                                        })?;
                                    Ok((tessellation_id, tessellation))
                                });
                            *out = Some((table_start, id, built));
                        }
                    });
                }
            });
            outputs.into_iter().flatten().collect::<Vec<_>>()
        } else {
            let ordinal = display.ordinal();
            display_faces
                .into_iter()
                .enumerate()
                .map(|(table_index, display_face)| {
                    let table_start = display_face.table.start();
                    let id = format!("sldprt:displaylist:record#{ordinal}:{table_index}");
                    let built = cadmpeg_ir::tessellation::TessellationId::mint(id.clone())
                        .map_err(|error| {
                            CodecError::malformed(format_args!(
                                "invalid display tessellation: {error}"
                            ))
                        })
                        .and_then(|tessellation_id| {
                            let tessellation = display_face
                                .mesh
                                .into_tessellation(tessellation_id.clone())
                                .map_err(|error| {
                                    CodecError::malformed(format_args!(
                                        "invalid display tessellation: {error}"
                                    ))
                                })?;
                            Ok((tessellation_id, tessellation))
                        });
                    (table_start, id, built)
                })
                .collect()
        };
        for ((table_index, (table_start, id, built)), face_key) in
            built_meshes.into_iter().enumerate().zip(face_keys)
        {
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
                    withheld_reused_tags.push(table_start);
                }
                Some(crate::tessellation::PersistentJoinVerdict::Withhold(_)) | None => {}
            }
            crate::annotations::note(
                annotations,
                crate::annotations::native_key(&id)?,
                display_stream,
                u64_from_index(table_start),
                "displaylist_tessellation",
                Exactness::ByteExact,
            )?;
            display_links.push(id);
            let (tessellation_id, tessellation) = built?;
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
                    &mut display_appearances,
                )?;
                ir.model.appearance_bindings.push(AppearanceBinding {
                    id: cadmpeg_ir::ids::AppearanceBindingId::compose(
                        &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "binding"),
                        cadmpeg_ir::identity_key!("display:")
                            .then(display.ordinal())
                            .colon(table_index),
                    ),
                    target: AppearanceTarget::Tessellation(tessellation_id).into(),
                    appearance,
                    precedence: None,
                    source_entity_id: Some(source_entity_id),
                    visible: None,
                    channels: display_binding_channels(definition),
                    native_ref: None,
                });
            }
            mesh_count += 1;
            ir.model.tessellations.push(tessellation);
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
        display_appearances,
    })
}

/// What the decoded partitions state of their faces, edges and bodies beside
/// the geometry arenas.
struct Topology {
    identities: crate::swift::TopologyIdentityIndex,
    face_identities: Vec<(cadmpeg_ir::ids::FaceId, crate::brep::PersistentFaceIdentity)>,
    /// The source id of the feature that modified each body.
    body_modifiers: Vec<(String, u32)>,
}

impl Topology {
    fn new(brep: &mut Brep) -> Self {
        let face_identities = std::mem::take(&mut brep.face_atoms)
            .into_iter()
            .map(|atom| (atom.face, atom.identity))
            .collect::<Vec<_>>();
        Self {
            identities: crate::swift::TopologyIdentityIndex::from_model(
                crate::swift::PrimaryTopology {
                    bodies: &brep.bodies,
                    faces: &brep.faces,
                    edges: &brep.edges,
                    vertices: &brep.vertices,
                },
                &std::mem::take(&mut brep.face_bridge_sequences),
                &std::mem::take(&mut brep.edge_use_sequences),
                &std::mem::take(&mut brep.vertex_use_sequences),
            ),
            face_identities,
            body_modifiers: std::mem::take(&mut brep.body_modifiers)
                .into_iter()
                .filter_map(|modifier| Some((modifier.target?, modifier.feature_source_id.value())))
                .collect(),
        }
    }
}

struct OverlappedPrefixStage1 {
    display_faces: Vec<Vec<crate::tessellation::DisplayFace>>,
    histories: Vec<crate::records::FeatureHistory>,
    history_given_up: Vec<GivenUpPart>,
    lanes: crate::resolved_features::assembly::AssembledLanes,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    annotations: Annotations,
    trace: cadmpeg_core::decode::DecodeTrace,
}

struct OverlappedPrefixStage2 {
    supplemental_config_lanes: Vec<crate::records::FeatureInputLane>,
    annotations: Annotations,
    trace: cadmpeg_core::decode::DecodeTrace,
}

struct OverlappedPrefixStage3 {
    pmi_dimensions: Vec<crate::records::PmiDimension>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    annotations: Annotations,
    trace: cadmpeg_core::decode::DecodeTrace,
}

#[derive(Default)]
struct OverlappedScanPrefix {
    stage1: Option<OverlappedPrefixStage1>,
    stage2: Option<OverlappedPrefixStage2>,
    stage3: Option<OverlappedPrefixStage3>,
}

fn should_overlap_prefix(scan: &ContainerScan<'_>) -> bool {
    let mut section_count = 0_usize;
    for section in scan.sections() {
        section_count += 1;
        if section_count >= 4 {
            return true;
        }
        if section.name().is_some_and(|name| {
            name.eq_ignore_ascii_case("swXmlContents/KeyWords")
                || contains_ascii_case_insensitive(name, "resolvedfeatures")
                || name.eq_ignore_ascii_case("Contents/PMISemanticDataDB")
        }) {
            return true;
        }
    }
    false
}

fn build_overlapped_prefix(
    checkpoint: &cadmpeg_core::decode::DecodeCheckpoint,
    scan: &ContainerScan<'_>,
) -> OverlappedScanPrefix {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let ctx = checkpoint.resume(&arena);
    let (stage1_res, trace1) = ctx.record_trace(|| {
        let display_faces = collect_display_sections_with_workers(&ctx, scan, 1)?
            .into_iter()
            .map(|(_, faces)| faces)
            .collect();
        let mut annotations = Annotations::default();
        let mut losses = Vec::new();
        let mut history_given_up = Vec::new();
        let mut histories = crate::history::histories(
            &ctx,
            scan,
            &mut annotations,
            &mut losses,
            &mut history_given_up,
        )?;
        let lanes = crate::resolved_features::assembly::lanes(
            &ctx,
            scan,
            &mut annotations,
            &mut losses,
            &mut histories,
        )?;
        Ok::<_, CodecError>((
            display_faces,
            histories,
            history_given_up,
            lanes,
            losses,
            annotations,
        ))
    });
    let Ok((display_faces, histories, history_given_up, lanes, losses, annotations)) = stage1_res
    else {
        return OverlappedScanPrefix::default();
    };
    let stage1 = OverlappedPrefixStage1 {
        display_faces,
        histories,
        history_given_up,
        lanes,
        losses,
        annotations,
        trace: trace1,
    };
    let (stage2_res, trace2) = ctx.record_trace(|| {
        let mut annotations = Annotations::default();
        let supplemental_config_lanes =
            crate::resolved_features::assembly::supplemental_config_lanes(
                &ctx,
                scan,
                &mut annotations,
            )?;
        Ok::<_, CodecError>((supplemental_config_lanes, annotations))
    });
    let Ok((supplemental_config_lanes, annotations)) = stage2_res else {
        return OverlappedScanPrefix {
            stage1: Some(stage1),
            stage2: None,
            stage3: None,
        };
    };
    let stage2 = OverlappedPrefixStage2 {
        supplemental_config_lanes,
        annotations,
        trace: trace2,
    };
    let (stage3_res, trace3) = ctx.record_trace(|| {
        let mut annotations = Annotations::default();
        let mut losses = Vec::new();
        let pmi_dimensions = crate::pmi::dimensions(&ctx, scan, &mut annotations, &mut losses)?;
        Ok::<_, CodecError>((pmi_dimensions, losses, annotations))
    });
    let stage3 =
        stage3_res.ok().map(
            |(pmi_dimensions, losses, annotations)| OverlappedPrefixStage3 {
                pmi_dimensions,
                losses,
                annotations,
                trace: trace3,
            },
        );
    OverlappedScanPrefix {
        stage1: Some(stage1),
        stage2: Some(stage2),
        stage3,
    }
}

/// The document of a part or assembly decode. `decoded` is the decoded
/// partitions, absent where the document holds no partition the decode
/// builds: the build then states the metadata, the history, and the design
/// records, and no topology.
fn build_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &mut ScannedPart<'_, '_>,
    classification: &crate::dialect::LayerClassification,
    (decoded, overlapped, given_up): (
        Option<DecodedBrep>,
        Option<OverlappedScanPrefix>,
        &[GivenUpPart],
    ),
    admitted_entities: &mut u64,
    part: bool,
) -> Result<BuiltIr, CodecError> {
    let geometry_only = ctx.depth() == DecodeDepth::Geometry;
    let modeling = ctx.wants(Product::ModelingHistory);
    let form_padding = classification.host().form_code_padding();
    let length_unit = crate::design_v11::length_unit(scan);
    let equation_managers = modeling.then(|| crate::design_v11::equation_managers(scan));
    let length_places = crate::design_v11::length_places(scan);
    let solid = decoded.is_some();
    let DecodedBrep {
        metadata_header,
        mut brep,
        configuration_bodies,
        given_up_partitions,
        solves,
    } = decoded.unwrap_or_else(|| DecodedBrep {
        given_up_partitions: partitions_given_up(scan, given_up),
        ..DecodedBrep::default()
    });
    let mut retention = retention::Retention::default();
    let mut unknowns = std::mem::take(&mut brep.unknowns);
    let mut annotations = std::mem::take(&mut brep.annotations);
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
    let mut overlapped = overlapped.unwrap_or_default();
    let mut overlapped_active = true;
    let mut pmi_losses = Vec::new();
    // Only records named by the neutral model carry provenance into a
    // decode that leaves the native namespace out.
    let mut referenced_annotations = Annotations::default();
    let native_annotations = if ctx.wants_native("sldprt") {
        &mut annotations
    } else {
        &mut referenced_annotations
    };
    let (
        display_sections,
        mut histories,
        (
            mut lanes,
            exact_profiles,
            mark_owners,
            mark_spans,
            configuration_maps,
            walked_patterns,
            mut base_bodies,
            sheet_allowances,
        ),
    ) = if let Some(stage1) = overlapped
        .stage1
        .take()
        .filter(|stage1| ctx.accept_trace(&stage1.trace))
    {
        pmi_losses.extend(stage1.losses);
        retention.give_up(stage1.history_given_up);
        native_annotations.append(stage1.annotations)?;
        let display_sections = scan.sections().zip(stage1.display_faces).collect();
        (display_sections, stage1.histories, stage1.lanes)
    } else {
        overlapped_active = false;
        let display_sections = collect_display_sections(ctx, scan)?;
        let mut history_given_up = Vec::new();
        let mut histories = crate::history::histories(
            ctx,
            scan,
            native_annotations,
            &mut pmi_losses,
            &mut history_given_up,
        )?;
        retention.give_up(history_given_up);
        let lanes = crate::resolved_features::assembly::lanes(
            ctx,
            scan,
            native_annotations,
            &mut pmi_losses,
            &mut histories,
        )?;
        (display_sections, histories, lanes)
    };
    let mut ir = CadIr::decoded(if solid {
        source_meta(scan, classification, metadata_header.as_ref())?
    } else {
        unprojected_source_meta(
            ctx,
            scan,
            classification,
            &mut retention,
            &mut annotations,
            &mut unknowns,
        )?
    });
    ir.tolerances =
        cadmpeg_parasolid::precision::part_tolerances(brep.body_linear_precisions.iter().copied());
    let stored_marks = if part && modeling {
        crate::rollback::stored_marks(ctx, scan, &lanes, &mark_owners, !solid)?
    } else {
        crate::rollback::StoredMarks::new()
    };
    let rollback = (part && modeling)
        .then(|| crate::rollback::read(scan, &mark_owners, &stored_marks, &mut pmi_losses));
    let mut supplemental_config_lanes = if overlapped_active {
        if let Some(stage2) = overlapped
            .stage2
            .take()
            .filter(|stage2| ctx.accept_trace(&stage2.trace))
        {
            let native_annotations = if ctx.wants_native("sldprt") {
                &mut annotations
            } else {
                &mut referenced_annotations
            };
            native_annotations.append(stage2.annotations)?;
            stage2.supplemental_config_lanes
        } else {
            overlapped_active = false;
            let native_annotations = if ctx.wants_native("sldprt") {
                &mut annotations
            } else {
                &mut referenced_annotations
            };
            crate::resolved_features::assembly::supplemental_config_lanes(
                ctx,
                scan,
                native_annotations,
            )?
        }
    } else {
        let native_annotations = if ctx.wants_native("sldprt") {
            &mut annotations
        } else {
            &mut referenced_annotations
        };
        crate::resolved_features::assembly::supplemental_config_lanes(
            ctx,
            scan,
            native_annotations,
        )?
    };
    crate::resolved_features::classes::bind_history_classes(&mut histories, &lanes);
    crate::resolved_features::split::enrich(&mut histories, &lanes, &mut pmi_losses);
    let mut design_classes = if modeling || ctx.wants_native("sldprt") {
        crate::history::DesignClasses {
            scene: crate::tessellation::scene_feature_classes(scan),
            walked: crate::resolved_features::classes::walked_object_classes(
                &lanes,
                &exact_profiles,
            ),
            configured: HashMap::new(),
        }
    } else {
        crate::history::DesignClasses::default()
    };
    if modeling && part && design_classes.leave_unclassed(&histories) {
        design_classes.configured =
            crate::resolved_features::assembly::configuration_object_classes(ctx, scan)?;
    }
    if modeling || ctx.wants_native("sldprt") {
        let active_history_configuration =
            container::active_configuration_index(scan).or_else(|| {
                if container::has_manifest_configuration_rows(scan) {
                    return None;
                }
                let mut configurations =
                    histories.iter().flat_map(|history| &history.configurations);
                let only = configurations.next()?;
                if configurations.next().is_some() {
                    return None;
                }
                only.partition_index()
                    .and_then(|index| usize::try_from(index).ok())
            });
        crate::resolved_features::construction_order::assign(
            &mut histories,
            &lanes,
            &design_classes.scene,
            &mut pmi_losses,
            active_history_configuration,
        );
        pmi_losses.extend(crate::resolved_features::wrap::enrich(
            &mut histories,
            &lanes,
        ));
        pmi_losses.extend(crate::resolved_features::net_blend::enrich(
            &mut histories,
            &lanes,
            crate::container::declared_sw_version(scan),
        ));
        crate::resolved_features::walked_patterns::enrich_circular_patterns(
            &mut histories,
            &lanes,
            &walked_patterns,
        )?;
        crate::resolved_features::imported::recover(
            ctx,
            &histories,
            &lanes,
            &mut base_bodies,
            crate::container::declared_sw_version(scan).and_then(|value| value.trim().parse().ok()),
            &mut pmi_losses,
        )?;
        crate::resolved_features::imported::enrich(&mut histories, &base_bodies, &mut pmi_losses);
        crate::resolved_features::walked_profiles::bind(
            &mut histories,
            &lanes,
            &exact_profiles.inputs,
        );
    }
    let linear = ir.tolerances.linear;
    pmi_losses.extend(crate::resolved_features::bindings::bind_scalar_operands(
        ctx, &histories, &mut lanes, linear,
    )?);
    crate::resolved_features::assembly::tag_mark_references(&mut lanes, &mark_spans);
    // `bind_unresolved_detached_sketch_objects` binds these lanes again and
    // reports their loss notes.
    crate::resolved_features::bindings::bind_scalar_operands_beside(
        ctx,
        &histories,
        &mut supplemental_config_lanes,
        &lanes,
        linear,
    )?;
    let native_annotations = if ctx.wants_native("sldprt") {
        &mut annotations
    } else {
        &mut referenced_annotations
    };
    let pmi_dimensions = if overlapped_active {
        if let Some(stage3) = overlapped
            .stage3
            .take()
            .filter(|stage3| ctx.accept_trace(&stage3.trace))
        {
            pmi_losses.extend(stage3.losses);
            native_annotations.append(stage3.annotations)?;
            stage3.pmi_dimensions
        } else {
            crate::pmi::dimensions(ctx, scan, native_annotations, &mut pmi_losses)?
        }
    } else {
        crate::pmi::dimensions(ctx, scan, native_annotations, &mut pmi_losses)?
    };
    let walked_starts =
        crate::resolved_features::extrusion_start::WalkedStartTags::of(&exact_profiles);

    let mut design_history = project_design_history(
        ctx,
        &mut ir,
        DesignHistoryInput {
            histories: &histories,
            lanes: &lanes,
            supplemental_lanes: &supplemental_config_lanes,
            pmi_dimensions: &pmi_dimensions,
            design_classes: &design_classes,
            walked_starts: &walked_starts,
        },
        scan,
        &mut pmi_losses,
    )?;
    let mut read = std::mem::take(&mut design_history.read);
    read.flag_fields.clone_from(&exact_profiles.flag_fields);
    read.walked_starts = walked_starts;
    let refined_lengths = crate::pmi::apply_to_parameters(
        &mut read.parameters,
        &read.nodes,
        &pmi_dimensions,
        length_unit,
        length_places,
    )?;
    crate::resolved_features::projections::bind_parameter_scalars(
        &mut read.parameters,
        &read.nodes,
        &histories,
        parameter_identity_lanes(&lanes),
    )?;
    if modeling {
        crate::resolved_features::projections::synthesize_display_relation_parameters(
            &mut read.parameters,
            &read.nodes,
            lanes.iter().chain(supplemental_config_lanes.iter()),
        )?;
        crate::resolved_features::projections::type_display_relation_parameters(
            &mut read.parameters,
            &read.nodes,
            &lanes,
        )?;
        crate::history::configuration::convert_refined_configuration_values(
            &mut read,
            &refined_lengths,
        );
        crate::history::configuration::align_configuration_parameter_kinds(&mut read);
        complete_resolved_configuration_parameter_snapshots(&mut read);
    }
    let mut plane_bindings =
        crate::resolved_features::compact_reference_planes::PlaneBindings::default();
    let mut support_faces = Vec::new();
    if modeling {
        let mut sketch_streams_given_up = Vec::new();
        let projected = crate::resolved_features::sketch_projection::sketches(
            ctx,
            scan,
            &mut annotations,
            &mut pmi_losses,
            &mut sketch_streams_given_up,
        )?;
        read.sketches = projected.sketches;
        read.sketch_entities = projected.entities;
        read.sketch_constraints = projected.constraints;
        support_faces = projected.support_faces;
        retention.give_up(sketch_streams_given_up);
        crate::resolved_features::profiles::bind_sketch_profiles(
            &mut read.nodes,
            crate::resolved_features::profiles::SketchArenas {
                sketches: &mut read.sketches,
                sketch_entities: &mut read.sketch_entities,
                sketch_constraints: &mut read.sketch_constraints,
                annotations: &mut annotations,
            },
            &read.parameters,
            &histories,
            &lanes,
            &exact_profiles,
        );
        pmi_losses.extend(
            crate::resolved_features::bindings::bind_unresolved_detached_sketch_objects(
                ctx,
                &read.nodes,
                &histories,
                &mut supplemental_config_lanes,
                &lanes,
                linear,
            )?,
        );
        plane_bindings.extend(
            crate::resolved_features::profiles::project_compact_sketch_profiles_with_cache(
                ctx,
                &mut read.nodes,
                &mut read.sketches,
                crate::resolved_features::profiles::CompactSketchEntities {
                    projected: &mut read.sketch_entities,
                    texts: &mut read.sketch_texts,
                },
                &histories,
                crate::resolved_features::lane_cache::CachedLanes {
                    lanes: &lanes,
                    context: crate::resolved_features::lane_cache::CachedLaneContext {
                        exact: Some(&exact_profiles),
                        ..Default::default()
                    },
                },
                &mut pmi_losses,
            )?,
        );
    }
    // Marker-backed sketches can originate in either lane family. Their
    // geometry and constraints must use the same complete lane set.
    lanes.extend(supplemental_config_lanes);
    let all_lanes = lanes;
    crate::resolved_features::split_body::enrich(ctx, &mut histories, &all_lanes, &mut pmi_losses)?;
    let sketch_lanes = all_lanes.as_slice();
    let lane_cache = modeling.then(|| {
        crate::resolved_features::lane_cache::LaneScanCache::new(&histories, sketch_lanes)
    });
    let (mut relation_points, unbound_readings, outside_profile) = if let Some(lane_cache) =
        &lane_cache
    {
        crate::resolved_features::sketch_lists::report_unread_splines(
            sketch_lanes,
            lane_cache,
            &|lane| exact_profiles.known_tags(lane),
            &mut pmi_losses,
        );
        crate::resolved_features::sketch_lists::report_assumed_spline_lists(
            sketch_lanes,
            lane_cache,
            &|lane| exact_profiles.known_tags(lane),
            &mut pmi_losses,
        );
        crate::resolved_features::sketch_lists::report_unread_record_heads(
            sketch_lanes,
            lane_cache,
            &mut pmi_losses,
        );
        (read.spatial_sketches, read.spatial_sketch_entities) =
            crate::resolved_features::markers::spatial_sketches(
                &mut read.nodes,
                &histories,
                sketch_lanes,
                Some(lane_cache),
            );
        let mut held_handles = crate::resolved_features::profiles::HeldMarkerGeometry::default();
        let solid_edges = crate::resolved_features::stream_readings::SolidEdges::new(
            &brep.edges,
            &brep.vertices,
            &brep.points,
            &brep.curves,
        );
        plane_bindings.extend(
            crate::resolved_features::profiles::project_marker_backed_sketches_with_cache(
                crate::resolved_features::lane_cache::CachedLaneContext {
                    cache: Some(lane_cache),
                    plane_frames: None,
                    exact: Some(&exact_profiles),
                },
                ctx,
                &mut read.nodes,
                &mut read.sketches,
                crate::resolved_features::profiles::MarkerSketchEntities {
                    projected: &mut read.sketch_entities,
                    held: &mut held_handles,
                    texts: &mut read.sketch_texts,
                },
                crate::resolved_features::profiles::MarkerSources {
                    histories: &histories,
                    lanes: sketch_lanes,
                    solid: &solid_edges,
                },
                &mut pmi_losses,
            )?,
        );
        crate::resolved_features::profiles::project_sketch_block_profiles(
            &mut read.nodes,
            &mut read.sketches,
            &mut read.sketch_entities,
            &histories,
            sketch_lanes,
        );
        crate::history::bind::bind_unique_sketch_feature(
            &mut read.nodes,
            &read.sketches,
            &histories,
        );
        pmi_losses.extend(crate::history::bind::reused_contours_note(
            &read.nodes,
            &read.sketches,
        ));
        crate::resolved_features::component_paths::project_dissected_sketches(
            &mut read.nodes,
            &histories,
        );
        crate::resolved_features::dimensions::project_dimensioned_sketch_geometry(
            &mut read.sketch_entities,
            &read.sketches,
            &brep.surfaces,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        )?;
        crate::resolved_features::dimensions::project_marker_dimensioned_circles(
            &mut read.sketch_entities,
            &mut read.sketches,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        )?;
        let relation_points =
            crate::resolved_features::relation_geometry::project_relation_point_geometry(
                &mut read.sketch_entities,
                &read.sketches,
                &read.nodes,
                sketch_lanes,
                &solid_edges,
            );
        crate::resolved_features::dimensions::project_relation_point_dimensioned_circles(
            &mut read.sketch_entities,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        )?;
        crate::resolved_features::relation_geometry::project_relation_solved_line_geometry(
            &mut read.sketch_entities,
            &read.sketches,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        )?;
        crate::resolved_features::relation_geometry::project_relation_solved_point_geometry(
            ctx,
            &mut read.sketch_entities,
            &read.sketches,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        )?;
        let crate::resolved_features::profiles::Finalized {
            unbound_readings,
            outside_profile,
        } = crate::resolved_features::profiles::finalize_unread_marker_entities(
            &mut read.sketch_entities,
            held_handles,
            &mut pmi_losses,
        );
        crate::resolved_features::relation_geometry::project_relation_bindings_with_cache(
            ctx,
            &mut read.sketch_constraints,
            &read.sketches,
            &read.nodes,
            &read.sketch_entities,
            &read.parameters,
            crate::resolved_features::lane_cache::CachedLanes {
                lanes: sketch_lanes,
                context: crate::resolved_features::lane_cache::CachedLaneContext {
                    cache: Some(lane_cache),
                    plane_frames: None,
                    exact: Some(&exact_profiles),
                },
            },
        )?;
        crate::resolved_features::relation_geometry::project_spatial_relation_bindings(
            &mut read.spatial_sketch_constraints,
            &mut read.spatial_sketch_entities,
            &read.spatial_sketches,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        );
        (relation_points, unbound_readings, outside_profile)
    } else {
        Default::default()
    };
    crate::resolved_features::sketch_projection::note_support_faces(
        &support_faces,
        &read.sketches,
        &mut pmi_losses,
    );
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
    let mut model_attributes = std::mem::take(&mut brep.attributes);
    model_attributes.extend(attributes);
    ir.model.attributes = model_attributes;

    let brep_entities = brep.neutral_entity_count()?;
    let topology = solid.then(|| Topology::new(&mut brep));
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
    ir.model.tessellations.append(&mut brep.tessellations);
    *admitted_entities = brep_entities;
    if modeling {
        read.sweep_paths = crate::resolved_features::sweeps::sweeps(
            &read.nodes,
            &histories,
            &all_lanes,
            crate::resolved_features::sweeps::Geometry {
                sketches: &read.sketches,
                entities: &mut read.sketch_entities,
                spatial_entities: &mut read.spatial_sketch_entities,
            },
            &mut pmi_losses,
            &|lane| exact_profiles.known_tags(lane),
        );
    }
    let given_up_configurations =
        configurations_given_up(&read.configurations, scan, &given_up_partitions);
    let active_given_up = container::active_configuration_index(scan)
        .is_some_and(|index| given_up_partitions.contains(&index));
    let (current_bodies, stored_bodies) =
        configuration_body_roles(&ir, &configuration_bodies, active_given_up);
    let stored_partitions = stored_body_partitions(&configuration_bodies, &stored_bodies);
    if solid {
        assign_configuration_bodies(
            &mut read.configurations,
            ir.source.as_ref(),
            configuration_bodies,
            Some(scan),
        )?;
    } else {
        bind_active_configuration_partition(&mut read.configurations, ir.source.as_ref());
    }
    mark_active_configuration(&mut read.configurations, ir.source.as_ref());
    if let Some(lane_cache) = &lane_cache {
        let (configuration_losses, configuration_points) =
            crate::history::configuration::project_configuration_sketch_states_with_cache(
                ctx,
                &mut ir,
                crate::history::configuration::ConfigurationSketchSources {
                    read: &mut read,
                    histories: &histories,
                    exact: &exact_profiles,
                },
                crate::resolved_features::lane_cache::CachedLanes {
                    lanes: &all_lanes,
                    context: crate::resolved_features::lane_cache::CachedLaneContext {
                        cache: Some(lane_cache),
                        plane_frames: None,
                        exact: Some(&exact_profiles),
                    },
                },
                &mut annotations,
                &mut plane_bindings,
            )?;
        pmi_losses.extend(configuration_losses);
        relation_points.extend(configuration_points);
        pmi_losses.extend(relation_points.into_notes());
        crate::resolved_features::stream_readings::note_stream_readings(
            &read,
            &unbound_readings,
            &mut pmi_losses,
        );
    }
    let face_identities = topology
        .as_ref()
        .map_or(&[][..], |topology| &topology.face_identities);
    ir.model.pmi.extend(crate::swift::annotations(
        ctx,
        scan,
        &mut annotations,
        topology.as_ref().map(|topology| &topology.identities),
        face_identities,
        &histories,
        &mut pmi_losses,
    )?);
    let native_appearance_plan = if solid {
        crate::appearance::visual_states::resolve(
            ctx,
            scan,
            crate::appearance::visual_states::Inputs {
                geometry: &ir.geometry,
                read: &read,
                histories: &histories,
                lanes: &all_lanes,
                faces: &brep.native_face_identities,
                bodies: &brep.native_body_identities,
            },
        )?
    } else {
        crate::appearance::visual_states::Plan::default()
    };
    let mut native = crate::native::SldprtNative {
        feature_histories: histories,
        feature_input_lanes: all_lanes,
        pmi_dimensions,
    };
    if solid {
        assign_native_configuration_indices(&read.configurations, &mut native);
    }
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        admitted_entities,
        "admit SLDPRT entities",
    )?;
    if ctx.wants_native("sldprt") {
        native.store(ctx, ir.native.own_mut(token))?;
    }
    let mut appearance_ids: HashSet<AppearanceId, FastBuildHasher> = ir
        .model
        .appearances
        .iter()
        .map(|row| row.id.clone())
        .collect();
    let mut binding_ids: HashSet<AppearanceBindingId, FastBuildHasher> = ir
        .model
        .appearance_bindings
        .iter()
        .map(|row| row.id.clone())
        .collect();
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
        if appearance_ids.insert(id.clone()) {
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
            if binding_ids.insert(binding_id.clone()) {
                ir.model.appearance_bindings.push(AppearanceBinding {
                    id: binding_id,
                    target: AppearanceTarget::Face(target).into(),
                    appearance: id,
                    precedence: None,
                    source_entity_id: Some(face_color.face_attr.to_string()),
                    visible: None,
                    channels: BTreeMap::new(),
                    native_ref: None,
                });
            }
        }
    }
    let appearance_definitions = if solid {
        crate::appearance::definitions(ctx, scan)?
    } else {
        Vec::new()
    };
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
        appearance_ids.insert(id.clone());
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
        });
    }
    let mut push = push_display_meshes(
        ctx,
        scan,
        display_sections,
        &mut ir,
        &mut annotations,
        &mut unknowns,
        &native_appearance_plan.feature_sources,
    )?;
    for appearance in &ir.model.appearances {
        appearance_ids.insert(appearance.id.clone());
    }
    for binding in &ir.model.appearance_bindings {
        binding_ids.insert(binding.id.clone());
    }
    let mut matched_feature_sources = native_appearance_plan.feature_sources.clone();
    for source in &push.matched_feature_sources {
        matched_feature_sources.insert(*source);
    }
    let persistent_face_bindings = push.persistent_face_bindings;
    let face_key_bindings = push.face_key_bindings;
    let conflicting_display_references = push.conflicting_display_references;
    let feature_appearance_sources = push.feature_appearance_sources;
    if solid {
        for start in push.withheld_reused_tags {
            pmi_losses.push(SldprtLossCode::TessellationReusedTagAmbiguous.note(format!(
            "sldprt display-face table at byte {start} carries conflicting reused class tags; its persistent join is withheld."
        )));
        }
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
        retain_unresolved_appearance(
            &mut ir,
            &unresolved,
            &mut appearance_ids,
            &mut binding_ids,
            &mut push.display_appearances,
        );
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
        retain_unresolved_appearance(
            &mut ir,
            unresolved,
            &mut appearance_ids,
            &mut binding_ids,
            &mut push.display_appearances,
        );
    }
    for assumed in &native_appearance_plan.assumed {
        pmi_losses.push(
            SldprtLossCode::AppearanceFaceTargetAssumed.note(assumed_face_target_message(assumed)),
        );
    }
    if solid {
        if let Some(message) = appearance_assignment_loss_message(
            &feature_appearance_sources,
            &matched_feature_sources,
            &conflicting_display_references,
        ) {
            pmi_losses.push(SldprtLossCode::AppearanceAssignmentUnresolved.note(message));
        }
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
        face_identities,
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
    if !solid && push.mesh_count > 0 {
        pmi_losses.push(
            SldprtLossCode::TessellationDisplayWithoutGeometry.note(format!(
                "{} DisplayLists tessellation mesh(es) transferred without B-rep geometry; ownership is unresolved and geometry_transferred is false.",
                push.mesh_count
            )),
        );
    }
    if native_appearance_plan.unresolved > 0 {
        pmi_losses.push(
            SldprtLossCode::NativeAppearanceScopeUnresolved.note(format!(
                "{} native appearance ownership or display-state relation(s) remain unresolved.",
                native_appearance_plan.unresolved
            )),
        );
    }
    let mut scoped_color_faces = Vec::new();
    let mut face_index_by_id: HashMap<FaceId, usize, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.geometry.faces.len(), FastBuildHasher::default());
    for (idx, face) in ir.geometry.faces.iter().enumerate() {
        face_index_by_id.entry(face.id.clone()).or_insert(idx);
    }
    for (face_index, (face_id, choice)) in native_appearance_plan.faces.iter().enumerate() {
        let Some(definition) = choice.definition.as_ref() else {
            continue;
        };
        let Some(&idx) = face_index_by_id.get(face_id) else {
            continue;
        };
        let face = &ir.geometry.faces[idx];
        if face.color.is_some() && choice.rank < 4 {
            continue;
        }
        let appearance = ensure_display_appearance(
            &mut ir,
            definition,
            choice.ordinal,
            &mut annotations,
            ScopedAppearanceOrigin::VisualState,
            &mut push.display_appearances,
        )?;
        ir.geometry.faces[idx].color = Some(definition.color);
        scoped_color_faces.push(face_id.clone());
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
    if solid {
        crate::metadata::mass_properties::append(
            ctx,
            scan,
            &mut ir,
            &read.configurations,
            &mut pmi_losses,
        )?;
    }
    let has_sketch = !modeling && part && has_profile_input(ctx, scan, &native.feature_histories)?;
    let mut omitted = Vec::new();
    if !geometry_only
        && !modeling
        && (has_sketch
            || native
                .feature_histories
                .iter()
                .any(|history| !history.features.is_empty()))
    {
        omitted.push(Product::ModelingHistory);
    }
    if part && !geometry_only && !ctx.wants(Product::StoredStates) && !stored_partitions.is_empty()
    {
        omitted.push(Product::StoredStates);
    }
    let projection = if let (Some(rollback), Some(equations)) = (rollback, equation_managers) {
        let mut tree_histories = native.feature_histories.clone();
        crate::history::enrich_design_classes(&mut tree_histories, &design_classes);
        let wrapped = {
            let current = crate::design_v11::faces_of(&ir.geometry, &current_bodies)
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            crate::brep::attrib::wrapped_face_lists(&ir.model.attributes, &current)
        };
        project_design(
            ctx,
            &mut ir,
            crate::design_v11::Part {
                read: &read,
                histories: &tree_histories,
                parameter_histories: &design_history.parameter_histories,
                configuration_samples: &design_history.configuration_samples,
                lanes: &native.feature_input_lanes,
                form_padding,
                witnessed: crate::design_v11::Witnessed {
                    patterns: &walked_patterns,
                    exact_profiles: &exact_profiles,
                },
                datums: &design_history.datums,
                configuration_datums: &design_history.configuration_datums,
                configuration_maps: &configuration_maps,
                sheet_allowances: &sheet_allowances,
                bodies: current_bodies,
                persistent: crate::design_v11::Persistent {
                    faces: &brep.native_face_identities,
                    wrapped: &wrapped,
                    bodies: &brep.native_body_identities,
                },
                body_modifiers: topology
                    .as_ref()
                    .map_or(&[][..], |topology| &topology.body_modifiers),
                length: length_unit,
                equations,
                length_places,
                rollback,
                outside_profile: &outside_profile,
                given_up_configurations: &given_up_configurations,
                scan: Some(&*scan),
                marks: &stored_marks,
                solves: &solves,
            },
            &mut pmi_losses,
        )?
    } else if part {
        let current = crate::design_v11::state_current_model(
            ctx,
            &mut ir,
            &read,
            &native,
            scan,
            has_sketch,
            current_bodies,
        )?;
        pmi_losses.extend(current.losses);
        crate::design_v11::Projection {
            retired: current.retired,
            ..Default::default()
        }
    } else {
        crate::design_v11::Projection::default()
    };
    drop(solves);
    drop(stored_marks);
    if !ctx.wants_native("sldprt") {
        store_referenced(ctx, token, &mut ir, &native, &mut referenced_annotations)?;
        annotations
            .append(referenced_annotations)
            .map_err(CodecError::from)?;
    }
    if !geometry_only {
        pmi_losses.extend(crate::cam::losses(ctx, scan)?);
        pmi_losses.extend(crate::cam::transfer(ctx, scan, &mut ir)?);
    }

    let mut unknown_index_by_id: HashMap<String, usize, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(unknowns.len(), FastBuildHasher::default());
    for (idx, record) in unknowns.iter().enumerate() {
        unknown_index_by_id
            .entry(record.id().as_str().to_owned())
            .or_insert(idx);
    }
    if solid {
        match scan {
            ScannedPart::Owned(scan) => {
                for source_block in &mut scan.blocks {
                    let member = container::Section::Block(source_block);
                    if geometry_only {
                        retention.unreplayed_states(member);
                    }
                    let id = member.native_id();
                    if unknown_index_by_id.contains_key(id.as_str()) {
                        continue;
                    }
                    crate::annotations::note_member_record(&mut annotations, member)?;
                    unknown_index_by_id
                        .entry(id.as_str().to_owned())
                        .or_insert(unknowns.len());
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
                    unknown_index_by_id
                        .entry(id.as_str().to_owned())
                        .or_insert(unknowns.len());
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
                        && unknown_index_by_id.contains_key(id.as_str())
                    {
                        continue;
                    }
                    crate::annotations::note_member_record(&mut annotations, member)?;
                    let bytes =
                        retained_copy(ctx, member.stored_payload(), "retain SLDPRT member")?;
                    unknown_index_by_id
                        .entry(id.as_str().to_owned())
                        .or_insert(unknowns.len());
                    unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
                }
            }
        }
    }
    let mut opaque_links = BTreeMap::<&str, Vec<String>>::new();
    for surface in &ir.geometry.surfaces {
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(record),
        })
        | SurfaceGeometry::Procedural {
            cache:
                Some(SolvedSurfaceGeometry::Unknown {
                    record: Some(record),
                }),
            ..
        } = &surface.geometry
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
        })
        | cadmpeg_ir::geometry::CurveGeometry::Procedural {
            cache:
                Some(SolvedCurveGeometry::Unknown {
                    record: Some(record),
                }),
            ..
        } = &curve.geometry
        {
            opaque_links
                .entry(record.as_str())
                .or_default()
                .push(curve.id.as_str().to_owned());
        }
    }
    for (record_id, links) in opaque_links {
        let Some(&idx) = unknown_index_by_id.get(record_id) else {
            return Err(CodecError::malformed(format_args!(
                "opaque geometry record {record_id} was not retained"
            )));
        };
        unknowns[idx].links_mut().extend(links);
    }
    preserve_source_image(ctx, scan, &mut annotations, &mut unknowns)?;
    if geometry_only {
        if !(read.nodes.is_empty()
            && read.parameters.is_empty()
            && read.sketches.is_empty()
            && read.spatial_sketches.is_empty()
            && read.configurations.is_empty())
        {
            retention.undelivered_embedded_design();
        }
        retired_states::retire(
            &mut ir,
            &mut read.configurations,
            &mut annotations,
            &mut unknowns,
            &projection.retired,
            &mut pmi_losses,
        );
    } else {
        finish_design_projection(
            &mut ir,
            &mut read.configurations,
            &mut annotations,
            &mut unknowns,
            projection,
            &mut pmi_losses,
        )?;
    }
    retired_states::drop_unstated(
        ctx,
        &mut ir,
        &mut read.configurations,
        &mut annotations,
        &mut unknowns,
        &stored_partitions,
        &mut pmi_losses,
    )?;
    drop_unstated_sketch_annotations(&ir, &read, &mut annotations);
    if !geometry_only {
        pmi_losses.extend(plane_bindings.note(&read.sketches));
        // Sort arenas for the order-sensitive loss scans that follow.
        ir.finalize();
    }
    Ok(BuiltIr {
        ir,
        read,
        annotations,
        unknowns,
        retention,
        pmi_losses,
        omitted,
        native,
    })
}

/// A standalone profile can be the only reason a file states a part root.
/// With no history or configuration to establish that root, check for a
/// bounded planar face. A nested transmit alone may be a solid or a face
/// whose entire boundary was given up.
fn has_profile_input(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    histories: &[crate::records::FeatureHistory],
) -> Result<bool, CodecError> {
    for section in scan.sections().filter(|section| {
        section
            .name()
            .is_some_and(|name| contains_ascii_case_insensitive(name, "resolvedfeatures"))
    }) {
        for stream in section.ps_streams() {
            if histories
                .iter()
                .any(|h| !h.features.is_empty() || !h.configurations.is_empty())
            {
                return Ok(true);
            }
            let source = section.source_stream();
            let Ok(model) = ctx.run_part(|| {
                decode_bodies(
                    ctx,
                    &[crate::brep::xt_host::BodyStream::new(
                        stream.payload.as_slice(),
                        &stream.header,
                        source
                            .clone()
                            .with_suffix(format_args!("@{}", stream.offset)),
                    )
                    .with_mesh_file(crate::parasolid::following_mesh_file(
                        section.ps_streams(),
                        stream.offset,
                    ))],
                    source,
                )
            })?
            else {
                continue;
            };
            if crate::resolved_features::sketch_projection::kernel_snapshot_kind(
                &stream.header,
                &model.bodies,
                model.stats.synthetic_body_grouping,
            )
            .is_some()
            {
                continue;
            }
            if model.faces.iter().any(|face| {
                face.loops.boundary().is_some()
                    && model.surfaces.iter().any(|surface| {
                        surface.id == face.surface
                            && matches!(
                                surface.geometry,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                            )
                    })
            }) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Keep the records that back neutral references even on a foreign write.
fn store_referenced(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    native: &crate::native::SldprtNative,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    let design = &ir.design;
    let mut ids = HashSet::new();
    macro_rules! references {
        ($($records:expr),+ $(,)?) => {
            $(ids.extend($records.iter().filter_map(|record| record.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)));)+
        };
    }
    references!(
        ir.model.pmi,
        design.features,
        design.configurations,
        design.parameters,
        design.sketches,
        design.sketch_entities,
        design.sketch_constraints,
        design.spatial_sketches,
        design.spatial_sketch_entities,
        design.spatial_sketch_constraints,
        design.sheet_metal_rules,
    );
    annotations.retain_entities(|id| ids.contains(id));
    if ids.is_empty() {
        return Ok(());
    }
    let namespace = ir.native.own_mut(token);
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    macro_rules! keep {
        ($arena:literal, $records:expr, $id:ident => $key:expr) => {{
            let mut records = $records.filter(|$id| ids.contains($key)).peekable();
            if records.peek().is_some() {
                namespace.set_arena_from(ctx, $arena, records)?;
            }
        }};
    }
    keep!("configurations", histories.iter().flat_map(|h| &h.configurations), row => row.id.as_str());
    keep!("features", histories.iter().flat_map(|h| &h.features), row => row.id.as_str());
    keep!("feature_input_scalars", lanes.iter().flat_map(|lane| &lane.scalars), row => row.id.as_str());
    if ctx.wants(Product::ModelingHistory) {
        keep!("feature_input_lanes", lanes.iter(), row => row.id.as_str());
        keep!("sketch_input_entities", lanes.iter().flat_map(|lane| &lane.sketch_entities), row => row.id());
        keep!("feature_input_relation_instances", lanes.iter().flat_map(|lane| &lane.relation_instances), row => row.id.as_str());
        keep!("feature_input_relation_bindings", lanes.iter().flat_map(|lane| &lane.relation_bindings), row => row.id.as_str());
    }
    keep!("pmi_dimensions", native.pmi_dimensions.iter(), row => row.id.as_str());
    Ok(())
}

/// Remove the annotations of the sketch records that the design read made
/// and that the design of `ir` does not state: a geometry decode and an
/// assembly state none of them.
fn drop_unstated_sketch_annotations(ir: &CadIr, read: &DesignRead, annotations: &mut Annotations) {
    let design = &ir.design;
    let stated = design
        .sketches
        .iter()
        .map(|sketch| sketch.id.as_str())
        .chain(
            design
                .sketch_entities
                .iter()
                .map(|entity| entity.id.as_str()),
        )
        .chain(
            design
                .sketch_constraints
                .iter()
                .map(|constraint| constraint.id.as_str()),
        )
        .chain(
            design
                .spatial_sketches
                .iter()
                .map(|sketch| sketch.id.as_str()),
        )
        .chain(
            design
                .spatial_sketch_entities
                .iter()
                .map(|entity| entity.id.as_str()),
        )
        .chain(
            design
                .spatial_sketch_constraints
                .iter()
                .map(|constraint| constraint.id.as_str()),
        )
        .collect::<HashSet<_>>();
    let unstated = read
        .sketches
        .iter()
        .map(|sketch| sketch.id.as_str())
        .chain(
            read.sketch_entities
                .iter()
                .map(|entity| entity.id().as_str()),
        )
        .chain(
            read.sketch_constraints
                .iter()
                .map(|constraint| constraint.id.as_str()),
        )
        .chain(
            read.spatial_sketches
                .iter()
                .map(|sketch| sketch.id.as_str()),
        )
        .chain(
            read.spatial_sketch_entities
                .iter()
                .map(|entity| entity.id().as_str()),
        )
        .chain(
            read.spatial_sketch_constraints
                .iter()
                .map(|constraint| constraint.id.as_str()),
        )
        .filter(|id| !stated.contains(id))
        .collect::<HashSet<_>>();
    if !unstated.is_empty() {
        annotations.retain_entities(|owner| !unstated.contains(owner));
    }
}

/// Build the design of a part with the rollback position its stored marks
/// give. A failed projection gives up the design as one part without changing
/// the document.
fn project_design(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    part: crate::design_v11::Part<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<crate::design_v11::Projection, CodecError> {
    let reported = losses.len();
    let result = ctx.run_part(|| {
        let stated = crate::design_v11::project(ctx, ir, part, losses)?;
        ctx.charge_entities(u64_from_index(stated.added), "admit SLDPRT design records")?;
        Ok(stated)
    })?;
    match result {
        Ok(mut projection) => {
            cadmpeg_ir::design::projection::name_sketch_owners(&mut projection.design, "sldprt");
            ir.design = std::mem::take(&mut projection.design);
            if let Some(root) = projection.root.take() {
                ir.model.product_definitions.push(root);
            }
            for external in std::mem::take(&mut projection.external) {
                let definitions = &mut ir.model.product_definitions;
                if !definitions.iter().any(|held| held.id == external.id) {
                    definitions.push(external);
                }
            }
            Ok(projection)
        }
        Err(error) => {
            losses.truncate(reported);
            losses.push(
                cadmpeg_ir::unknown::part::Cause::Undecoded
                    .note(format!("sldprt v11 design layer is not stated: {error}")),
            );
            Ok(crate::design_v11::Projection::default())
        }
    }
}

fn finish_design_projection(
    ir: &mut CadIr,
    configurations: &mut [Configuration],
    annotations: &mut Annotations,
    unknowns: &mut [UnknownRecord],
    projection: crate::design_v11::Projection,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    retired_states::retire(
        ir,
        configurations,
        annotations,
        unknowns,
        &projection.retired,
        losses,
    );
    let replaced = projection
        .shared_point_relations
        .iter()
        .map(cadmpeg_ir::design::ids::SketchConstraintId::as_str)
        .collect::<HashSet<_>>();
    annotations.retain_provenance(|id| !replaced.contains(id));
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    builder.retain_exactness(|id| !replaced.contains(id));
    *annotations = builder.build();
    annotations
        .append(projection.annotations)
        .map_err(CodecError::from)?;
    Ok(())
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

/// The partition of each body of `stored`: the first partition that holds it.
fn stored_body_partitions(
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
    stored: &HashSet<cadmpeg_ir::ids::BodyId>,
) -> HashMap<cadmpeg_ir::ids::BodyId, usize> {
    let mut partitions = HashMap::new();
    for (index, bodies) in configuration_bodies {
        for body in bodies.iter().filter(|body| stored.contains(*body)) {
            partitions.entry(body.clone()).or_insert(*index);
        }
    }
    partitions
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

fn assign_native_configuration_indices(
    configurations: &[Configuration],
    native: &mut crate::native::SldprtNative,
) {
    for configuration in configurations {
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
) -> Result<SourceMeta, CodecError> {
    let mut attributes = BTreeMap::new();
    if let Some(version) = scan.version {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("outer_version"),
            format!("0x{version:08x}"),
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
    stats: &crate::brep::site::Stats,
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
    let mut losses = brep_losses(decoded);
    append_parasolid_container_losses(scan, &mut losses);
    append_swift_pmi_losses(ctx, scan, &mut losses)?;
    classification.append_losses(&mut losses);
    Ok({
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        ));
        body.coverage = crate::archive::coverage(scan, ctx)?;
        body.losses = losses;
        body.notes = notes;
        body
    })
}

/// The losses of a decoded Parasolid B-rep: its withheld and untyped content,
/// then the losses the builder charged.
pub(crate) fn brep_losses(decoded: &mut Brep) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut taken = decoded.take_losses();
    let s = &decoded.stats;
    let mut losses = Vec::new();
    let faces: std::collections::BTreeMap<_, _> = decoded
        .faces
        .iter()
        .map(|face| (&face.id, &face.shell))
        .collect();
    let loops: std::collections::BTreeMap<_, _> =
        decoded.loops.iter().map(|lp| (&lp.id, &lp.face)).collect();
    let mut uses = std::collections::BTreeMap::new();
    for coedge in &decoded.coedges {
        if let Some(shell) = loops
            .get(&coedge.owner_loop)
            .and_then(|face| faces.get(face))
        {
            *uses.entry((*shell, &coedge.edge)).or_insert(0usize) += 1;
        }
    }
    let unpaired = uses.values().filter(|count| **count != 2).count();
    if unpaired != 0 {
        losses.push(SldprtLossCode::TopologyShellEdgeUnpaired.note(format!(
            "{unpaired} shell edge(s) have other than two coedge uses; shell closure is not established."
        )));
    }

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
                cadmpeg_parasolid::xt::emitted::evaluate::SURFACE_SOLVER_LOCAL_WORK,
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
    losses
}

/// The note of the derived body hierarchies, naming where their bodies take
/// their kind.
fn derived_note(kind: crate::brep::site::DerivedKind) -> String {
    let crate::brep::site::DerivedKind {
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
    if let Some(version) = scan.version {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("outer_version"),
            format!("0x{version:08x}"),
        );
    }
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

#[derive(Clone, Copy)]
struct DesignHistoryInput<'a> {
    histories: &'a [crate::records::FeatureHistory],
    lanes: &'a [crate::records::FeatureInputLane],
    supplemental_lanes: &'a [crate::records::FeatureInputLane],
    pmi_dimensions: &'a [crate::records::PmiDimension],
    design_classes: &'a crate::history::DesignClasses,
    walked_starts: &'a crate::resolved_features::extrusion_start::WalkedStartTags,
}

/// What the design reads of the history with the lanes.
#[derive(Default)]
struct DesignHistory {
    read: DesignRead,
    parameter_histories: Vec<crate::records::FeatureHistory>,
    configuration_samples: crate::history::configuration::ConfigurationSamples,
    datums: crate::resolved_features::datums::Datums,
    configuration_datums: Vec<(
        cadmpeg_ir::design::ids::ConfigurationId,
        crate::resolved_features::datums::Datums,
    )>,
}

fn project_design_history(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: DesignHistoryInput<'_>,
    scan: &ContainerScan,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<DesignHistory, cadmpeg_core::CodecError> {
    let DesignHistoryInput {
        histories,
        lanes,
        supplemental_lanes,
        pmi_dimensions,
        design_classes,
        walked_starts,
    } = input;
    if !ctx.wants(Product::ModelingHistory) {
        ir.model.pmi = crate::history::project::project_notes(histories)?;
        let datums = crate::resolved_features::datums::Datums::default();
        return Ok(DesignHistory {
            read: DesignRead {
                nodes: crate::design_read::nodes::read(histories, &datums, lanes)?,
                configurations: crate::design_read::configurations::read(histories)?,
                parameters: crate::history::parameters::project_parameters(ctx, histories)?,
                ..DesignRead::default()
            },
            datums,
            ..DesignHistory::default()
        });
    }
    let part = crate::history::configuration::PartStatement {
        length_unit: crate::design_v11::length_unit(scan),
        version: crate::container::part_version(scan),
    };
    let mut semantic_projection = histories.to_vec();
    crate::history::enrich_design_classes(&mut semantic_projection, design_classes);
    let (datums, notes) = crate::history::configuration::enrich_history_semantic(
        ctx,
        &mut semantic_projection,
        lanes,
        supplemental_lanes,
        pmi_dimensions,
        crate::history::configuration::HistoryEnrichment::Read(walked_starts),
        part,
    )?;
    losses.extend(notes);
    ir.model.pmi = crate::history::project::project_notes(histories)?;
    losses.extend(datums.offset_sides.losses());
    losses.extend(datums.plane_form_losses());
    let configurations = crate::design_read::configurations::read(&semantic_projection)?;
    let mut parameter_projection = histories.to_vec();
    crate::resolved_features::direct_edits::enrich_history_move_face_translations(
        &mut parameter_projection,
        lanes,
    );
    let selectors = configurations
        .iter()
        .map(Configuration::selector)
        .collect::<Vec<_>>();
    if let Some(active) = active_configuration_position(ir.source.as_ref(), &selectors) {
        if let Some((_, lane)) = crate::history::configuration::configuration_lane_assignments(
            configurations.iter().map(Configuration::slot),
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
        enrich_history_cosmetic_thread_diameters_without_hole_constructions(&mut parameter_projection, lanes, |_, _| {});
    let nodes = crate::design_read::nodes::read(&semantic_projection, &datums, lanes)?;
    crate::pmi::enrich_history_parameters_with_nodes(
        &mut parameter_projection,
        pmi_dimensions,
        &nodes,
    );
    let parameters = crate::history::parameters::project_parameters(ctx, &parameter_projection)?;
    let projection = crate::history::configuration::project_configuration_design_states(
        ctx,
        &parameters,
        crate::history::configuration::ConfigurationSources {
            configurations: &configurations,
            histories,
            lanes,
            pmi_dimensions,
            part,
            nodes: &nodes,
            walked_starts,
        },
    )?;
    if projection.unprojected > 0 {
        losses.push(
            crate::history::configuration::configuration_projection_capped_loss(
                projection.unprojected,
                crate::history::configuration::configuration_projection_work_limit(
                    configurations.len(),
                    histories,
                ),
            ),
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
    Ok(DesignHistory {
        read: DesignRead {
            nodes,
            configuration_nodes: projection.nodes,
            configurations,
            parameters,
            values: projection.values,
            ..DesignRead::default()
        },
        parameter_histories: parameter_projection,
        configuration_samples: projection.observed,
        datums,
        configuration_datums: projection.datums,
    })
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

/// Gives each configuration whose lane states values the value of each
/// parameter that no other parameter drives.
fn complete_resolved_configuration_parameter_snapshots(read: &mut DesignRead) {
    for values in read.values.values_mut() {
        for parameter in &read.parameters {
            let Some(value) = parameter.value.as_ref() else {
                continue;
            };
            if !parameter.dependencies.is_empty() || values.contains_key(&parameter.id) {
                continue;
            }
            values.insert(parameter.id.clone(), value.clone());
        }
    }
}

fn mark_active_configuration(
    configurations: &mut [Configuration],
    source: Option<&cadmpeg_ir::document::SourceMeta>,
) {
    let selectors = configurations
        .iter()
        .map(Configuration::selector)
        .collect::<Vec<_>>();
    let selected = active_configuration_position(source, &selectors);
    for (position, configuration) in configurations.iter_mut().enumerate() {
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

fn assign_configuration_bodies(
    configurations: &mut Vec<Configuration>,
    source: Option<&cadmpeg_ir::document::SourceMeta>,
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
        for configuration in &mut *configurations {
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
    for source_index in configurations
        .iter()
        .filter_map(|configuration| configuration.source_index)
    {
        if let Some(count) = source_counts.get_mut(&source_index) {
            *count += 1;
        } else {
            source_counts.insert(source_index, 1);
        }
    }
    for configuration in &mut *configurations {
        let Some(source_index) = configuration.source_index else {
            continue;
        };
        if source_counts.get(&source_index) == Some(&1) {
            // A native record without a decoded partition keeps its body
            // membership unresolved instead of resolving to an empty set.
            if let Some(bodies) = partition_map.remove(&source_index) {
                configuration.bodies =
                    Some(cadmpeg_ir::members::DistinctMembers::try_from(bodies)?);
            }
        }
    }
    if !scan.is_some_and(container::has_manifest_configuration_rows) {
        if let Some((active_index, position)) =
            bind_active_configuration_partition(configurations, source)
        {
            if let Some(bodies) = partition_map.remove(&active_index) {
                configurations[position].bodies =
                    Some(cadmpeg_ir::members::DistinctMembers::try_from(bodies)?);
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
        let ordinal = match configurations
            .iter()
            .map(|configuration| configuration.ordinal)
            .max()
        {
            Some(highest) => highest.checked_add(1).ok_or_else(|| {
                CodecError::malformed("SLDPRT partition configuration ordinal overflows")
            })?,
            None => 0,
        };
        configurations.push(Configuration {
            id: cadmpeg_ir::design::ids::ConfigurationId::compose(
                &cadmpeg_ir::identity_namespace!("sldprt", "model", "configuration"),
                cadmpeg_ir::identity_key!("partition:").then(source_index),
            ),
            ordinal,
            active: false,
            source_index: Some(source_index),
            name: name.into(),
            material: None,
            properties: std::collections::BTreeMap::new(),
            bodies: Some(cadmpeg_ir::members::DistinctMembers::try_from(bodies)?),
            native_ref: None,
        });
    }
    Ok(())
}

/// Bind the active partition to the configuration the document selects as
/// active, by its name or as the lone configuration without an index, when
/// no configuration holds that partition, without inferring body membership.
fn bind_active_configuration_partition(
    configurations: &mut [Configuration],
    source: Option<&cadmpeg_ir::document::SourceMeta>,
) -> Option<(u32, usize)> {
    let active_index = source
        .and_then(|source| source.attributes.get("active_parasolid_block"))
        .and_then(|section| crate::container::configuration_index(section))
        .and_then(|index| u32::try_from(index).ok())?;
    if configurations
        .iter()
        .any(|configuration| configuration.source_index == Some(active_index))
    {
        return None;
    }
    let selectors = configurations
        .iter()
        .map(Configuration::selector)
        .collect::<Vec<_>>();
    let position = active_configuration_position(source, &selectors)?;
    if configurations[position].source_index.is_some() {
        return None;
    }

    // The container's active block and the selected configuration establish
    // the partition identity even when that block yielded no decoded body
    // list. Body membership remains unresolved until a decoded partition
    // supplies its body identities.
    configurations[position].source_index = Some(active_index);
    Some((active_index, position))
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
    if ir.model.pmi.iter().any(crate::swift::supplies) {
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
    model
        .appearance_bindings
        .retain(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)));
    let used: std::collections::HashSet<_> = model
        .appearance_bindings
        .iter()
        .map(|binding| &binding.appearance)
        .collect();
    model
        .appearances
        .retain(|appearance| used.contains(&appearance.id));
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

    let used: std::collections::HashSet<_> = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)))
        .map(|binding| &binding.appearance)
        .collect();
    let mut appearance_partition =
        digest_partition::DigestPartition::split(&mut ir.model.appearances, |appearance| {
            used.contains(&appearance.id)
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
        }
    }

    fn binding(id: &str, target: AppearanceTarget, appearance: &str) -> AppearanceBinding {
        AppearanceBinding {
            id: AppearanceBindingId::mint(id).unwrap(),
            target: target.into(),
            appearance: AppearanceId::mint(appearance).unwrap(),
            precedence: None,
            source_entity_id: None,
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
    let mut normalized = CadIr::empty();
    normalized.tolerances = tolerances;
    normalized.geometry = geometry;
    normalized.model = model;
    normalized.geometry.bodies.iter_mut().for_each(|body| {
        body.name = None;
        body.color = None;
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

    Ok({
        let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            false,
        ));
        body.coverage = crate::archive::coverage(scan, ctx)?;
        body.losses = losses;
        body.notes = notes;
        body
    })
}

fn append_parasolid_container_losses(
    scan: &ContainerScan<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for deviation in &scan.noncanonical {
        losses.push(SldprtLossCode::ContainerNoncanonical.note(deviation.clone()));
    }
    for stream in &scan.compound_streams {
        if let Some(count) = stream.count_mismatch {
            losses.push(SldprtLossCode::ContainerBodyCountMismatch.note(format!(
                "{}: the u32 count before the implode member is {count}; the member explodes \
                 to {} bytes.",
                stream.path.as_str(),
                stream.decoded_payload.as_ref().map_or(0, Vec::len),
            )));
        }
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
