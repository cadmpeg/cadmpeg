// SPDX-License-Identifier: Apache-2.0
//! Solid Edge document decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_check::validate::admit::{admit, DRAFT_CORE};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::{
    assembly, body_records, brep, container, dialect, embedded, extent_proofs, face_names,
    features, loss::SolidEdgeLossCode, material, partition, parts_lite, psm, settings, sheet_metal,
    variables,
};
use cadmpeg_container::compound::ledger::{stream_part, StreamLedger};
use cadmpeg_container::compound::{
    CompoundEntry, CompoundSnapshot, CompoundStreamEntry, CompoundStreamId,
};
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::stream;
use cadmpeg_parasolid::stream::TransmitForm;
use cadmpeg_parasolid::{precision, OwnedSchemaToken};

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let snapshot = container::open(ctx, root)?;
    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        dialect::layers(),
        std::collections::BTreeMap::default(),
    ));
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let mut fidelity = SourceFidelity::new(Sha256Digest::digest(root.window()));
    let mut unopened = Vec::new();
    let mut stored_bodies = brep::StoredBodies::default();
    let mut body_names = face_names::BodyNames::default();
    let mut face_node_ids: std::collections::BTreeMap<
        BodyId,
        std::collections::BTreeMap<u32, cadmpeg_ir::ids::FaceId>,
    > = std::collections::BTreeMap::new();
    let mut design_bodies = Vec::new();
    let mut stored_resolutions = std::collections::BTreeMap::new();
    let root = container::DocStreams::root(&snapshot);
    let drawing = crate::container::is_drawing(ctx, &root)?;
    if !ctx.container_only() && drawing {
        crate::drawing::project(ctx, &root, &mut ir, &mut body.losses)?;
        ir.state_root_definition(ctx, root_definition(), ExternalDocument::default())?;
        if let Some(loss) = root.undecoded_streams_loss() {
            body.losses.push(loss);
        }
    }
    if !ctx.container_only() && !drawing {
        let member = container::DocStreams::select(ctx, &snapshot, &mut body.losses)?;
        let definition = root_definition();
        let codec = cadmpeg_ir::codec_id!("solidedge");
        let mut product = ProductDefinition::root(definition.clone(), ExternalDocument::default());
        let cluster = match member.stream(settings::CLUSTER_STREAM) {
            Some(entry) => match member.open(ctx, entry) {
                Ok(cluster) => Ok(cluster),
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => Err(format!(
                    "the {} stream could not be read: {error}",
                    settings::CLUSTER_STREAM
                )),
            },
            None => Err(format!(
                "the document has no {} stream",
                settings::CLUSTER_STREAM
            )),
        };
        product.units = match &cluster {
            Ok(cluster) => {
                let sets = settings::property_sets(ctx, cluster.window());
                settings::project_display(ctx, &sets, &definition, &mut ir, &mut body.losses)?;
                settings::unit_system(&sets, &mut body.losses)
            }
            Err(reason) => {
                body.losses
                    .push(SolidEdgeLossCode::UnitsUnread.note(format!(
                        "{reason}; the document unit system is not transferred"
                    )));
                None
            }
        };
        ir.model.product_definitions.push(product);
        let design = ctx.depth() >= DecodeDepth::Design;
        if design {
            sheet_metal::project_rule(ctx, &member, &definition, &mut ir, &mut body.losses)?;
        }
        let psm_loaded = if let Ok(cluster_view) = cluster {
            match psm::open_document_maps(
                |path| member.stream(path),
                |entry| member.open(ctx, entry),
            )? {
                Ok(doc) => Ok((doc, cluster_view)),
                Err(error) => Err(error),
            }
        } else {
            Err(psm::ClusterMapError::Invalid(String::new()))
        };
        let psm_parsed = match &psm_loaded {
            Ok((doc, cluster_view)) => {
                match psm::Cluster::parse_many(cluster_view.window(), &doc.maps) {
                    Some(parsed) => Ok((parsed, &doc.types, doc.cluster_table_assumed.as_deref())),
                    None => Err(psm::ClusterMapError::Invalid(
                        "the PSM cluster does not match its space map".to_owned(),
                    )),
                }
            }
            Err(psm::ClusterMapError::Read(reason)) => {
                Err(psm::ClusterMapError::Read(reason.clone()))
            }
            Err(psm::ClusterMapError::Invalid(reason)) => {
                Err(psm::ClusterMapError::Invalid(reason.clone()))
            }
        };
        if let Ok((_, _, Some(reason))) = &psm_parsed {
            body.losses
                .push(SolidEdgeLossCode::ContainerClusterTableAssumed.note(*reason));
        }
        if let Err(reason) = &cluster {
            assembly::cluster_unread(&member, reason, &mut body.losses);
        }
        if cluster.is_ok() {
            let psm_ref = match &psm_parsed {
                Ok((parsed, types, _)) => Ok((parsed, *types)),
                Err(error) => Err(error),
            };
            let assembly_given_up =
                project_layer(ctx, &codec, &mut ir, &mut body.losses, |ir, losses| {
                    assembly::project(ctx, token, &member, psm_ref, &definition, ir, losses)
                })?
                .unwrap_or_default();
            GivenUpPart::commit_all(
                assembly_given_up,
                ctx,
                &mut ir,
                &mut fidelity,
                &mut body.losses,
            )?;
        }
        let mut mass_per_volume = None;
        let owned_bodies = psm_parsed
            .as_ref()
            .map(|(parsed, types, _)| body_records::owned_bodies(parsed, types))
            .unwrap_or_default();
        let mut displays = match member.stream(parts_lite::STREAM) {
            Some(entry) => match member.open(ctx, entry) {
                Ok(stream) => {
                    if stream.window().is_empty() {
                        body.losses.push(SolidEdgeLossCode::BodyDisplayUnread.note(
                            "PartsLiteData is present but empty; body display states are unread",
                        ));
                    }
                    mass_per_volume = material::mass_per_volume(stream.window());
                    parts_lite::entries(stream.window(), &mut body.losses)
                }
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => {
                    body.losses.push(SolidEdgeLossCode::BodyDisplayUnread.note(
                        "PartsLiteData is present but unreadable; body display states are unread",
                    ));
                    std::collections::BTreeMap::new()
                }
            },
            None => std::collections::BTreeMap::new(),
        };
        parts_lite::confirm_names(&mut displays, &owned_bodies);
        let mut found = false;
        let mut partitions = Partitions::default();
        let mut all_design_bodies_read = true;
        let (mut primary_bodies, mut primary_regions) = (0_usize, 0_usize);
        let (selected_streams, superseded_streams, other_partitions) =
            scan_streams(&snapshot, &member);
        for selected in selected_streams {
            let SelectedStream {
                ordinal,
                entry,
                stream,
            } = selected;
            let primary = stream.content == partition::Content::Primary;
            let delta = delta_partner(&member, &stream);
            found = true;
            let source = Source {
                streams: &member,
                entry,
                ordinal,
                displays: &displays,
                primary,
                kind: stream.kind,
                delta,
                embedded: false,
            };
            match partitions.admit(ctx, &source, &mut ir, &mut body.losses)? {
                Some(admitted) if primary => {
                    primary_bodies = primary_bodies
                        .checked_add(admitted.bodies.len())
                        .ok_or_else(|| CodecError::malformed("primary body count overflow"))?;
                    primary_regions = primary_regions
                        .checked_add(admitted.regions)
                        .ok_or_else(|| CodecError::malformed("primary region count overflow"))?;
                    stored_bodies.keys.extend(admitted.keys);
                    face_node_ids.extend(admitted.face_node_ids);
                    stored_bodies.design = stored_bodies
                        .design
                        .checked_add(admitted.design)
                        .ok_or_else(|| CodecError::malformed("design body count overflow"))?;
                    all_design_bodies_read &= admitted.terminated && admitted.construction == 0;
                    design_bodies.extend(admitted.design_bodies);
                    stored_resolutions.extend(admitted.resolutions);
                    body_names.extend(admitted.names);
                }
                Some(admitted) => {
                    for (key, body) in admitted.keys {
                        stored_bodies.keys.entry(key).or_insert(body);
                    }
                    face_node_ids.extend(admitted.face_node_ids);
                    stored_resolutions.extend(admitted.resolutions);
                    body_names.extend(admitted.names);
                }
                None => all_design_bodies_read &= !primary,
            }
        }
        let root_psm = psm_parsed
            .as_ref()
            .ok()
            .map(|(parsed, types, _)| (parsed, *types));
        for embedded in embedded::documents(ctx, &member, root_psm, &mut body.losses)? {
            let mut keys = std::collections::BTreeMap::new();
            let mut bodies = Vec::new();
            let (embedded_streams, embedded_superseded, embedded_others) =
                scan_streams(&snapshot, &embedded.streams);
            let mut unread = unread_other_partitions(&embedded_others, [false; 2]);
            if !embedded_superseded.is_empty() {
                body.losses
                    .extend(superseded_transmit_losses(true, &embedded_superseded));
            }
            for selected in embedded_streams {
                let SelectedStream {
                    ordinal,
                    entry,
                    stream,
                } = selected;
                if stream.content != partition::Content::Primary {
                    embedded.streams.account_for(entry.id());
                    unread.push(format!("{} (construction bodies)", entry.path()));
                    continue;
                }
                all_design_bodies_read = false;
                let delta = delta_partner(&embedded.streams, &stream);
                let source = Source {
                    streams: &embedded.streams,
                    entry,
                    ordinal,
                    displays: &std::collections::BTreeMap::new(),
                    primary: true,
                    kind: stream.kind,
                    delta,
                    embedded: true,
                };
                if let Some(admitted) = partitions.admit(ctx, &source, &mut ir, &mut body.losses)? {
                    keys.extend(admitted.keys);
                    bodies.extend(admitted.bodies);
                    stored_resolutions.extend(admitted.resolutions);
                    body_names.extend(admitted.names);
                }
            }
            body.losses
                .extend(other_partitions_loss("embedded partition", &unread));
            embedded.state(ctx, &keys, &bodies, &mut ir, &mut body.losses)?;
        }
        let Partitions {
            kernels,
            mut given_up,
            unopened: refused,
        } = partitions;
        unopened = refused;
        let other_paths: Vec<&str> = other_partitions.iter().map(|(path, _)| *path).collect();
        if !superseded_streams.is_empty() {
            body.losses
                .extend(superseded_transmit_losses(false, &superseded_streams));
        }
        let places_occurrences = ir
            .model
            .product_definitions
            .iter()
            .any(|definition| definition.is_root() && !definition.occurrences.is_empty());
        if !found && !places_occurrences {
            body.losses
                .push(SolidEdgeLossCode::BodiesPending.note(bodies_absent(
                    &member,
                    &other_paths,
                    displays.len(),
                )));
        }
        let untyped_material = material::project(
            ctx,
            &member,
            mass_per_volume,
            &design_bodies,
            &definition,
            &mut ir,
            &mut body.losses,
        )?;
        let mut producer_links = face_names::ProducerLinks::default();
        if design && cluster.is_ok() {
            match &psm_parsed {
                Ok((parsed, types, _)) => {
                    stored_bodies.sole =
                        all_design_bodies_read && primary_bodies == 1 && primary_regions == 1;
                    producer_links =
                        project_layer(ctx, &codec, &mut ir, &mut body.losses, |ir, losses| {
                            let links = features::project(
                                ctx,
                                &member,
                                (parsed, *types),
                                &definition,
                                &stored_bodies,
                                ir,
                                losses,
                            )?;
                            variables::project(ctx, parsed, types, &definition, ir, losses)?;
                            Ok(links)
                        })?
                        .unwrap_or_default();
                }
                Err(error) => {
                    body.losses
                        .push(SolidEdgeLossCode::FeatureStorageUnread.note(format!(
                            "{}; the feature order is not transferred",
                            error.message()
                        )));
                }
            }
        }
        if let Ok((parsed, _, _)) = &psm_parsed {
            parsed.state_losses(&mut body.losses);
        }
        complete_scopes(&mut ir);
        let unread_partitions =
            unread_other_partitions(&other_partitions, covered_caches(&ir, &body.losses));
        body.losses
            .extend(other_partitions_loss("partition", &unread_partitions));
        let layers = dialect::classify_layers(kernels, &mut body.losses);
        ir.source = Some(SourceMeta::classified(
            layers,
            std::collections::BTreeMap::default(),
        ));
        ir.state_root_definition(ctx, root_definition(), ExternalDocument::default())?;
        features::part_copy::resolve_bodies(&design_bodies, &mut ir, &mut body.losses);
        features::state_current_bodies(&mut ir);
        face_names::project(ctx, &body_names, &producer_links, &mut ir, &mut body.losses)?;
        extent_proofs::charge_unproved(&ir, &mut body.losses);
        let root_id = root_definition();
        let display_targets = crate::display::Targets {
            body_keys: &stored_bodies.keys,
            face_node_ids: &face_node_ids,
            design_bodies: &design_bodies,
            root_definition: &root_id,
            owned_bodies: &owned_bodies,
            material_face_style: untyped_material.face_style.as_deref(),
        };
        let attached =
            crate::display::attach(ctx, &member, &display_targets, &mut ir, &mut body.losses)?;
        let display_summary = attached.summary;
        crate::display::owners::state(
            ctx,
            &member,
            &other_paths,
            attached.unowned,
            &mut ir,
            &mut body.losses,
            &mut given_up,
        )?;
        untyped_material.charge(&design_bodies, &ir, &mut body.losses);
        GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut fidelity, &mut body.losses)?;
        let root_psm = psm_parsed
            .as_ref()
            .ok()
            .map(|(parsed, types, _)| (parsed, *types));
        crate::dynamic_attrs::project(
            ctx,
            &member,
            root_psm,
            &design_bodies,
            &mut ir,
            &mut body.losses,
        )?;
        if places_occurrences {
            body.losses.push(
                SolidEdgeLossCode::AttributesPending
                    .note("assembly and occurrence appearance overrides remain undecoded"),
            );
        } else if display_summary.bound_bodies < ir.geometry.bodies.len() {
            let unbound = ir
                .geometry
                .bodies
                .len()
                .checked_sub(display_summary.bound_bodies)
                .ok_or_else(|| CodecError::malformed("bound body count exceeds body count"))?;
            body.losses.push(
                SolidEdgeLossCode::AttributesPending
                    .note(format!("{unbound} body(ies) carry no style binding")),
            );
        } else if ir.geometry.bodies.is_empty() && display_summary.bindings_emitted == 0 {
            body.losses.push(
                SolidEdgeLossCode::AttributesPending
                    .note("no body or appearance style binding is transferred"),
            );
        }
        if let Some(loss) = member.undecoded_streams_loss() {
            body.losses.push(loss);
        }
    }
    let mut precisions = Vec::new();
    for held in &ir.geometry.bodies {
        let res_linear = stored_resolutions.get(&held.id).copied().flatten();
        if let Some(linear) = res_linear.and_then(precision::linear_precision) {
            precisions.push(linear);
            continue;
        }
        let code = if res_linear.is_some() {
            SolidEdgeLossCode::BodyResolutionInvalid
        } else {
            SolidEdgeLossCode::BodyResolutionUnread
        };
        body.losses
            .push(code.note(precision::unusable_resolution_message(
                held.id.as_str(),
                res_linear,
            )));
    }
    ir.tolerances = precision::part_tolerances(precisions);
    // A damaged stream that no reader gave up is given up here.
    let mut ledger = StreamLedger::default();
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(entry) = entry else {
            continue;
        };
        if entry.chain_error().is_none() || unopened.contains(&entry.id()) {
            continue;
        }
        let namespace = cadmpeg_ir::stream_name!("solidedge:");
        let part = |bytes| stream_part("solidedge", namespace, entry, bytes);
        ledger.inventory(&snapshot, entry, part, None)?;
        unopened.push(entry.id());
    }
    GivenUpPart::commit_all(
        ledger.give_ups(ctx, false)?,
        ctx,
        &mut ir,
        &mut fidelity,
        &mut body.losses,
    )?;
    body.losses
        .extend(container::deviation_losses(&snapshot, &unopened));
    body.transfer = DecodeTransfer::at(ctx.depth(), ir.has_geometry_besides_display_meshes());
    Ok(Decoded {
        ir,
        body,
        source_fidelity: fidelity,
    })
}

