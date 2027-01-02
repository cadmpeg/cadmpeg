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
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::assembly::root_definition_id;
use crate::brep::site::append_topology_record_losses;
use crate::brep::site::bind_opaque_geometry;
use crate::container::active_configuration_position;
use crate::container::order_partition_streams;
use crate::native::SldprtNative;
use crate::parasolid::is_local_bodies_section;
use crate::retired_states;
use crate::writer::sort_arenas;
use crate::writer::RetainedSource;
use cadmpeg_core::decode::DecodeArena;
use cadmpeg_ir::codec::write::kept_source::ReadOnce;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, DecodeDepth, Product, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, FaceId, UnknownId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::SourceMeta;

use crate::design_read::configurations::Configuration;
use crate::design_read::nodes::Role;
use crate::design_read::DesignRead;
use crate::loss::SldprtLossCode;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

mod no_body;
mod retention;

use crate::ascii_case::contains_ascii_case_insensitive;
use crate::container::configuration_index;

use crate::assembly::ComponentSites;
use crate::brep::feature_source::FeatureSourceId;
use crate::brep::site::{Brep, Stats};
use crate::brep::xt_host::{decode_bodies, decode_bodies_with_solves};
use crate::container::{self, ActiveParasolidSite, ContainerScan};
use crate::parasolid::StreamHeader;
use crate::records::{ObjectId, SketchInputEntity};
use crate::resolved_features::scalars::FeatureObjectNames;
use crate::resolved_features::stream_votes;
use crate::sole::unanimous_by;
use crate::writer::digests::{brep_digest, LocalDigest};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::xt::emitted::replay_solves::ReplaySolves;

#[derive(Default)]
struct DecodedBrep {
    metadata_header: Option<StreamHeader>,
    brep: Brep,
    configuration_bodies: Vec<(usize, Vec<cadmpeg_ir::ids::BodyId>)>,
    given_up_partitions: BTreeSet<usize>,
    /// Whether the decode read each body that the sites store.
    bodies_complete: bool,
    /// Whether the active configuration's body section states that the part
    /// has no body.
    no_body_stated: bool,
    solves: ReplaySolves,
}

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
    if container::is_drawing(&scan) {
        let decode_digest = Sha256Digest::digest(scan.source_image);
        let classification = crate::dialect::classify_layers(&scan)?;
        let mut source_losses = Vec::new();
        let source = source_meta(&scan, &classification, None, None, &mut source_losses)?;
        let output = crate::drawing::decode(
            ctx,
            &scan,
            &classification,
            source,
            root_definition_id(),
            source_losses,
        )?;
        let mut annotations = Annotations::default();
        let mut unknowns = Vec::new();
        preserve_source_image(ctx, &scan, &mut annotations, &mut unknowns)?;
        let mut retention = retention::Retention::default();
        retention.give_up(output.given_up);
        let decoded = decode_result(
            ctx,
            decode_digest,
            output.ir,
            output.body,
            annotations,
            unknowns,
            retention,
        )?;
        return Ok((decoded, output.read));
    }
    let assembly = crate::assembly::read(ctx, &scan)?;
    let placed = assembly
        .as_ref()
        .map(crate::assembly::AssemblyProjection::component_sites)
        .unwrap_or_default();
    let part = assembly
        .as_ref()
        .is_none_or(crate::assembly::AssemblyProjection::keeps_design);
    let is_assembly = assembly.is_some();
    let (mut decoded, read) = decode_scan(ctx, token, scan, &placed, part, is_assembly)?;
    let without_history = part && !ctx.wants(Product::ModelingHistory);
    // The components below give the root every body that no definition has.
    let part_bodies = without_history
        .then(|| {
            let definitions = &decoded.ir.model.product_definitions;
            let root = definitions.iter().find(|definition| definition.is_root())?;
            Some(root.bodies.iter().cloned().collect())
        })
        .flatten();
    if let Some(assembly) = assembly {
        assembly.apply(ctx, token, &mut decoded)?;
        repoint_assembly_cam_setups(&mut decoded);
    }
    let current = if without_history {
        part_bodies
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
        cadmpeg_ir::ExternalDocument::default(),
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
    placed: &ComponentSites,
    part: bool,
    is_assembly: bool,
) -> Result<(Decoded, DesignRead), CodecError> {
    decode_scan_with_workers(
        ctx,
        token,
        scan,
        placed,
        part,
        is_assembly,
        cadmpeg_core::parallelism(),
    )
}