pub(crate) fn complete_scopes(ir: &mut CadIr) {
    let design = &mut ir.design;
    let parameters = design.parameters.iter().map(|parameter| &parameter.scope);
    let rules = design.sheet_metal_rules.iter().map(|rule| &rule.scope);
    for definition in parameters.chain(rules) {
        if design
            .scopes
            .iter()
            .all(|scope| scope.definition != *definition)
        {
            design.scopes.push(DesignScope {
                unstated: Some(Unstated::Members),
                ..DesignScope::new(definition.clone())
            });
        }
    }
}

/// Whether the emitted document sketches prove that a sketch cache and a
/// design region cache repeat them (`docs/formats/solidedge.md` §10).
fn covered_caches(ir: &CadIr, losses: &[LossNote]) -> [bool; 2] {
    let has_loss = |code: SolidEdgeLossCode| {
        let wanted = code.note("").code;
        losses.iter().any(|loss| loss.code == wanted)
    };
    let sketches = !ir.design.sketches.is_empty()
        && !has_loss(SolidEdgeLossCode::SketchUnread)
        && !has_loss(SolidEdgeLossCode::FeatureUnlisted);
    let regions = sketches
        && !has_loss(SolidEdgeLossCode::FeaturePatternUnread)
        && !has_loss(SolidEdgeLossCode::FeatureExtentUnread);
    [sketches, regions]
}