fn decode_scan_with_workers(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    mut scan: ScannedPart<'_, '_>,
    placed: &ComponentSites,
    part: bool,
    is_assembly: bool,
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
    let container_entities = u64_from_index(scan.compound_streams.len());
    ctx.charge_entities(container_entities, "admit SLDPRT container entities")?;
    let mut admitted_entities = 0_u64;

    if ctx.container_only() {
        let mut source_losses = Vec::new();
        let (ir, annotations, unknowns, mut retention) =
            build_container_ir(ctx, &scan, &classification, &mut source_losses)?;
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
        crate::swift::append_unsupported_annotation_losses(ctx, &scan, &mut report.losses)?;
        report.losses.append(&mut source_losses);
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
    // The assembly reports the sections whose names it reads where it places components.
    let cut = scan
        .sections()
        .filter(|section| {
            section.name().is_some_and(|name| {
                container::is_cut_component_section(name)
                    && (placed.changed.is_none()
                        || container::component_body_section(name).is_none())
            })
        })
        .map(container::Section::site_key)
        .collect::<BTreeSet<_>>()
        .len();
    if cut > 0 {
        fallback_losses.push(SldprtLossCode::AssemblyCutComponentsNotPlaced.note(format!(
            "features of the assembly change {cut} component(s), and the file does not state \
             which; each keeps the shape of its part file."
        )));
    }
    let (decoded, overlapped) = if streams.is_empty() && placed.is_empty() {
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
                    placed,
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
                    placed,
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
    let no_body_stated = !is_assembly
        && decoded
            .as_ref()
            .is_some_and(|(decoded, _)| decoded.no_body_stated);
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
        None => build_container_report(
            ctx,
            &scan,
            &classification,
            container::notes(&scan),
            ir.model.tessellations.len(),
            parasolid_owner_unread,
            site_given_up,
        )?,
    };
    report.losses.append(&mut fallback_losses);
    report.losses.append(&mut pmi_losses);
    append_tessellation_losses(&ir, &mut report);
    append_mesh_body_losses(&ir, &native, &mut report);
    if no_body_stated {
        append_no_body_note(&ir, &mut report);
    }
    if skipped_deltas {
        report.omit(Product::StoredStates);
    }
    for product in omitted {
        report.omit(product);
    }
    if ctx.wants(Product::ModelingHistory) {
        design_losses(ctx, &ir, &read, &mut report, Some(&native))?;
        name_timeline_features(&ir, &mut report.losses);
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

/// Makes a loss about a history record that the timeline holds as a feature name that feature.
/// A record without a feature keeps its own id.
fn name_timeline_features(ir: &CadIr, losses: &mut [cadmpeg_ir::report::loss::LossNote]) {
    let features = ir
        .design
        .features
        .iter()
        .filter_map(|feature| Some((feature.native_ref.as_ref()?.as_str(), feature.id.as_str())))
        .collect::<HashMap<_, _>>();
    for loss in losses {
        loss.map_subjects(|id| features.get(id).copied().unwrap_or(id).to_owned());
    }
}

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
        .filter(|mesh| {
            mesh.of.faces().is_empty()
                && !matches!(mesh.of, cadmpeg_ir::tessellation::Meshed::Definition { .. })
        })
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

/// Whether the node that follows a folder named `opening` in stream order is its end tag, so
/// the folder holds no node.
fn closes_at_once(opening: Option<&str>, next: Option<&str>) -> bool {
    let closed = next.and_then(|next| next.strip_suffix(crate::history::classify::END_TAG_SUFFIX));
    closed.is_some() && closed == opening
}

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
            .filter(|class| class.name == GRAPHICS_FOLDER_CLASS)
            .any(|class| {
                let after = lane.names.iter();
                let mut after = after.filter(|name| name.offset > class.offset);
                !closes_at_once(
                    after.next().map(|name| &*name.value),
                    after.next().map(|name| &*name.value),
                )
            })
    }) || native.feature_histories.iter().any(|history| {
        let features = history.features.iter();
        features
            .enumerate()
            .filter(|(_, feature)| feature.input_class.as_deref() == Some(GRAPHICS_FOLDER_CLASS))
            .any(|(at, feature)| {
                let next = at
                    .checked_add(1)
                    .and_then(|next| history.features.get(next));
                !closes_at_once(Some(&feature.name), next.map(|next| &*next.name))
            })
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

fn append_no_body_note(ir: &CadIr, report: &mut DecodeBody) {
    let mesh_body = SldprtLossCode::GeometryMeshBodyNotTransferred.kind();
    if ir.geometry.bodies.is_empty() && report.losses.iter().all(|loss| loss.code != mesh_body) {
        report
            .losses
            .push(SldprtLossCode::GeometryNoBodyStated.note(
            "The body section of the active configuration was read to its end and holds no body.",
        ));
    }
}

pub(crate) fn repoint_assembly_cam_setups(decoded: &mut Decoded) {
    let Some(root) = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .map(|definition| definition.id.clone())
    else {
        return;
    };
    let part_root = root_definition_id();
    if root == part_root {
        return;
    }
    let mut repointed = false;
    for setup in &mut decoded.ir.process.setups {
        if setup.scope == part_root {
            setup.scope = root.clone();
            repointed = true;
        }
    }
    if repointed {
        // discarded-value: calling scope_entry ensures the assembly root has a design scope for the repointed CAM setup
        let _ = decoded.ir.scope_entry(&root);
    }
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
    if ctx.replaced_text() {
        body.losses.push(SldprtLossCode::MetadataTextReplaced.note(
            "a stored string holds a UTF-16 code unit that does not decode; U+FFFD stands for it",
        ));
    }
    let given_up = retention.take_given_up();
    retention.apply(&mut source_fidelity)?;
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn count_keys<K: Ord>(keys: impl IntoIterator<Item = K>) -> BTreeMap<K, usize> {
    let mut counts = BTreeMap::<K, usize>::new();
    for key in keys {
        let entry = counts.entry(key).or_default();
        if let Some(next) = entry.checked_add(1) {
            *entry = next;
        }
    }
    counts
}

fn sum_duplicate_counts<K>(counts: &BTreeMap<K, usize>) -> usize {
    let mut total = 0_usize;
    for &count in counts.values() {
        if count > 1 {
            if let Some(next) = total.checked_add(count) {
                total = next;
            }
        }
    }
    total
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
        crate::configuration::unresolved_configuration_lanes(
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
    let ambiguous_configuration_sources = sum_duplicate_counts(&configuration_source_counts);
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
    let ambiguous_configuration_names = sum_duplicate_counts(&configuration_name_counts);
    let ambiguous_configuration_ordinals = sum_duplicate_counts(&configuration_ordinal_counts);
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
    let mut incoherent_configuration_bodies = 0_usize;
    for configuration in &read.configurations {
        if has_incoherent_refs(
            configuration.bodies.as_deref().unwrap_or_default(),
            &model_body_ids,
        ) {
            if let Some(next) = incoherent_configuration_bodies.checked_add(1) {
                incoherent_configuration_bodies = next;
            }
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
    let duplicate_parameter_names = sum_duplicate_counts(&parameter_name_counts);
    let duplicate_parameter_ordinals = sum_duplicate_counts(&parameter_ordinal_counts);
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
            &native.feature_histories,
            &native.feature_input_lanes,
            crate::design_v11::active_slot(&native.feature_histories, ir.source.as_ref()),
            &crate::resolved_features::selections::edge_owners::records_with_named_edges(
                &ir.design.features,
            ),
        ),
        None => 0,
    };
    if refused_edge_terminals > 0 {
        report.losses.push(SldprtLossCode::FeatureEdgeTerminalUnresolved.note(format!(
            "{refused_edge_terminals} native edge selection(s) retain an unresolved terminal feature owner."
        )));
    }

    Ok(())
}

fn names_by_offset(
    names: &[crate::records::FeatureInputName],
) -> HashMap<u64, &crate::records::FeatureInputName> {
    let mut by_offset = HashMap::new();
    for name in names {
        by_offset.entry(name.offset).or_insert(name);
    }
    by_offset
}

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
    use crate::classification::native_object_class;
    use crate::classification::FeatureInputClassRole;
    use crate::records::classify;

    let features = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features);
    let unclassed_by_source = unclassed_features_by_source(features.clone());
    let unique_sources = cadmpeg_core::decode::unique_keys(
        features
            .clone()
            .filter_map(super::records::Feature::source_value),
    );
    let unique_bindings = cadmpeg_core::decode::unique_keys(
        features
            .clone()
            .filter_map(|feature| feature.source_value().zip(feature.input_class.as_deref())),
    );
    let unique_named_bindings =
        cadmpeg_core::decode::unique_keys(native.feature_input_lanes.iter().flat_map(|lane| {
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
                    let name_offset = class
                        .offset
                        .checked_add(6)
                        .and_then(|n| n.checked_add(u64_from_index(class.name.len())))?;
                    names.get(&name_offset).map(|&name| (lane, class, name))
                })
        })
        .filter(|(lane, class, name)| {
            let source_bound = name.object_id.and_then(ObjectId::value).is_some_and(|id| {
                unique_sources.contains(&id)
                    && (unique_bindings.contains(&(id, class.name.as_str()))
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
            let name_bound = unique_named_bindings.contains(&(
                lane.id.as_str(),
                name.id.as_str(),
                class.name.as_str(),
            ));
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
        .chain(
            read.row_relations
                .spatial
                .iter()
                .map(|row| row.row.as_str()),
        )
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

    let mut total: usize = 0;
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
                    && !read.row_relations.unapplied.contains(&relation.id)
                    && !read
                        .row_relations
                        .repeated_dimensions
                        .contains_key(&relation.id)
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
        let mut markers: usize = 0;
        for marker in &lane.sketch_entities {
            if marker
                .feature_ref
                .as_deref()
                .is_some_and(|feature_ref| sketch_feature_refs.contains(feature_ref))
                && !record_markers.contains(marker.id())
                && !read.row_relations.slot_records.contains(marker.id())
                && crate::resolved_features::typed_relations::marker_owns_constraint(
                    marker,
                    &markers_by_id,
                )
                && !projected.contains(marker.id())
            {
                if let Some(next) = markers.checked_add(1) {
                    markers = next;
                }
            }
        }
        let lane_key = lane.key();
        let of_another_object = lane
            .sketch_entities
            .iter()
            .filter(|marker| {
                marker
                    .feature_ref
                    .as_deref()
                    .is_some_and(|feature_ref| !sketch_feature_refs.contains(feature_ref))
            })
            .map(SketchInputEntity::offset)
            .collect::<HashSet<_>>();
        let unowned = |row: &&crate::design_read::relations::UnownedRow| {
            let of_sketch = row.feature.as_deref();
            let counts = of_sketch.is_none_or(|feature| sketch_feature_refs.contains(feature));
            row.applied
                && counts
                && !constraint_ids.contains(row.id.as_str())
                && !read.row_relations.repeated_rows.contains(&row.id)
        };
        let walked = read.row_relations.unowned.get(&lane.id);
        let walked = walked.map(|rows| rows.iter().filter(unowned).count());
        let scanned = || {
            relation_table::lane_tables(&lane.native_payload)
                .iter()
                .filter(|sketch| {
                    let mut points = sketch.points.iter().copied().map(u64_from_index);
                    !points.any(|point| of_another_object.contains(&point))
                })
                .flat_map(|sketch| &sketch.rows)
                .map(|row| relation_table::row_id(lane_key, row.offset))
                .filter(|id| !constraint_ids.contains(id.as_str()))
                .count()
        };
        let table_rows = walked.unwrap_or_else(scanned);
        for count in [instances, bindings, markers, table_rows] {
            if let Some(next) = total.checked_add(count) {
                total = next;
            }
        }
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
    cadmpeg_core::decode::repeated_keys(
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
    )
    .len()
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

/// The diagnostic of one face-scope appearance record whose target face is
/// assumed (`sldprt.md` §8).
fn assumed_face_target_message(assumed: &crate::appearance::AssumedFaceTarget) -> String {
    format!(
        "assumed appearance target: owner_class={} identity={} reason={} source_offset={} packed_hex={}",
        assumed.owner_class,
        assumed.identity,
        assumed.reason,
        assumed.source_offset,
        assumed.packed_hex
    )
}

fn annotation_target<'a>(
    wants_native: bool,
    annotations: &'a mut Annotations,
    referenced: &'a mut Annotations,
) -> &'a mut Annotations {
    if wants_native {
        annotations
    } else {
        referenced
    }
}

fn active_body_streams<'a>(scan: &'a ContainerScan<'_>) -> Vec<ActiveParasolidSite<'a>> {
    body_streams(scan, |name| {
        container::is_admissible_body_section_for(name, true)
            && !container::is_embedded_document(name)
    })
}

/// The body streams of the sections whose names `admits` accepts.
fn body_streams<'a>(
    scan: &'a ContainerScan<'_>,
    admits: impl Fn(&str) -> bool,
) -> Vec<ActiveParasolidSite<'a>> {
    let mut streams = Vec::new();
    for section in scan.sections() {
        if !admits(section.name().unwrap_or("")) {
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

/// Minimum byte length of one `Config-<N>-FeatureBodies/LocalBodies` entry
/// with an empty name and empty chained section (spec §3.3):
/// MFC `CString` header (4) + flag (4) + pad (1) + span (4) + zero (1) +
/// chain length (4).
const MIN_LOCAL_BODY_ENTRY_LEN: usize = 18;
/// The same without the name: one body of an entry.
const MIN_LOCAL_BODY_LEN: usize = 14;

/// One body of a `Config-<N>-FeatureBodies/LocalBodies` section (spec §3.3).
#[derive(Debug, PartialEq, Eq)]
struct LocalBodyEntry {
    /// The Imported feature that owns the body; `None` where the name is not
    /// well-formed UTF-16.
    feature: Option<String>,
    /// The state flag.
    flag: u32,
}

/// The offset of the stream, the state flag and the end of the body of a `LocalBodies` entry at
/// `at`.
fn local_body(payload: &[u8], at: usize) -> Option<(usize, u32, usize)> {
    let flag = View::u32_le_at(payload, at)?;
    let pad = *payload.get(at.checked_add(4)?)?;
    let section_span = View::u32_le_at(payload, at.checked_add(5)?)?;
    let zero = *payload.get(at.checked_add(9)?)?;
    let chain_len_at = at.checked_add(10)?;
    let chain_len = View::u32_le_at(payload, chain_len_at)?;
    if pad != 0 || zero != 0 || section_span != chain_len.checked_add(5)? {
        return None;
    }
    let next = chain_len_at
        .checked_add(4)?
        .checked_add(usize::try_from(chain_len).ok()?)?;
    (next <= payload.len()).then_some((chain_len_at, flag, next))
}

/// The bodies of a `LocalBodies` section, by the offset of their streams.
fn local_bodies_entries(payload: &[u8]) -> Option<BTreeMap<usize, LocalBodyEntry>> {
    let entry_count = usize::try_from(View::u32_le_at(payload, 0)?).ok()?;
    if entry_count > payload.len().checked_div(MIN_LOCAL_BODY_ENTRY_LEN)? {
        return None;
    }
    let mut entries = BTreeMap::new();
    let mut pos = 4usize;
    for _ in 0..entry_count {
        let feature = crate::framed_string::text_at(payload, pos).map(|(name, _)| name);
        pos = cadmpeg_core::mfc_string::text_range(payload, pos)?.end;
        let body = |(stream, flag)| {
            let feature = feature.clone();
            (stream, LocalBodyEntry { feature, flag })
        };
        if let Some((stream, flag, next)) = local_body(payload, pos) {
            entries.extend([body((stream, flag))]);
            pos = next;
            continue;
        }
        let bodies = usize::try_from(View::u32_le_at(payload, pos.checked_add(4)?)?).ok()?;
        let listed = View::u32_le_at(payload, pos)? == 0 && bodies != 0;
        if !listed || bodies > payload.len().checked_div(MIN_LOCAL_BODY_LEN)? {
            return None;
        }
        pos = pos.checked_add(8)?;
        for _ in 0..bodies {
            let (stream, flag, next) = local_body(payload, pos)?;
            entries.extend([body((stream, flag))]);
            pos = next;
        }
    }
    (pos == payload.len()).then_some(entries)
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

fn untouched_local_body_streams<'a>(
    scan: &'a ContainerScan<'_>,
    configuration: usize,
) -> (Vec<(String, ActiveParasolidSite<'a>)>, usize, usize) {
    let mut untouched = Vec::new();
    let mut unresolved = 0usize;
    let mut unframed = 0usize;
    let mut last: Option<(String, Option<BTreeMap<usize, LocalBodyEntry>>)> = None;
    for (site_key, stream) in local_body_streams(scan, configuration) {
        let section_key = stream.section.site_key();
        let entries = match &mut last {
            Some((key, entries)) if *key == section_key => entries.as_ref(),
            _ => {
                let parsed = local_bodies_entries(stream.section.payload());
                last = Some((section_key, parsed));
                last.as_ref().and_then(|(_, entries)| entries.as_ref())
            }
        };
        let Some(entries) = entries else {
            if let Some(next) = unframed.checked_add(1) {
                unframed = next;
            }
            continue;
        };
        match entries.get(&stream.offset).map(|entry| entry.flag) {
            Some(0) => untouched.push((site_key, stream)),
            Some(1) => {}
            Some(_) | None => {
                if let Some(next) = unresolved.checked_add(1) {
                    unresolved = next;
                }
            }
        }
    }
    (untouched, unresolved, unframed)
}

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
        match ctx.run_part(|| {
            decode_counted_bodies(ctx, &[stream.body_stream()], stream.source_stream())
        })? {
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

/// The Imported feature that owns the bodies of each imported-body site, by
/// site key (spec §3.3).
fn local_body_owners(scan: &ContainerScan<'_>) -> Vec<(String, String)> {
    let mut owners = Vec::new();
    for section in scan.sections() {
        if !is_local_bodies_section(section.name().unwrap_or("")) {
            continue;
        }
        for (offset, entry) in local_bodies_entries(section.payload()).unwrap_or_default() {
            if let Some(feature) = entry.feature {
                owners.push((format!("{}+{offset}", section.site_key()), feature));
            }
        }
    }
    owners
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
    let (streams, unresolved, unframed) = untouched_local_body_streams(scan, configuration);
    merge_local_stream_list(ctx, &streams, decoded, given_up)?;
    let code = if is_active {
        SldprtLossCode::GeometryImportedBodiesNotTransferred
    } else {
        SldprtLossCode::ConfigStateImportedBodiesNotTransferred
    };
    if unframed > 0 {
        decoded.losses.push(code.note(format!(
            "configuration index {configuration}: {unframed} imported body stream(s) of its \
             Config-{configuration}-FeatureBodies lie in a section that does not follow the \
             framed entry layout, alongside a populated partition, and are not decoded."
        )));
    }
    if unresolved > 0 {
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
            let entry = streams.entry(index).or_default();
            if let Some(next) = entry.checked_add(1) {
                *entry = next;
            }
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

fn states_content(decoded: &Brep) -> bool {
    !decoded.faces.is_empty()
        || !decoded.surfaces.is_empty()
        || !decoded.points.is_empty()
        || !decoded.bodies.is_empty()
}

/// Whether each body and each body boundary of `decoded` comes from a stored
/// body record, with no body left out.
fn states_each_body(decoded: &Brep) -> bool {
    let left_out = [
        SldprtLossCode::TopologyOwnershipWithheld,
        SldprtLossCode::GeometryImportedBodiesNotTransferred,
        SldprtLossCode::GeometryBodiesNotTransferred,
        SldprtLossCode::ConfigActivePartitionUnread,
    ]
    .map(SldprtLossCode::kind);
    !decoded.stats.synthetic_body_grouping
        && decoded.stats.unclaimed_faces == 0
        && !decoded
            .losses
            .iter()
            .any(|loss| left_out.contains(&loss.code))
}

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

fn try_decode_brep(
    ctx: &DecodeContext<'_>,
    scan: &ScannedPart<'_, '_>,
    streams: &[ActiveParasolidSite<'_>],
    placed: &ComponentSites,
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
    let site_list: Vec<(&String, &Vec<usize>)> = sites.iter().collect();
    let workers = cadmpeg_core::parallelism();
    let mut pos = 0;
    while pos < site_list.len() {
        let (site, indices) = site_list[pos];
        let is_active = active_site.as_ref() == Some(site);
        if !is_active && workers > 1 && site_list.len() >= 2 {
            let run_end = site_list[pos..]
                .iter()
                .position(|(candidate, _)| active_site.as_ref() == Some(*candidate))
                .map_or(site_list.len(), |len| {
                    pos.checked_add(len).unwrap_or(site_list.len())
                });
            let run = &site_list[pos..run_end];
            if run.len() >= 2 {
                let forked = ctx.fork_each(workers, run, |fork_ctx, &(_, indices)| {
                    let first = indices[0];
                    let bodies = indices
                        .iter()
                        .map(|&index| streams[index].body_stream())
                        .collect::<Vec<_>>();
                    let mut decoded = fork_ctx
                        .run_part(|| {
                            decode_bodies_with_solves(
                                fork_ctx,
                                &bodies,
                                streams[first].source_stream(),
                                None,
                            )
                        })
                        .ok()?
                        .ok()?;
                    append_missing_body_loss(&bodies, &mut decoded).ok()?;
                    Some(decoded)
                });
                let mut committed = 0usize;
                for ((site, indices), result) in run.iter().zip(forked) {
                    if !ctx.commit_fork(&result) {
                        break;
                    }
                    decoded_sites.push(((*site).clone(), indices[0], result.value));
                    if let Some(next) = committed.checked_add(1) {
                        committed = next;
                    }
                }
                for &(site, indices) in &run[committed..] {
                    let first = indices[0];
                    let bodies = indices
                        .iter()
                        .map(|&index| streams[index].body_stream())
                        .collect::<Vec<_>>();
                    match ctx.run_part(|| {
                        decode_bodies_with_solves(
                            ctx,
                            &bodies,
                            streams[first].source_stream(),
                            None,
                        )
                    })? {
                        Ok(mut decoded) => {
                            append_missing_body_loss(&bodies, &mut decoded)?;
                            decoded_sites.push((site.clone(), first, decoded));
                        }
                        Err(error) => {
                            let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                            given_up.push(ctx.give_up_part(
                                site_part(streams, indices),
                                cause,
                                error,
                            )?);
                        }
                    }
                }
                pos = run_end;
                continue;
            }
        }
        let first = indices[0];
        let replayed = ctx.wants(Product::StoredStates)
            && is_active
            && indices.iter().any(|&index| {
                contains_ascii_case_insensitive(&streams[index].header.description, "deltas")
            });
        let decode = || {
            if let ScannedPart::Retained(source) = scan {
                if is_active {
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
            Ok(mut decoded) => {
                let bodies = indices
                    .iter()
                    .map(|&index| streams[index].body_stream())
                    .collect::<Vec<_>>();
                append_missing_body_loss(&bodies, &mut decoded)?;
                decoded_sites.push((site.clone(), first, decoded));
            }
            Err(error) => {
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                given_up.push(ctx.give_up_part(site_part(streams, indices), cause, error)?);
            }
        }
        let Some(next) = pos.checked_add(1) else {
            break;
        };
        pos = next;
    }
    let given_up_partitions = partitions_given_up(scan, given_up);
    if decoded_sites.is_empty() {
        return decode_component_bodies(
            ctx,
            scan,
            placed,
            classification,
            fallback_losses,
            given_up,
        );
    }
    let resolved_active_site = active_site
        .as_ref()
        .and_then(|active| decoded_sites.iter().position(|(site, _, _)| site == active));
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
        let bodiless = || {
            let payloads = sites[site].iter().map(|index| streams[*index].payload);
            let mut payloads = payloads.map(PrimaryRecords::states_no_body);
            payloads.all(|stated| matches!(stated, Ok(true)))
        };
        described("partition")
            && match described("deltas") {
                true => decoded.stats.source_entity_records == 0,
                false if has_local_bodies => {
                    decoded.stats.source_entity_records == 0 && geometry_free
                }
                // A partition whose nodes read to the end with no BODY among them.
                false => geometry_free && bodiless(),
            }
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
            return decode_component_bodies(
                ctx,
                scan,
                placed,
                classification,
                fallback_losses,
                given_up,
            );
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
            return decode_component_bodies(
                ctx,
                scan,
                placed,
                classification,
                fallback_losses,
                given_up,
            );
        }
    }
    let active_stream = resolved_active_site.map(|site| decoded_sites[site].1);
    let metadata_header = active_stream
        .map(|index| streams[index].header)
        .or_else(|| {
            let sites = decoded_sites.iter();
            shared_header(sites.map(|(_, first, _)| streams[*first].header))
        })
        .cloned();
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
        merge_brep(&mut decoded, alternate)?;
    }
    decoded.losses.extend(untaken_local_bodies_losses(
        scan,
        taken,
        &configuration_bodies,
        &given_up_partitions,
    ));
    merge_virtual_component_bodies(ctx, scan, &placed.documents, &mut decoded, given_up)?;
    merge_changed_component_bodies(ctx, scan, placed, &mut decoded, given_up)?;
    given_up.append(&mut decoded.given_up);
    let bodies_complete = given_up.is_empty() && states_each_body(&decoded);
    let no_body_stated = bodies_complete
        && selected_is_empty_model
        && resolved_active_site.is_some()
        && no_body::is_stated(scan, &selected_site_key);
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
            bodies_complete,
            no_body_stated,
            solves,
        },
        report,
    )))
}

/// Decodes the bodies of one site and reports the stored bodies that the
/// decode does not transfer.
fn decode_counted_bodies(
    ctx: &DecodeContext<'_>,
    bodies: &[crate::brep::xt_host::BodyStream<'_>],
    stream: &cadmpeg_ir::StreamName,
) -> Result<Brep, CodecError> {
    let mut decoded = decode_bodies(ctx, bodies, stream)?;
    append_missing_body_loss(bodies, &mut decoded)?;
    Ok(decoded)
}

/// The header that all `headers` agree with, by schema and description.
fn shared_header<'h>(
    headers: impl IntoIterator<Item = &'h StreamHeader>,
) -> Option<&'h StreamHeader> {
    unanimous_by(headers, |header, first| {
        header.schema == first.schema && header.description == first.description
    })
}

/// The bodies that the components of an assembly own, where the document has
/// no body of its own.
fn decode_component_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    placed: &ComponentSites,
    classification: &crate::dialect::LayerClassification,
    fallback_losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<(DecodedBrep, DecodeBody)>, CodecError> {
    let mut decoded = Brep::default();
    merge_virtual_component_bodies(ctx, scan, &placed.documents, &mut decoded, given_up)?;
    let changed = merge_changed_component_bodies(ctx, scan, placed, &mut decoded, given_up)?;
    given_up.append(&mut decoded.given_up);
    if decoded.bodies.is_empty() {
        fallback_losses.extend(decoded.take_losses());
        return Ok(None);
    }
    decoded.losses.append(fallback_losses);
    let report = build_geometry_report(
        ctx,
        scan,
        &mut decoded,
        classification,
        container::notes(scan),
    )?;
    Ok(Some((
        DecodedBrep {
            metadata_header: changed,
            brep: decoded,
            given_up_partitions: partitions_given_up(scan, given_up),
            ..DecodedBrep::default()
        },
        report,
    )))
}

fn append_missing_body_loss(
    streams: &[crate::brep::xt_host::BodyStream<'_>],
    decoded: &mut Brep,
) -> Result<(), CodecError> {
    let expected = crate::brep::xt_host::stored_face_bodies(streams)?;
    let emitted: BTreeSet<_> = decoded.bodies.iter().map(|body| &body.id).collect();
    let missing = expected
        .iter()
        .filter(|body| !emitted.contains(body))
        .count();
    if missing != 0 {
        let loss = SldprtLossCode::GeometryBodiesNotTransferred.note(format!(
            "{missing} stored face-bearing body/bodies have no transferred body; \
             their BODY and SHELL/REGION ownership records are retained."
        ));
        decoded.losses.push(loss);
    }
    Ok(())
}

const PARASOLID_SITE_PART: &str = "parasolid-site";

fn partition_configuration(scan: &ContainerScan<'_>, section: &str) -> Option<usize> {
    (container::is_partition_section(section) || scan.is_configuration_body(section))
        .then(|| container::configuration_index(section))
        .flatten()
}

fn parasolid_site_given_up(parts: &[GivenUpPart]) -> bool {
    parts.iter().any(|part| part.kind() == PARASOLID_SITE_PART)
}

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
        let Some(nested) = readable(container::scan(ctx, View::over_retained(section.payload())))?
        else {
            continue;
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
                cadmpeg_core::agreement::unanimous(
                    streams.iter().map(container::ActiveParasolidSite::site_key),
                )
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
        if let Some(mut brep) =
            readable(decode_counted_bodies(ctx, &bodies, section.source_stream()))?
        {
            brep.qualify_ids(ctx, &section.site_key())?;
            bind_opaque_geometry(&mut brep, &section.native_id());
            // The PMI of this document cannot name a sequence number of another one.
            brep.sequences = crate::brep::site::Sequences::default();
            merge_brep(decoded, brep)?;
        }
    }
    Ok(())
}

/// Add the bodies that the assembly changed in its components (spec §11.12),
/// each qualified by the site key of its section. Returns the header that the
/// sections agree on.
fn merge_changed_component_bodies(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    placed: &ComponentSites,
    decoded: &mut Brep,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<StreamHeader>, CodecError> {
    let Some(changed) = placed.changed.as_ref().filter(|sites| !sites.is_empty()) else {
        return Ok(None);
    };
    let mut streams = body_streams(scan, |name| {
        container::component_body_section(name).is_some()
    });
    streams.retain(|stream| changed.contains(&stream.site_key()));
    ctx.charge_entities(
        u64_from_index(streams.len()),
        "admit SLDPRT component body streams",
    )?;
    let mut sites = BTreeMap::<String, Vec<usize>>::new();
    for (index, stream) in streams.iter().enumerate() {
        sites.entry(stream.site_key()).or_default().push(index);
    }
    let mut headers = Vec::new();
    for (site, indices) in &sites {
        let site_streams = indices
            .iter()
            .filter_map(|index| streams.get(*index))
            .collect::<Vec<_>>();
        let Some(first) = site_streams.first() else {
            continue;
        };
        let bodies = site_streams
            .iter()
            .map(|stream| stream.body_stream())
            .collect::<Vec<_>>();
        match ctx.run_part(|| decode_counted_bodies(ctx, &bodies, first.source_stream()))? {
            Ok(mut brep) => {
                brep.qualify_ids(ctx, site)?;
                bind_opaque_geometry(&mut brep, &first.section.native_id());
                merge_brep(decoded, brep)?;
                headers.push(first.header);
            }
            Err(error) => {
                let cause = cadmpeg_ir::unknown::part::Cause::Unreadable.of(&error);
                given_up.push(ctx.give_up_part(site_part(&streams, indices), cause, error)?);
            }
        }
    }
    Ok(shared_header(headers).cloned())
}

fn copy_body_ids(bodies: &[cadmpeg_ir::topology::Body]) -> Vec<cadmpeg_ir::ids::BodyId> {
    bodies.iter().map(|body| body.id.clone()).collect()
}

fn merge_brep(target: &mut Brep, source: Brep) -> Result<(), CodecError> {
    macro_rules! append {
        ($($list:ident)*) => {{
            let Brep { annotations, stats, sequences, $($list),* } = source;
            target.annotations.append(annotations).map_err(CodecError::from)?;
            target.sequences.merge(sequences);
            $(target.$list.extend($list);)*
            stats
        }};
    }
    macro_rules! add {
        ($stats:expr, $($count:ident)*) => {{
            let Stats {
                surface_solver_capped,
                synthetic_body_grouping,
                derived_kind,
                $($count),*
            } = $stats;
            $(
                if let Some(next) = target.stats.$count.checked_add($count) {
                    target.stats.$count = next;
                }
            )*
            (surface_solver_capped, synthetic_body_grouping, derived_kind)
        }};
    }
    let stats = append!(
        bodies regions shells faces loops coedges edges vertices points surfaces
        procedural_surfaces curves procedural_curves pcurves tessellations attributes unknowns
        face_colors face_atoms native_face_identities wrapped_face_identities face_keys
        native_body_identities
        body_linear_precisions body_modifiers losses given_up
    );
    let (mut capped, grouped, from) = add!(
        stats,
        source_entity_records unresolved_face_colors unresolved_topology_points
        unresolved_topology_loops unresolved_topology_fins unresolved_topology_vertices
        withheld_fin_partners withheld_ring_edges withheld_fin_links withheld_faces
        withheld_vertex_loop_faces withheld_ambiguous_fin_faces unclaimed_faces
        unknown_surface_faces unknown_procedural_supports unknown_curve_edges
        tolerant_edges_without_curve ambiguous_pcurve_parameters marker_conflict_edges
        off_surface_nurbs_pcurves
    );
    let into = &mut target.stats;
    into.surface_solver_capped.append(&mut capped);
    into.synthetic_body_grouping |= grouped;
    into.derived_kind.agreed |= from.agreed;
    into.derived_kind.disagree |= from.disagree;
    into.derived_kind.absent |= from.absent;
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
        name: Some(definition.name.clone()),
        ..Appearance::of_color(id.clone(), schema, definition.color)
    });
    Ok(id)
}

struct DisplayPush {
    persistent_face_bindings: Vec<crate::tessellation::PersistentFaceBinding>,
    face_key_bindings: Vec<crate::tessellation::FaceKeyBinding>,
    matched_feature_sources: BTreeSet<FeatureSourceId>,
    assumed_states: BTreeSet<String>,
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
    max_workers: usize,
) -> Result<CollectedDisplaySections<'s>, CodecError> {
    let sections: Vec<_> = scan.sections().collect();
    let schedule = Schedule::at_once(max_workers).when(sections.len() >= 4);
    ctx.try_map_ordered_with(schedule, &sections, |ctx, &section| {
        let faces = crate::tessellation::section_display_faces(ctx, section)?;
        Ok((section, faces))
    })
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
                name: Some("Unresolved appearance".to_owned()),
                ..cadmpeg_ir::appearance::Appearance::of_color(
                    appearance_id.clone(),
                    "unresolved",
                    color,
                )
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
        source_entity_id: Some(unresolved_source_entity(unresolved)),
        channels: unresolved_binding_channels(unresolved),
        ..AppearanceBinding::new(binding_id, AppearanceTarget::Unresolved, appearance_id)
    });
}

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
    configurations: &'a [crate::design_read::configurations::Configuration],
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
        configurations,
    } = target;
    let mut display_appearances = DisplayAppearanceIndex::from_ir(ir);
    // No feature of a document without a face has a colour to give.
    let features = if ir.geometry.faces.is_empty() {
        Vec::new()
    } else {
        crate::appearance::feature_assignments(ctx, scan, configurations)?
    };
    let feature_appearance_sources = features
        .iter()
        .map(|assignment| assignment.feature_source_id)
        .collect::<BTreeSet<_>>();
    let mut matched_feature_sources = BTreeSet::new();
    let mut assumed_states = BTreeSet::new();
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
        assumed_states.extend(resolved.assumed_states);
        unresolved.extend(resolved.unresolved);
        let mut display_links = Vec::new();
        let has_refs = display_faces
            .iter()
            .any(|face| !face.surface_references.is_empty());
        let face_count = display_faces.len();
        let classes = has_refs.then(|| crate::tessellation::class_intervals(display.payload()));
        let face_intervals = classes
            .as_deref()
            .map(crate::tessellation::FaceTessIntervals::from_classes);
        let join = |index: usize| {
            let key =
                crate::tessellation::display_face_key(display.payload(), &display_faces, index);
            let verdict = face_intervals.as_ref().map(|intervals| {
                crate::tessellation::persistent_join_verdict_indexed(
                    display.payload(),
                    &display_faces,
                    index,
                    intervals,
                )
            });
            (key, verdict)
        };
        let joins = schedule.map(face_count, join);
        let ordinal = display.ordinal();
        let build = |(index, face): (usize, crate::tessellation::DisplayFace)| {
            let id = format!("sldprt:displaylist:record#{ordinal}:{index}");
            let invalid = |error: &dyn std::fmt::Display| {
                CodecError::malformed(format_args!("invalid display tessellation: {error}"))
            };
            let built = cadmpeg_ir::ids::TessellationId::mint(id.clone())
                .map_err(|error| invalid(&error))
                .and_then(|tessellation_id| {
                    let tessellation = face
                        .mesh
                        .into_tessellation(tessellation_id.clone())
                        .map_err(|error| invalid(&error))?;
                    Ok((tessellation_id, tessellation))
                });
            (face.table.start(), id, built)
        };
        let meshes = schedule.map_owned(display_faces.into_iter().enumerate().collect(), build);
        for (table_index, ((table_start, id, built), (face_key, verdict))) in
            meshes.into_iter().zip(joins).enumerate()
        {
            if let Some(key) = face_key {
                face_key_bindings.push(crate::tessellation::FaceKeyBinding {
                    tessellation: id.clone(),
                    key,
                });
            }
            match verdict {
                Some(crate::tessellation::PersistentJoinVerdict::Admit(identity)) => {
                    persistent_face_bindings.push(crate::tessellation::PersistentFaceBinding {
                        tessellation: id.clone(),
                        identity,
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
                    source_entity_id: Some(source_entity_id),
                    channels: display_binding_channels(definition),
                    ..AppearanceBinding::new(
                        cadmpeg_ir::ids::AppearanceBindingId::compose(
                            &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "binding"),
                            cadmpeg_ir::identity_key!("display:")
                                .then(display.ordinal())
                                .colon(table_index),
                        ),
                        AppearanceTarget::Tessellation(tessellation_id),
                        appearance,
                    )
                });
            }
            mesh_count = mesh_count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("display mesh count overflows"))?;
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
            ctx.retained_copy(display.payload(), "retain SLDPRT display section")?,
            display_links,
        ));
    }
    Ok(DisplayPush {
        persistent_face_bindings,
        face_key_bindings,
        matched_feature_sources,
        assumed_states,
        conflicting_display_references,
        unresolved,
        feature_appearance_sources,
        mesh_count,
        withheld_reused_tags,
        display_appearances,
    })
}