fn other_partitions_loss(kind: &str, unread: &[String]) -> Option<LossNote> {
    (!unread.is_empty()).then(|| {
        SolidEdgeLossCode::PartitionOtherUnread.note(format!(
            "{} {kind} stream(s) are not primary partitions and their geometry is not \
             transferred: {}",
            unread.len(),
            unread.join(", ")
        ))
    })
}

/// Describe non-primary partition streams that are not proven caches.
fn unread_other_partitions(
    other_partitions: &[(&str, partition::OtherKind)],
    [sketch_cache_covered, regions_cache_covered]: [bool; 2],
) -> Vec<String> {
    let mut unread = Vec::new();
    for &(path, kind) in other_partitions {
        match kind {
            partition::OtherKind::SketchCache if sketch_cache_covered => {}
            partition::OtherKind::DesignRegionsCache if regions_cache_covered => {}
            partition::OtherKind::SketchCache => unread.push(format!(
                "{path} (sketch-curve cache; document sketches absent or incomplete)"
            )),
            partition::OtherKind::DesignRegionsCache => unread.push(format!(
                "{path} (planar region cache; document sketches or features absent or incomplete)"
            )),
            partition::OtherKind::Simplified => {
                unread.push(format!("{path} (simplified body state)"));
            }
            partition::OtherKind::FlatPattern => {
                unread.push(format!("{path} (flat-pattern body state)"));
            }
            partition::OtherKind::Reference => {
                unread.push(format!("{path} (reference body)"));
            }
            partition::OtherKind::SectionViewSketch => {
                unread.push(format!("{path} (section-view sketch wire body)"));
            }
            partition::OtherKind::Other => unread.push(path.to_owned()),
        }
    }
    unread
}

fn bodies_absent(
    member: &container::DocStreams<'_, '_>,
    other_partitions: &[&str],
    body_entries: usize,
) -> String {
    let partitions = if other_partitions.is_empty() {
        "no other partition stream".to_owned()
    } else {
        format!("the partition stream(s) {}", other_partitions.join(", "))
    };
    format!(
        "document stores no primary body partition stream, no primary transmit stream, and no \
         construction partition stream; no saved body geometry is available. \
         It stores {partitions}, {body_entries} body entry(ies) and {} document site(s)",
        member.site_storages()
    )
}

struct SelectedStream<'s> {
    ordinal: usize,
    entry: &'s CompoundStreamEntry,
    stream: partition::Stream<'s>,
}

struct SupersededTransmit<'s> {
    partition_path: &'s str,
    transmit_path: &'s str,
}

#[derive(Default)]
struct IndexStreams<'s> {
    partition: Option<(SelectedStream<'s>, &'s str)>,
    transmit: Option<(SelectedStream<'s>, &'s str)>,
}

fn scan_streams<'s, 'a>(
    snapshot: &'s CompoundSnapshot<'a>,
    member: &container::DocStreams<'s, 'a>,
) -> (
    Vec<SelectedStream<'s>>,
    Vec<SupersededTransmit<'s>>,
    Vec<(&'s str, partition::OtherKind)>,
) {
    let mut chosen: std::collections::BTreeMap<(partition::Content, &'s str), IndexStreams<'s>> =
        std::collections::BTreeMap::new();
    let mut other_partitions = Vec::new();
    for (ordinal, entry) in snapshot.entries().iter().enumerate() {
        let CompoundEntry::Stream(entry) = entry else {
            continue;
        };
        let Some(path) = member.relative(entry.path()) else {
            continue;
        };
        if let Some(stream) = partition::classify(path) {
            let key = (stream.content, stream.index);
            let kind = stream.kind;
            let candidate = SelectedStream {
                ordinal,
                entry,
                stream,
            };
            let slot = chosen.entry(key).or_default();
            match kind {
                partition::Kind::Partition => slot.partition = Some((candidate, path)),
                partition::Kind::Transmit => slot.transmit = Some((candidate, path)),
            }
        } else if let Some(kind) = partition::classify_other(path) {
            member.account_for(entry.id());
            other_partitions.push((path, kind));
        }
    }
    let mut selected = Vec::new();
    let mut superseded = Vec::new();
    for slot in chosen.into_values() {
        match (slot.partition, slot.transmit) {
            (Some((partition, partition_path)), Some((transmit, transmit_path))) => {
                member.account_for(transmit.entry.id());
                selected.push(partition);
                superseded.push(SupersededTransmit {
                    partition_path,
                    transmit_path,
                });
            }
            (Some((stream, _)), None) | (None, Some((stream, _))) => {
                selected.push(stream);
            }
            (None, None) => {}
        }
    }
    selected.sort_by_key(|selected| selected.ordinal);
    superseded.sort_by_key(|pair| pair.transmit_path);
    (selected, superseded, other_partitions)
}

fn delta_partner<'s>(
    member: &container::DocStreams<'s, '_>,
    stream: &partition::Stream<'_>,
) -> Option<&'s CompoundStreamEntry> {
    let delta = member.stream(&format!("PARASOLID/STREAM{}.D_B", stream.index))?;
    member.account_for(delta.id());
    Some(delta)
}