struct Topology {
    identities: crate::swift::TopologyIdentityIndex,
    face_identities: Vec<(cadmpeg_ir::ids::FaceId, crate::brep::PersistentFaceIdentity)>,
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
                &std::mem::take(&mut brep.sequences),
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
        let Some(next) = section_count.checked_add(1) else {
            return true;
        };
        section_count = next;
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
        let display_faces = collect_display_sections(&ctx, scan, 1)?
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
        bodies_complete,
        no_body_stated: _,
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
    let mut referenced_annotations = Annotations::default();
    let wants_native = ctx.wants_native("sldprt");
    let native_annotations =
        annotation_target(wants_native, &mut annotations, &mut referenced_annotations);
    let (
        display_sections,
        mut histories,
        (
            mut lanes,
            mut exact_profiles,
            mark_owners,
            mark_spans,
            configuration_maps,
            mut walked_patterns,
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
        let display_sections = collect_display_sections(ctx, scan, cadmpeg_core::parallelism())?;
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
    let active_site = container::select_active_parasolid_site(scan);
    let header = if solid {
        metadata_header.as_ref()
    } else {
        active_site.map(|site| site.header)
    };
    let mut source = source_meta(
        scan,
        classification,
        active_site.as_ref(),
        header,
        &mut pmi_losses,
    )?;
    match &active_site {
        None if solid => {
            source.attributes.insert(
                cadmpeg_core::nonblank_literal!("sldprt_active_partition_unresolved"),
                "true".into(),
            );
        }
        Some(site) if !solid => {
            retain_undecoded_site(ctx, site, &mut retention, &mut annotations, &mut unknowns)?;
        }
        _ => {}
    }
    let mut ir = CadIr::decoded(source);
    ir.tolerances =
        cadmpeg_parasolid::precision::part_tolerances(brep.body_linear_precisions.iter().copied());
    let stored_marks = if part && modeling {
        crate::rollback::stored_marks(ctx, scan, &lanes, &mark_owners, !solid)?
    } else {
        crate::rollback::StoredMarks::new()
    };
    let rollback = (part && modeling)
        .then(|| crate::rollback::read(scan, &mark_owners, &stored_marks, &mut pmi_losses));
    let mut supplemental_config_lanes = {
        let native_annotations =
            annotation_target(wants_native, &mut annotations, &mut referenced_annotations);
        if overlapped_active {
            if let Some(stage2) = overlapped
                .stage2
                .take()
                .filter(|stage2| ctx.accept_trace(&stage2.trace))
            {
                native_annotations.append(stage2.annotations)?;
                stage2.supplemental_config_lanes
            } else {
                overlapped_active = false;
                crate::resolved_features::assembly::supplemental_config_lanes(
                    ctx,
                    scan,
                    native_annotations,
                )?
            }
        } else {
            crate::resolved_features::assembly::supplemental_config_lanes(
                ctx,
                scan,
                native_annotations,
            )?
        }
    };
    if modeling {
        exact_profiles.loose_parameters =
            crate::resolved_features::assembly::configuration_parameters(ctx, scan)?;
    }
    if part {
        crate::resolved_features::assembly::walk_config_lanes(
            ctx,
            scan,
            &supplemental_config_lanes,
            &mut exact_profiles,
            &mut walked_patterns,
        )?;
    }
    let assumed = crate::resolved_features::classes::bind_history_classes(&mut histories, &lanes);
    let early_votes = stream_votes::StreamVotes::new(stream_votes::active_slot(scan, &histories));
    crate::resolved_features::split::enrich(&mut histories, &lanes, &early_votes, &mut pmi_losses);
    let mut design_classes = if modeling || wants_native {
        crate::history::DesignClasses {
            scene: crate::tessellation::scene_feature_classes(scan),
            walked: crate::resolved_features::classes::walked_object_classes(
                lanes.iter().chain(&supplemental_config_lanes),
                &exact_profiles,
            ),
            configured: HashMap::new(),
            assumed,
        }
    } else {
        crate::history::DesignClasses::default()
    };
    if modeling && part && design_classes.leave_unclassed(&histories) {
        design_classes.configured =
            crate::resolved_features::assembly::configuration_object_classes(ctx, scan)?;
    }
    if modeling || wants_native {
        let active = stream_votes::active_slot(scan, &histories);
        crate::resolved_features::construction_order::assign(
            &mut histories,
            &lanes,
            &design_classes.scene,
            &mut pmi_losses,
            active,
            |lane| {
                let mut configs = supplemental_config_lanes.iter();
                let config = configs.find(|config| config.configuration == lane.configuration);
                config.map_or_else(HashMap::new, |config| {
                    exact_profiles.referenced_places(&lane.id, &config.id)
                })
            },
        );
        let votes = stream_votes::StreamVotes::new(active);
        pmi_losses.extend(crate::resolved_features::wrap::enrich(
            &mut histories,
            &lanes,
            &votes,
        ));
        let lane_version = |lane: &crate::records::FeatureInputLane| {
            crate::resolved_features::assembly::lane_version(scan, lane)
        };
        pmi_losses.extend(crate::resolved_features::net_blend::enrich(
            &mut histories,
            &lanes,
            lane_version,
            &votes,
        ));
        crate::resolved_features::imported::recover(
            ctx,
            &histories,
            &lanes,
            &mut base_bodies,
            lane_version,
            &votes,
            &mut pmi_losses,
        )?;
        crate::resolved_features::imported::enrich(&mut histories, &base_bodies, &mut pmi_losses);
        crate::resolved_features::walked_profiles::bind(
            &mut histories,
            &lanes,
            &exact_profiles,
            &votes,
        );
    }
    let linear = ir.tolerances.linear;
    pmi_losses.extend(crate::resolved_features::bindings::bind_scalar_operands(
        ctx,
        &histories,
        &mut lanes,
        linear,
        &|lane, at| exact_profiles.reads_dimension(lane, at),
    )?);
    crate::resolved_features::assembly::tag_mark_references(&mut lanes, &mark_spans);
    crate::resolved_features::bindings::bind_scalar_operands_beside(
        ctx,
        &histories,
        &mut supplemental_config_lanes,
        &lanes,
        linear,
        &|lane, at| exact_profiles.reads_dimension(lane, at),
    )?;
    crate::resolved_features::bindings::bind_shared_sketch_objects(
        &histories,
        &mut supplemental_config_lanes,
        &lanes,
        &exact_profiles,
        linear,
    )?;
    let native_annotations =
        annotation_target(wants_native, &mut annotations, &mut referenced_annotations);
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
    let walked_starts = crate::design_read::WalkedStartTags::of(&exact_profiles);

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
    read.flag_fields = exact_profiles.by_lane(|walk| &walk.block_flags);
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
        crate::configuration::convert_refined_configuration_values(&mut read, &refined_lengths);
        let unaligned = crate::configuration::align_configuration_parameter_kinds(&mut read);
        if !unaligned.is_empty() {
            pmi_losses.push(
                crate::loss::SldprtLossCode::DesignConfigurationParameterUnread.note(format!(
                    "{} configuration values do not have the value kind of their parameter: {unaligned}",
                    unaligned.count(),
                )),
            );
        }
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
                &|lane, at| exact_profiles.reads_dimension(lane, at),
            )?,
        );
        crate::resolved_features::bindings::bind_shared_sketch_objects(
            &histories,
            &mut supplemental_config_lanes,
            &lanes,
            &exact_profiles,
            linear,
        )?;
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
    lanes.extend(supplemental_config_lanes);
    let all_lanes = lanes;
    let lane_votes = stream_votes::StreamVotes::new(stream_votes::active_slot(scan, &histories));
    crate::resolved_features::split_body::enrich(
        ctx,
        &mut histories,
        &all_lanes,
        &lane_votes,
        &mut pmi_losses,
    )?;
    let sketch_lanes = all_lanes.as_slice();
    let lane_cache = modeling.then(|| {
        crate::resolved_features::lane_cache::LaneScanCache::new(&histories, sketch_lanes)
    });
    let (mut relation_points, unbound_readings, outside_profile) = if let Some(lane_cache) =
        &lane_cache
    {
        crate::resolved_features::sketch_lists::report_unread_records(
            sketch_lanes,
            lane_cache,
            &|lane| exact_profiles.known_tags(lane),
            &mut pmi_losses,
        );
        (read.spatial_sketches, read.spatial_sketch_entities) =
            crate::resolved_features::markers::spatial_sketches(
                &mut read.nodes,
                &histories,
                sketch_lanes,
                Some(lane_cache),
                &mut pmi_losses,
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
            ctx,
            &mut read.nodes,
            &mut read.sketches,
            &mut read.sketch_entities,
            &crate::resolved_features::profiles::SketchBlockSources {
                outside_profile: &held_handles.outside_profile,
                histories: &histories,
                lanes: sketch_lanes,
            },
            &mut pmi_losses,
        )?;
        crate::history::bind::bind_unique_sketch_feature(
            &mut read.nodes,
            &read.sketches,
            &histories,
            |name| exact_profiles.reused_profile(sketch_lanes, name),
        );
        let chosen = |name: &str| {
            let mut lanes = sketch_lanes.iter();
            lanes.any(|lane| exact_profiles.selection(&lane.id, name).is_some())
        };
        pmi_losses.extend(crate::history::bind::reused_contours_note(
            &read.nodes,
            &histories,
            chosen,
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
        );
        crate::resolved_features::relation_geometry::project_relation_solved_point_geometry(
            ctx,
            &mut read.sketch_entities,
            &read.sketches,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
            &mut pmi_losses,
        )?;
        let crate::resolved_features::profiles::Finalized {
            unbound_readings,
            outside_profile,
        } = crate::resolved_features::profiles::finalize_unread_marker_entities(
            &mut read.sketch_entities,
            held_handles,
            &mut pmi_losses,
        );
        let (rows, relation_losses) =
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
        pmi_losses.extend(relation_losses);
        read.row_relations.extend(rows);
        crate::resolved_features::relation_geometry::project_spatial_relation_bindings(
            &mut read.spatial_sketch_constraints,
            &mut read.spatial_sketch_entities,
            &read.spatial_sketches,
            &read.nodes,
            &read.parameters,
            sketch_lanes,
        );
        crate::resolved_features::spatial_rows::project(
            &mut read.row_relations,
            &read.nodes,
            &read.spatial_sketch_entities,
            &mut read.spatial_sketch_constraints,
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
    ir.model
        .tessellations
        .extend(crate::resolved_features::macro_meshes::meshes(
            ctx,
            &all_lanes,
            &exact_profiles,
            container::active_configuration_index(scan),
            &mut pmi_losses,
        )?);
    *admitted_entities = brep_entities;
    let mut sweep_assumptions = crate::resolved_features::sweeps::SweepAssumptions::default();
    if modeling {
        read.sweep_paths = crate::resolved_features::sweeps::sweeps(
            &read.nodes,
            &histories,
            &all_lanes,
            &stream_votes::StreamVotes::new(stream_votes::active_slot(scan, &histories)),
            crate::resolved_features::sweeps::Geometry {
                sketches: &read.sketches,
                entities: &mut read.sketch_entities,
                spatial_entities: &mut read.spatial_sketch_entities,
            },
            &mut sweep_assumptions,
            &|lane| exact_profiles.known_tags(lane),
        );
    }
    let given_up_configurations =
        configurations_given_up(&read.configurations, scan, &given_up_partitions);
    let active_given_up = container::active_configuration_index(scan)
        .is_some_and(|index| given_up_partitions.contains(&index));
    let (current_bodies, stored_bodies) =
        configuration_body_roles(&ir, &configuration_bodies, active_given_up);
    let saved_solids = bodies_complete
        .then(|| saved_solids(&ir, &configuration_bodies, &current_bodies))
        .flatten();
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
            crate::configuration::project_configuration_sketch_states_with_cache(
                ctx,
                &mut ir,
                crate::configuration::ConfigurationSketchSources {
                    read: &mut read,
                    histories: &histories,
                    exact: &exact_profiles,
                    sweep_assumptions: &mut sweep_assumptions,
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
        read.sketch_supports = crate::resolved_features::sketch_supports::sketch_supports(
            &read.nodes,
            &histories,
            &all_lanes,
            lane_cache,
            &exact_profiles,
            &lane_votes,
        );
        crate::resolved_features::stream_readings::note_stream_readings(
            &read,
            &unbound_readings,
            &mut pmi_losses,
        );
    }
    pmi_losses.extend(sweep_assumptions.into_notes());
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
        crate::appearance::component_colours::unread(ctx, scan, &read.configurations, part)?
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
    if wants_native {
        native.store(ctx, ir.native.own_mut(token), ir.tolerances.linear)?;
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
            ir.model.appearances.push(Appearance::of_color(
                id.clone(),
                "entity-53",
                face_color.color,
            ));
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
                    source_entity_id: Some(face_color.face_attr.to_string()),
                    ..AppearanceBinding::new(binding_id, AppearanceTarget::Face(target), id)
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
            name: Some(definition.name),
            ..Appearance::of_color(id, "moVisualProperties_c", definition.color)
        });
    }
    let mut push = push_display_meshes_with_schedule(
        ctx,
        scan,
        display_sections,
        DisplayMeshTarget {
            ir: &mut ir,
            annotations: &mut annotations,
            unknowns: &mut unknowns,
            eligible_features: &native_appearance_plan.feature_sources,
            configurations: &read.configurations,
        },
        Schedule::at_once(cadmpeg_core::parallelism()),
    )?;
    for appearance in &ir.model.appearances {
        appearance_ids.insert(appearance.id.clone());
    }
    for binding in &ir.model.appearance_bindings {
        binding_ids.insert(binding.id.clone());
    }
    let mut matched_feature_sources = native_appearance_plan.feature_sources.clone();
    matched_feature_sources.extend(&native_appearance_plan.settled_sources);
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
    for (items, code) in [
        (
            push.unresolved.as_slice(),
            SldprtLossCode::AppearanceAssignmentUnresolved,
        ),
        (
            native_appearance_plan.unresolved_details.as_slice(),
            SldprtLossCode::NativeAppearanceScopeUnresolved,
        ),
    ] {
        for unresolved in items {
            let hex = unresolved
                .packed_hex
                .as_deref()
                .map_or(String::new(), |hex| format!(" packed_hex={hex}"));
            pmi_losses.push(code.note(format!(
                "unresolved appearance binding: owner_class={} identity={} appearance_index={} reason={} source_offset={}{hex}",
                unresolved.owner_class,
                unresolved.identity,
                unresolved.appearance_index,
                unresolved.reason,
                unresolved.source_offset,
            )));
            retain_unresolved_appearance(
                &mut ir,
                unresolved,
                &mut appearance_ids,
                &mut binding_ids,
                &mut push.display_appearances,
            );
        }
    }
    for assumed in &native_appearance_plan.assumed {
        pmi_losses.push(
            SldprtLossCode::AppearanceFaceTargetAssumed.note(assumed_face_target_message(assumed)),
        );
    }
    let of_faces = &native_appearance_plan.assumed_states;
    let of_meshes = push.assumed_states.iter();
    let of_meshes = of_meshes.filter(|message| !of_faces.contains(message));
    for message in of_faces.iter().chain(of_meshes) {
        pmi_losses.push(SldprtLossCode::AppearanceDisplayStateAssumed.note(message.clone()));
    }
    for message in &native_appearance_plan.images {
        pmi_losses.push(SldprtLossCode::AppearanceTextureNotTransferred.note(message.clone()));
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
        if face.color.is_some() && choice.layer < crate::appearance::Layer::Face {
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
            source_entity_id: Some(format!(
                "{}:{}",
                definition.source_name.as_str(),
                definition.record_offset
            )),
            channels: display_binding_channels(definition),
            ..AppearanceBinding::new(
                cadmpeg_ir::ids::AppearanceBindingId::compose(
                    &cadmpeg_ir::identity_namespace!("sldprt", "appearance", "native-binding"),
                    cadmpeg_ir::ids::IdentityKey::from(choice.ordinal)
                        .colon(definition.record_offset)
                        .colon(face_index),
                ),
                AppearanceTarget::Face(face_id.clone()),
                appearance,
            )
        });
    }
    crate::appearance::face_colors::bind(&mut ir);
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        admitted_entities,
        "admit SLDPRT appearances",
    )?;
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
        let (wrapped, held_wrapped): (Vec<_>, Vec<_>) = {
            let current = crate::design_v11::faces_of(&ir.geometry, &current_bodies)
                .collect::<std::collections::HashSet<_>>();
            brep.wrapped_face_identities
                .iter()
                .cloned()
                .partition(|identity| current.contains(&identity.target))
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
                saved_solids,
                persistent: crate::design_v11::Persistent {
                    faces: &brep.native_face_identities,
                    wrapped: &wrapped,
                    bodies: &brep.native_body_identities,
                },
                held_wrapped: &held_wrapped,
                body_modifiers: topology
                    .as_ref()
                    .map_or(&[][..], |topology| &topology.body_modifiers),
                local_body_owners: &local_body_owners(scan),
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
    if !ir.design.configurations.is_empty() {
        use crate::metadata::configuration_properties::{bind, owners};
        let owners = owners(scan, &native.feature_histories)?;
        bind(&mut ir.model.attributes, &owners);
    }
    if !wants_native {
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
        let mut admit = |member: container::Section<'_>, at: usize| {
            if geometry_only {
                retention.unreplayed_states(member);
            }
            let id = member.native_id();
            if matches!(member, container::Section::Block(_))
                && unknown_index_by_id.contains_key(id.as_str())
            {
                return Ok::<_, CodecError>(None);
            }
            crate::annotations::note_member_record(&mut annotations, member)?;
            unknown_index_by_id
                .entry(id.as_str().to_owned())
                .or_insert(at);
            Ok(Some(id))
        };
        match scan {
            ScannedPart::Owned(scan) => {
                for block in &mut scan.blocks {
                    if let Some(id) = admit(container::Section::Block(block), unknowns.len())? {
                        let bytes = std::mem::take(&mut block.payload);
                        unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
                    }
                }
                for stream in &mut scan.compound_streams {
                    if let Some(id) = admit(container::Section::Compound(stream), unknowns.len())? {
                        let bytes = std::mem::take(&mut stream.payload);
                        unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
                    }
                }
            }
            ScannedPart::Retained(source) => {
                for member in source.scan.sections() {
                    if let Some(id) = admit(member, unknowns.len())? {
                        let bytes =
                            ctx.retained_copy(member.stored_payload(), "retain SLDPRT member")?;
                        unknowns.push(UnknownRecord::retained(id, 0, bytes, Vec::new()));
                    }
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
        )?;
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
        &mut ir,
        &mut read.configurations,
        &mut annotations,
        &mut unknowns,
        &stored_partitions,
        &mut pmi_losses,
    )?;
    let sketch_records = read.sketch_record_ids();
    annotations.retain_records_of(&ir, |owner| !sketch_records.contains(owner));
    if !geometry_only {
        pmi_losses.extend(plane_bindings.note(&read.sketches));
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

fn has_profile_input(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    histories: &[crate::records::FeatureHistory],
) -> Result<bool, CodecError> {
    let has_history = histories
        .iter()
        .any(|h| !h.features.is_empty() || !h.configurations.is_empty());
    for section in scan.sections().filter(|section| {
        section
            .name()
            .is_some_and(|name| contains_ascii_case_insensitive(name, "resolvedfeatures"))
    }) {
        for stream in section.ps_streams() {
            if has_history {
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
            if crate::brep::xt_host::kernel_snapshot_kind(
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

fn store_referenced(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    native: &crate::native::SldprtNative,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    let ids = cadmpeg_ir::native_refs::targets(&ir.model, &ir.design, &ir.process);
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

fn project_design(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    part: crate::design_v11::Part<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<crate::design_v11::Projection, CodecError> {
    let sldprt = cadmpeg_ir::codec_id!("sldprt");
    let projected = project_layer(ctx, &sldprt, ir, losses, |ir, losses| {
        let (values, samples) = (&part.read.values, part.configuration_samples);
        let mut projection = crate::design_v11::project(ctx, ir, part, losses)?;
        ctx.charge_entities(
            u64_from_index(projection.added),
            "admit SLDPRT design records",
        )?;
        ir.design = std::mem::take(&mut projection.design);
        crate::design_v11::state_samples(ir, values, samples);
        let definitions = &mut ir.model.product_definitions;
        definitions.extend(projection.root.take());
        for external in std::mem::take(&mut projection.external) {
            if !definitions.iter().any(|held| held.id == external.id) {
                definitions.push(external);
            }
        }
        Ok(projection)
    })?;
    Ok(projected.unwrap_or_default())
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
    )?;
    let replaced = projection
        .left_out_relations
        .iter()
        .map(String::as_str)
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

/// The number of solids that the partition of the active configuration holds.
/// `None` where the partition is not established, where `current` holds other
/// bodies than the partition, or where a body has no single kind or is not
/// stated in full.
fn saved_solids(
    ir: &CadIr,
    configuration_bodies: &[(usize, Vec<cadmpeg_ir::ids::BodyId>)],
    current: &[cadmpeg_ir::ids::BodyId],
) -> Option<usize> {
    let section = ir
        .source
        .as_ref()?
        .attributes
        .get("active_parasolid_block")?;
    let active = crate::container::configuration_index(section)?;
    let mut partitions = configuration_bodies
        .iter()
        .filter(|(index, _)| *index == active);
    let (Some((_, held)), None) = (partitions.next(), partitions.next()) else {
        return None;
    };
    if held.is_empty()
        || held.iter().collect::<HashSet<_>>() != current.iter().collect::<HashSet<_>>()
    {
        return None;
    }
    let mut solids = 0_usize;
    for id in current {
        let body = ir.geometry.bodies.iter().find(|body| body.id == *id)?;
        if body.unstated.is_some() {
            return None;
        }
        match body.kind {
            cadmpeg_ir::topology::BodyKind::Solid => solids = solids.checked_add(1)?,
            cadmpeg_ir::topology::BodyKind::Sheet | cadmpeg_ir::topology::BodyKind::Wire => {}
            cadmpeg_ir::topology::BodyKind::General => return None,
        }
    }
    Some(solids)
}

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
    site: Option<&container::ActiveParasolidSite<'_>>,
    header: Option<&StreamHeader>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<SourceMeta, CodecError> {
    let mut attributes = BTreeMap::new();
    if let Some(version) = scan.version {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("outer_version"),
            format!("0x{version:08x}"),
        );
    }
    if let Some(site) = site {
        attributes.insert(
            cadmpeg_core::nonblank_literal!("active_parasolid_block"),
            site.source_stream().as_str().to_owned(),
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
    add_preview_metadata(scan, &mut attributes, losses);
    add_solidworks_xml_metadata(scan, &mut attributes, losses)?;
    Ok(SourceMeta::classified(
        classification.layers().clone(),
        attributes,
    ))
}

fn add_preview_metadata(
    scan: &ContainerScan,
    attributes: &mut BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let mut png_index: usize = 0;
    let mut bmp_index: usize = 0;
    let mut unreadable = |kind: &str| {
        losses.push(SldprtLossCode::MetadataPreviewUnreadable.note(format!(
            "A stored {kind} preview header does not read; its dimensions are not stated."
        )));
    };
    for section in scan.sections() {
        let payload = section.payload();
        match container::payload_family(payload) {
            container::PayloadFamily::PngPreview => {
                let (Some([width, height]), Some(fields)) =
                    (cadmpeg_core::image::png_size(payload), payload.get(24..29))
                else {
                    unreadable("PNG");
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
                if let Some(next) = png_index.checked_add(1) {
                    png_index = next;
                }
            }
            container::PayloadFamily::BmpThumbnail => {
                let (Some(width), Some(height)) =
                    (View::i32_le_at(payload, 8), View::i32_le_at(payload, 12))
                else {
                    unreadable("BMP");
                    continue;
                };
                let (Some(planes), Some(bits_per_pixel), Some(compression)) = (
                    View::u16_le_at(payload, 16),
                    View::u16_le_at(payload, 18),
                    View::u32_le_at(payload, 20),
                ) else {
                    unreadable("BMP");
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
                if let Some(next) = bmp_index.checked_add(1) {
                    bmp_index = next;
                }
            }
            _ => {}
        }
    }
}

fn add_solidworks_xml_metadata(
    scan: &ContainerScan,
    attributes: &mut BTreeMap<cadmpeg_core::text::NonBlankString, String>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let Some(envelope) = container::solidworks_envelope(scan) else {
        return Ok(());
    };
    let mut add = |key: cadmpeg_core::text::NonBlankString, value: &str| {
        if cadmpeg_core::text::insert_attribute_text(attributes, key.clone(), value) {
            losses.push(SldprtLossCode::HeaderControlsOmitted.note(format!(
                "Source attribute {key} contained control characters that were omitted."
            )));
        }
    };
    for (key, value) in [
        (
            cadmpeg_core::nonblank_literal!("sw_creation_time_unix"),
            envelope.creation_time.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_literal!("sw_path"),
            envelope.path.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_literal!("sw_name"),
            envelope.model_name.as_deref(),
        ),
        (
            cadmpeg_core::nonblank_literal!("sw_configuration_name"),
            container::active_configuration_name_ref(scan),
        ),
    ] {
        if let Some(value) = value {
            add(key, value);
        }
    }
    for (key, value) in &envelope.configuration_attributes {
        let name = cadmpeg_core::text::NonBlankString::new(key.to_owned())
            .ok_or_else(|| CodecError::Malformed("invalid SLDPRT configuration key".into()))?;
        add(name, value);
    }
    Ok(())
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

pub(crate) fn brep_losses(decoded: &mut Brep) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut taken = decoded.take_losses();
    let s = &decoded.stats;
    let mut losses = Vec::new();
    let face_shells = (decoded.faces.iter().map(|face| (&face.id, &face.shell))).collect();
    let loop_shells = cadmpeg_ir::topology::owners::loops_from_faces(&face_shells, &decoded.loops);
    // An edge on a point, as at the pole of a sphere, bounds one face only.
    let points: HashSet<_> = decoded
        .curves
        .iter()
        .filter(|curve| {
            let solved = curve.geometry.solved();
            solved.is_some_and(|curve| curve.single_point().is_some())
        })
        .map(|curve| &curve.id)
        .collect();
    let point_edges: HashSet<_> = decoded
        .edges
        .iter()
        .filter(|edge| edge.curve().is_some_and(|curve| points.contains(curve)))
        .map(|edge| &edge.id)
        .collect();
    let mut uses = std::collections::BTreeMap::new();
    for coedge in &decoded.coedges {
        if point_edges.contains(&coedge.edge) {
            continue;
        }
        if let Some(shell) = loop_shells.get(&coedge.owner_loop) {
            let entry = uses.entry((*shell, &coedge.edge)).or_insert(0usize);
            if let Some(next) = entry.checked_add(1) {
                *entry = next;
            }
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

fn retain_undecoded_site(
    ctx: &DecodeContext<'_>,
    site: &container::ActiveParasolidSite<'_>,
    retention: &mut retention::Retention,
    annotations: &mut Annotations,
    unknowns: &mut Vec<UnknownRecord>,
) -> Result<(), CodecError> {
    let id = site.section.native_id();
    retention.record(id.as_str(), cadmpeg_core::decode::ArenaClass::Model);
    if ctx.depth() == DecodeDepth::Geometry {
        retention.unreplayed_states(site.section);
    }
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
        0,
        ctx.retained_copy(site.payload, "retain SLDPRT active site")?,
        Vec::new(),
    ));
    Ok(())
}

fn build_container_ir(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    classification: &crate::dialect::LayerClassification,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(CadIr, Annotations, Vec<UnknownRecord>, retention::Retention), CodecError> {
    let mut ir = CadIr::empty();
    ir.tolerances = cadmpeg_parasolid::precision::part_tolerances([]);
    let mut retention = retention::Retention::default();
    let mut unknowns = Vec::new();
    let mut annotations = Annotations::default();
    let site = container::select_active_parasolid_site(scan);
    ir.source = Some(source_meta(
        scan,
        classification,
        site.as_ref(),
        site.map(|site| site.header),
        losses,
    )?);
    if let Some(site) = &site {
        retain_undecoded_site(ctx, site, &mut retention, &mut annotations, &mut unknowns)?;
    }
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
    walked_starts: &'a crate::design_read::WalkedStartTags,
}

#[derive(Default)]
struct DesignHistory {
    read: DesignRead,
    parameter_histories: Vec<crate::records::FeatureHistory>,
    configuration_samples: crate::design_read::configurations::ConfigurationSamples,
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
                nodes: crate::node_read::read(
                    histories,
                    &datums,
                    lanes,
                    &stream_votes::StreamVotes::default(),
                )?,
                configurations: crate::configuration::read(histories)?,
                parameters: {
                    let mut parameters =
                        crate::history::parameters::project_parameters(ctx, histories)?;
                    let unit = crate::design_v11::length_unit(scan);
                    if unit.is_some() {
                        crate::history::parameters::evaluate_parameters(
                            ctx,
                            histories,
                            &mut parameters,
                            unit,
                        )?;
                    }
                    parameters
                },
                ..DesignRead::default()
            },
            datums,
            ..DesignHistory::default()
        });
    }
    let part = crate::configuration::PartStatement {
        length_unit: crate::design_v11::length_unit(scan),
        version: crate::dialect::part_version(scan),
        active: stream_votes::active_slot(scan, histories),
    };
    let mut semantic_projection = histories.to_vec();
    let assumed = crate::history::enrich_design_classes(&mut semantic_projection, design_classes);
    if !assumed.is_empty() {
        losses.push(SldprtLossCode::FeatureClassAssumed.note(format!(
            "{} record(s) take their native class from other records of their kind, or from the \
             form of their dimensions: {assumed}.",
            assumed.count(),
        )));
    }
    let (datums, notes) = crate::configuration::enrich_history_semantic(
        ctx,
        &mut semantic_projection,
        lanes,
        supplemental_lanes,
        pmi_dimensions,
        crate::configuration::HistoryEnrichment::Read(walked_starts),
        part,
    )?;
    losses.extend(notes);
    ir.model.pmi = crate::history::project::project_notes(histories)?;
    losses.extend(datums.offset_sides.losses());
    losses.extend(datums.plane_form_losses());
    let configurations = crate::configuration::read(&semantic_projection)?;
    let mut parameter_projection = histories.to_vec();
    crate::resolved_features::direct_edits::enrich_history_move_face_translations(
        &mut parameter_projection,
        lanes,
        part.version,
        &stream_votes::StreamVotes::new(part.active),
    );
    crate::resolved_features::parameters::enrich_history_parameters(
        &mut parameter_projection,
        lanes,
        false,
        &mut stream_votes::StreamVotes::new(part.active),
    );
    crate::resolved_features::holes::
        enrich_history_cosmetic_thread_diameters_without_hole_constructions(
            &mut parameter_projection,
            lanes,
            &stream_votes::StreamVotes::new(part.active),
            |_, _| {},
        );
    let nodes = crate::node_read::read(
        &semantic_projection,
        &datums,
        lanes,
        &stream_votes::StreamVotes::new(part.active),
    )?;
    crate::pmi::enrich_history_parameters_with_nodes(
        &mut parameter_projection,
        pmi_dimensions,
        &nodes,
    );
    let mut parameters =
        crate::history::parameters::project_parameters(ctx, &parameter_projection)?;
    if part.length_unit.is_some() {
        crate::history::parameters::evaluate_parameters(
            ctx,
            &parameter_projection,
            &mut parameters,
            part.length_unit,
        )?;
    }
    let projection = crate::configuration::project_configuration_design_states(
        ctx,
        &parameters,
        crate::configuration::ConfigurationSources {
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
        losses.push(crate::configuration::configuration_projection_capped_loss(
            projection.unprojected,
            crate::configuration::configuration_projection_work_limit(
                configurations.len(),
                histories,
            ),
        ));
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
    source: Option<&cadmpeg_ir::SourceMeta>,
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

fn assign_configuration_bodies(
    configurations: &mut Vec<Configuration>,
    source: Option<&cadmpeg_ir::SourceMeta>,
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
    let sources = cadmpeg_core::decode::unique_index(
        configurations
            .iter()
            .filter_map(|configuration| Some((configuration.source_index?, ()))),
    );
    for configuration in &mut *configurations {
        let Some(source_index) = configuration.source_index else {
            continue;
        };
        if sources.get(&source_index) == Some(&Some(())) {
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
            .filter(|_| !sources.contains_key(&source_index))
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

fn bind_active_configuration_partition(
    configurations: &mut [Configuration],
    source: Option<&cadmpeg_ir::SourceMeta>,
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

    configurations[position].source_index = Some(active_index);
    Some((active_index, position))
}

pub(crate) fn stamp_local_digests(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    ir.finalize();
    let mut stamped = vec![(
        LocalDigest::Brep,
        brep_digest(ctx, ir.tolerances, &mut ir.geometry, &ir.model)?,
    )];
    let has_swobjects_semantics = ir.model.attributes.iter().any(|attribute| {
        attribute.id.as_str().starts_with("sldprt:metadata:")
            && !crate::metadata::is_saved_property_attribute(attribute)
    }) || ir
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.schema.as_deref() == Some("moVisualProperties_c"));
    for digest in LocalDigest::ALL {
        let states = match digest {
            LocalDigest::Brep => false,
            LocalDigest::LinearTolerance => true,
            LocalDigest::Pmi => ir.model.pmi.iter().any(crate::swift::supplies),
            LocalDigest::Swobjects
            | LocalDigest::SwobjectsMaterial
            | LocalDigest::SwobjectsMetadataIdentity => has_swobjects_semantics,
        };
        if states {
            match digest.of(ctx, ir) {
                Ok(hash) => stamped.push((digest, hash)),
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                // A record without a canonical form is one no patch can compare.
                Err(_) => {}
            }
        }
    }
    if let Some(source) = &mut ir.source {
        let stamped = stamped.into_iter();
        source
            .attributes
            .extend(stamped.map(|(digest, hash)| (digest.key(), hash)));
    }
    Ok(())
}

impl crate::writer::RetainedImage<'_> {
    pub(crate) fn baseline(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
    ) -> Result<&RetainedSource, CodecError> {
        self.baseline.get_or_read(|| {
            let arena = DecodeArena::new();
            let (mut decoded, read) = ctx.with_arena(&arena, |ctx| {
                crate::decode::decode_retained(ctx, token, self)
            })?;
            sort_arenas(&mut decoded.ir);
            let native = decoded
                .ir
                .native
                .own(token)
                .map(|namespace| {
                    SldprtNative::load_in(ctx, namespace, decoded.ir.tolerances.linear)
                })
                .transpose()
                .map_err(CodecError::from)?;
            Ok(RetainedSource {
                decoded,
                read,
                native,
                comparison: ReadOnce::default(),
            })
        })
    }
}

#[cfg(test)]
mod digest_tests {
    use crate::writer::digests::{brep_digest, brep_local_sha256};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId};
    use cadmpeg_ir::topology::{Body, BodyKind};
    use cadmpeg_test_support::ids::mint;

    fn named_body_document() -> CadIr {
        let mut ir = CadIr::empty();
        ir.geometry.bodies.push(Body {
            name: Some("digest body".to_owned()),
            ..Body::new(
                mint::<BodyId>("synthetic:test:id#digest-body"),
                BodyKind::default(),
            )
        });
        ir
    }

    fn appearance(id: &str) -> Appearance {
        Appearance::new(AppearanceId::mint(id).unwrap())
    }

    fn binding(id: &str, target: AppearanceTarget, appearance: &str) -> AppearanceBinding {
        AppearanceBinding::new(
            AppearanceBindingId::mint(id).unwrap(),
            target,
            AppearanceId::mint(appearance).unwrap(),
        )
    }

    #[test]
    fn digest_restores_body_display_fields() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"digest", &arena, &DecodePolicy::service()).unwrap();
        let mut ir = named_body_document();
        let original = ir.geometry.bodies[0].clone();
        brep_digest(&ctx, ir.tolerances, &mut ir.geometry, &ir.model).unwrap();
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
            AppearanceTarget::Face(mint::<FaceId>("synthetic:test:id#digest-face")),
            "synthetic:test:id#face-appearance",
        ));
        let original = ir.clone();
        let CodecError::ResourceLimit(limit) =
            brep_digest(&ctx, ir.tolerances, &mut ir.geometry, &ir.model).unwrap_err()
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
    fn digest_covers_the_appearances_of_faces_only() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"digest", &arena, &DecodePolicy::service()).unwrap();
        let mut faces = CadIr::empty();
        faces
            .model
            .appearances
            .push(appearance("synthetic:test:id#face-appearance"));
        faces.model.appearance_bindings.push(binding(
            "synthetic:test:id#face-binding",
            AppearanceTarget::Face(mint::<FaceId>("synthetic:test:id#digest-face")),
            "synthetic:test:id#face-appearance",
        ));
        let mut with_body = faces.clone();
        with_body
            .model
            .appearances
            .insert(0, appearance("synthetic:test:id#body-appearance"));
        with_body.model.appearance_bindings.insert(
            0,
            binding(
                "synthetic:test:id#body-binding",
                AppearanceTarget::Body(mint::<BodyId>("synthetic:test:id#digest-body")),
                "synthetic:test:id#body-appearance",
            ),
        );
        let digest = brep_local_sha256(&ctx, &faces).unwrap();
        assert_eq!(brep_local_sha256(&ctx, &with_body).unwrap(), digest);
        assert_ne!(brep_local_sha256(&ctx, &CadIr::empty()).unwrap(), digest);
    }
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
        ctx.retained_copy(scan.source_image, "retain SLDPRT source image")?,
        Vec::new(),
    ));
    Ok(())
}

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
        .checked_add(
            scan.compound_streams
                .iter()
                .filter(|stream| !stream.ps_streams.is_empty())
                .count(),
        )
        .ok_or_else(|| CodecError::malformed("Parasolid source count overflows"))?;
    let payload_sources = scan
        .blocks
        .len()
        .checked_add(scan.compound_streams.len())
        .ok_or_else(|| CodecError::malformed("payload source count overflows"))?;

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

    if !parasolid_owner_unread && !container::has_parasolid_body_stream(scan) {
        losses.push(
            SldprtLossCode::ContainerNoParasolidStream.note(
                "no Parasolid partition/deltas stream was located in the container".to_string(),
            ),
        );
    }
    append_parasolid_container_losses(scan, &mut losses);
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
    for section in &scan.solidworks.utf16_damaged {
        losses.push(crate::container::utf16_damage_note(section));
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
    let mut capped = NamedCount::default();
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

#[cfg(test)]
mod tests;