fn superseded_transmit_losses(
    embedded: bool,
    superseded: &[SupersededTransmit<'_>],
) -> [LossNote; 2] {
    let scope = if embedded {
        "embedded kernel"
    } else {
        "kernel"
    };
    let transmits: Vec<&str> = superseded.iter().map(|pair| pair.transmit_path).collect();
    let pairs: Vec<String> = superseded
        .iter()
        .map(|pair| format!("{} over {}", pair.partition_path, pair.transmit_path))
        .collect();
    [
        SolidEdgeLossCode::PartitionOtherUnread.note(format!(
            "{} {scope} transmit stream(s) share a body-stream index with a partition stream \
             and are not read: {}",
            transmits.len(),
            transmits.join(", ")
        )),
        SolidEdgeLossCode::PrimaryStateAssumed.note(format!(
            "{scope} partition stream(s) are assumed to hold the current body state over transmit \
             stream(s) sharing the same index: {}",
            pairs.join(", ")
        )),
    ]
}

struct Source<'s, 'a> {
    streams: &'s container::DocStreams<'s, 'a>,
    entry: &'s CompoundStreamEntry,
    ordinal: usize,
    displays: &'s std::collections::BTreeMap<u32, parts_lite::Entry>,
    primary: bool,
    kind: partition::Kind,
    /// The paired `PARASOLID/STREAM<n>.D_B` stream entry, if present.
    delta: Option<&'s CompoundStreamEntry>,
    embedded: bool,
}

struct Admitted {
    keys: std::collections::BTreeMap<u32, BodyId>,
    face_node_ids: std::collections::BTreeMap<
        BodyId,
        std::collections::BTreeMap<u32, cadmpeg_ir::ids::FaceId>,
    >,
    bodies: Vec<BodyId>,
    regions: usize,
    design_bodies: Vec<BodyId>,
    design: usize,
    construction: usize,
    terminated: bool,
    resolutions: std::collections::BTreeMap<BodyId, Option<f64>>,
    names: face_names::BodyNames,
}

#[derive(Default)]
struct Partitions {
    kernels: Vec<(
        cadmpeg_parasolid::OwnedSchemaToken,
        cadmpeg_parasolid::Carrier,
    )>,
    given_up: Vec<GivenUpPart>,
    unopened: Vec<CompoundStreamId>,
}

impl Partitions {
    fn admit<'a>(
        &mut self,
        ctx: &DecodeContext<'a>,
        source: &Source<'_, 'a>,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<Admitted>, CodecError> {
        let Source {
            streams,
            entry,
            ordinal,
            displays,
            primary,
            kind,
            delta,
            embedded,
        } = *source;
        let mut partition_losses = Vec::new();
        let stream_name = cadmpeg_ir::stream_name!("solidedge:").with_suffix(entry.path());
        let part = |bytes| {
            Part::at("solidedge", "partition", 0, bytes, [ArenaClass::Model])
                .in_stream(stream_name.clone())
        };
        let source = match streams.open_part(ctx, entry)? {
            Ok(source) => source,
            Err(error) => {
                let outcome = streams.unopened(entry, part, &error)?;
                if let Some(part) = outcome.give_up(ctx, false)? {
                    self.given_up.push(part);
                    self.unopened.push(entry.id());
                }
                return Ok(None);
            }
        };
        let mut delta_given_up = Vec::new();
        let mut delta_unopened = None;
        let read = || {
            let payload = partition::payload(source).map_err(CodecError::from)?;
            if primary {
                let assumption = match (kind, delta) {
                    (partition::Kind::Partition, Some(delta_entry)) => {
                        match streams.open_part(ctx, delta_entry)? {
                            Ok(view) => {
                                match ctx.run_part(|| partition::delta_state_assumption(view))? {
                                    Ok(reason) => reason,
                                    Err(error) => {
                                        let message = format!(
                                            "primary partition paired delta stream does not read: \
                                             {error}; whether another saved delta or rollback state \
                                             exists is unconfirmed"
                                        );
                                        let cause = match error {
                                            CodecError::NotImplemented(_)
                                            | CodecError::ResourceLimit(_) => Cause::Undecoded,
                                            _ => Cause::Unreadable,
                                        };
                                        let delta_part = Part::at(
                                            "solidedge",
                                            "partition-delta",
                                            0,
                                            view.window(),
                                            [ArenaClass::Model],
                                        )
                                        .in_stream(
                                            cadmpeg_ir::stream_name!("solidedge:")
                                                .with_suffix(delta_entry.path()),
                                        )
                                        .digest_only();
                                        delta_given_up
                                            .push(ctx.give_up_part(delta_part, cause, error)?);
                                        Some(message)
                                    }
                                }
                            }
                            Err(error) => {
                                let message = format!(
                                    "primary partition paired delta stream does not open: {error}; \
                                     whether another saved delta or rollback state exists is \
                                     unconfirmed"
                                );
                                let delta_stream = cadmpeg_ir::stream_name!("solidedge:")
                                    .with_suffix(delta_entry.path());
                                let delta_part = |bytes| {
                                    Part::at(
                                        "solidedge",
                                        "partition-delta",
                                        0,
                                        bytes,
                                        [ArenaClass::Model],
                                    )
                                    .in_stream(delta_stream.clone())
                                };
                                let outcome = streams.unopened(delta_entry, delta_part, &error)?;
                                if let Some(part) = outcome.give_up(ctx, false)? {
                                    delta_given_up.push(part);
                                    delta_unopened = Some(delta_entry.id());
                                }
                                Some(message)
                            }
                        }
                    }
                    (partition::Kind::Partition, None) => Some(
                        "primary partition has no paired delta stream; whether another saved \
                         delta or rollback state exists is unconfirmed"
                            .to_owned(),
                    ),
                    (partition::Kind::Transmit, Some(_)) => Some(
                        "primary transmit stream has an unexpected paired delta stream; whether \
                         another saved delta or rollback state exists is unconfirmed"
                            .to_owned(),
                    ),
                    (partition::Kind::Transmit, None) => None,
                };
                if let Some(reason) = assumption {
                    partition_losses.push(SolidEdgeLossCode::PrimaryStateAssumed.note(reason));
                }
            }
            let origin = brep::Origin::new(
                stream_name.clone(),
                cadmpeg_core::decode::u64_from_index(
                    payload.start().checked_sub(source.start()).ok_or_else(|| {
                        CodecError::Malformed(
                            "Parasolid payload lies before its partition stream".into(),
                        )
                    })?,
                ),
            );
            let schema = stream::read(payload.window(), TransmitForm::Transmit)
                .and_then(|header| header.schema)
                .map(OwnedSchemaToken::from);
            let (records, schema) = match (PrimaryRecords::read(payload.window())?, schema) {
                (Some(records), Some(schema)) => (records, schema),
                (None, Some(token)) => {
                    return Err(Cause::Undecoded.error(format!(
                        "unsupported Parasolid schema {token} in partition header"
                    )))
                }
                (_, None) => {
                    return Err(Cause::Undecoded.error("unsupported Parasolid partition header"))
                }
            };
            self.kernels.push((
                schema,
                cadmpeg_parasolid::Carrier::new(entry.path().to_owned()),
            ));
            if let Some(assumed) = records.assumed_schema() {
                partition_losses.push(SolidEdgeLossCode::KernelSchemaFieldsAssumed.note(format!(
                    "partition declares direct schema {}; its nodes frame with the \
                         field lists of {}",
                    assumed.schema, assumed.lists
                )));
            }
            let unread = records.unread_losses();
            if let Some(words) = unread.nonzero_user_fields {
                partition_losses.push(
                    SolidEdgeLossCode::PartitionIncomplete.note(
                        cadmpeg_parasolid::records::PrimaryReadLosses::user_field_clause(words),
                    ),
                );
            }
            if unread.stop_offset.is_some() {
                partition_losses
                    .push(SolidEdgeLossCode::PartitionIncomplete.note(unread.stop_clause()));
            }
            let stream = u32::try_from(ordinal)
                .map_err(|_| Cause::Undecoded.error("too many partition streams"))?;
            let nodes = brep::index_nodes(&records)?;
            let projected = brep::project(
                ctx,
                brep::Partition {
                    nodes: &nodes,
                    terminated: records.is_terminated(),
                },
                stream,
                &origin,
                displays,
                embedded,
                &mut partition_losses,
            )?;
            let brep::Projected {
                ir: mut candidate,
                resolutions,
                keys,
                face_node_ids,
                design_bodies,
                design,
                construction,
            } = projected;
            candidate.finalize();
            // The decoded document states one root over the bodies of every
            // partition, so the rules of a whole document do not hold here.
            let report = admit(ctx, &candidate, DRAFT_CORE)?;
            if !report.is_ok() {
                // The decoder cannot tell a source defect from a form that it
                // does not decode.
                let errors = report
                    .findings
                    .iter()
                    .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
                    .map(|finding| finding.message.as_str())
                    .collect::<Vec<_>>();
                return Err(Cause::Undecoded.error(errors.join("; ")));
            }
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(candidate.geometry.entity_count()),
                "admit Solid Edge partition entities",
            )?;
            let bodies: Vec<_> = candidate
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect();
            let regions = candidate.geometry.regions.len();
            ir.try_append(
                candidate.geometry,
                candidate.model,
                candidate.native,
                |_| Ok(Ok::<_, CodecError>(())),
            )??;
            if !primary {
                brep::construction_partition_losses(
                    &nodes,
                    stream,
                    displays,
                    &bodies,
                    &mut partition_losses,
                );
            }
            Ok::<_, CodecError>(Admitted {
                keys,
                face_node_ids,
                bodies,
                regions,
                design_bodies,
                design,
                construction,
                terminated: records.is_terminated(),
                resolutions,
                names: face_names::read_partition(&nodes, stream, !embedded),
            })
        };
        let part = part(source.window());
        let admitted = ctx.decode_part(part, Cause::Unreadable, &mut self.given_up, read)?;
        self.given_up.extend(delta_given_up);
        if let Some(id) = delta_unopened {
            self.unopened.push(id);
        }
        if admitted.is_some() {
            losses.extend(partition_losses);
        }
        Ok(admitted)
    }
}

fn root_definition() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

#[cfg(test)]
mod tests {
    use crate::loss::SolidEdgeLossCode;
    use crate::test_support::{decode, document};

    #[test]
    fn extra_non_partition_stream_is_named_in_report() {
        let result = decode(document(&[("CustomExtraStream", vec![1, 2, 3, 4])]));
        let expected_code = SolidEdgeLossCode::ContainerStreamsUndecoded.note("").code;
        assert!(
            result.report().losses.iter().any(
                |loss| loss.code == expected_code && loss.message.contains("CustomExtraStream")
            ),
            "expected report loss naming CustomExtraStream, got: {:?}",
            result.report().losses
        );
    }
}
