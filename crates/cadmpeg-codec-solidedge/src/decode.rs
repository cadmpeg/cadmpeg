// SPDX-License-Identifier: Apache-2.0
//! Solid Edge document decode.

use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpRecord, Part};
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::{
    assembly, brep, container, dialect, features, loss::SolidEdgeLossCode, material, partition,
    parts_lite, settings, sheet_metal,
};
use cadmpeg_container::compound::CompoundEntry;
use cadmpeg_parasolid::precision;
use cadmpeg_parasolid::records::PrimaryRecords;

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
    body.losses.extend(
        snapshot.deviations().map(|deviation| {
            SolidEdgeLossCode::ContainerNoncanonical.note(deviation.description())
        }),
    );
    let mut stored_bodies = brep::StoredBodies::default();
    let mut design_bodies = Vec::new();
    let mut stored_resolutions = std::collections::BTreeMap::new();
    let drawing = crate::drawing::is_drawing(ctx, &snapshot)?;
    if !ctx.container_only() && drawing {
        crate::drawing::project(ctx, &snapshot, &mut ir, &mut body.losses)?;
        ir.state_root_definition(ctx, root_definition(), ExternalDocument::default())?;
    }
    if !ctx.container_only() && !drawing {
        let member = container::DocStreams::select(ctx, &snapshot, &mut body.losses)?;
        let definition = root_definition();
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
        if let Err(reason) = &cluster {
            assembly::cluster_unread(&member, reason, &mut body.losses);
        }
        if let Ok(cluster) = cluster {
            assembly::project(
                ctx,
                token,
                &member,
                cluster,
                &definition,
                &mut ir,
                &mut body.losses,
            )?;
        }
        sheet_metal::complete_scope(&mut ir);
        let mut mass_per_volume = None;
        let displays = match member.stream(parts_lite::STREAM) {
            Some(entry) => match member.open(ctx, entry) {
                Ok(stream) => {
                    if stream.window().is_empty() {
                        body.losses.push(SolidEdgeLossCode::BodyDisplayUnread.note(
                            "PartsLiteData is present but empty; body display states are unread",
                        ));
                    }
                    mass_per_volume = material::mass_per_volume(stream.window());
                    parts_lite::entries(stream.window())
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
        let mut found = false;
        let mut kernels = Vec::new();
        let mut given_up = Vec::new();
        let mut all_design_bodies_read = true;
        let (mut primary_bodies, mut primary_regions) = (0_usize, 0_usize);
        let mut other_partitions = Vec::new();
        for (ordinal, entry) in snapshot.entries().iter().enumerate() {
            let CompoundEntry::Stream(entry) = entry else {
                continue;
            };
            let Some(path) = member.relative(entry.path()) else {
                continue;
            };
            let Some(content) = partition::content(path) else {
                if partition::is_other(path) {
                    other_partitions.push(path);
                }
                continue;
            };
            let primary = content == partition::Content::Primary;
            found = true;
            // The losses of a partition that does not decode leave no body
            // to describe, so they join the report only with the partition.
            let mut partition_losses = Vec::new();
            if primary {
                partition_losses.push(SolidEdgeLossCode::PrimaryStateAssumed.note(
                    "primary partition supplies the saved body state; delta selection is unresolved",
                ));
            }
            let source = match ctx.run_part(|| snapshot.open(ctx, entry))? {
                Ok(source) => source,
                Err(error) => {
                    all_design_bodies_read &= !primary;
                    let stream = cadmpeg_ir::ids::Identity::compose(
                        &cadmpeg_ir::identity_namespace!("solidedge", "container", "stream"),
                        cadmpeg_ir::ids::IdentityKey::encode_key_text(entry.path()),
                    );
                    body.losses.push(
                        GivenUpRecord::new(
                            stream,
                            Cause::Unreadable.of(&error),
                            format_args!("partition stream does not open: {error}"),
                        )
                        .loss(),
                    );
                    continue;
                }
            };
            let stream_name = cadmpeg_ir::stream_name!("solidedge:").with_suffix(entry.path());
            let mut cause = Cause::Unreadable;
            let result = ctx.run_part(|| {
                let payload = partition::payload(source).map_err(CodecError::from)?;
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
                let Some(records) = PrimaryRecords::read(payload.window())? else {
                    cause = Cause::Undecoded;
                    return Err(CodecError::Malformed(
                        "unsupported Parasolid partition header".into(),
                    ));
                };
                kernels.push((
                    partition::schema(payload).map_err(CodecError::from)?,
                    cadmpeg_parasolid::Carrier::new(entry.path().to_owned()),
                ));
                if let Some(assumed) = records.assumed_schema() {
                    partition_losses.push(SolidEdgeLossCode::KernelSchemaFieldsAssumed.note(
                        format!(
                            "partition declares direct schema {}; its nodes frame with the \
                             field lists of {}",
                            assumed.schema, assumed.lists
                        ),
                    ));
                }
                if !records.is_terminated() {
                    partition_losses.push(SolidEdgeLossCode::PartitionIncomplete.note(format!(
                        "partition node framing stopped at {}",
                        records.stop_offset().unwrap_or(0)
                    )));
                }
                let stream = u32::try_from(ordinal).map_err(|_| {
                    cause = Cause::Undecoded;
                    CodecError::Malformed("too many partition streams".into())
                })?;
                let (mut candidate, resolutions) = brep::project(
                    ctx,
                    &records,
                    stream,
                    &origin,
                    &displays,
                    &mut partition_losses,
                )?;
                candidate.finalize();
                // A partition is admitted as a document of its own; the decoded
                // document states one root over the bodies of every partition.
                candidate.state_root_definition(
                    ctx,
                    root_definition(),
                    ExternalDocument::default(),
                )?;
                // Past the projection, the decoder cannot tell a source defect
                // from a form it does not decode.
                cause = Cause::Undecoded;
                let report = cadmpeg_ir::validate::validate_neutral_for_decode(ctx, &candidate)?;
                candidate
                    .model
                    .product_definitions
                    .retain(|definition| !definition.is_root());
                if !report.is_ok() {
                    return Err(CodecError::Malformed(
                        report
                            .findings
                            .iter()
                            .filter(|finding| {
                                finding.severity >= cadmpeg_ir::report::Severity::Error
                            })
                            .map(|finding| finding.message.as_str())
                            .collect::<Vec<_>>()
                            .join("; "),
                    ));
                }
                ctx.charge_entities(
                    cadmpeg_core::decode::u64_from_index(candidate.geometry.entity_count()),
                    "admit Solid Edge partition entities",
                )?;
                let stored = (
                    candidate.geometry.bodies.len(),
                    candidate.geometry.regions.len(),
                );
                ir.try_append(
                    candidate.geometry,
                    candidate.model,
                    candidate.native,
                    |_| Ok(Ok::<_, CodecError>(())),
                )??;
                let keys = brep::body_keys(&records, stream);
                if primary {
                    primary_bodies += stored.0;
                    primary_regions += stored.1;
                    stored_bodies.keys.extend(keys);
                    let (design, construction) = brep::body_roles(&records, &displays);
                    stored_bodies.design += design;
                    all_design_bodies_read &= records.is_terminated() && construction == 0;
                    design_bodies.extend(brep::design_bodies(&records, stream, &displays));
                } else {
                    for (key, body) in keys {
                        stored_bodies.keys.entry(key).or_insert(body);
                    }
                    if brep::body_roles(&records, &displays).0 > 0 {
                        partition_losses.push(SolidEdgeLossCode::BodyConstruction.note(
                            "a construction partition holds a body without the construction \
                             role; each of its bodies is a construction body, not design geometry",
                        ));
                    }
                }
                stored_resolutions.extend(resolutions);
                Ok::<_, CodecError>(())
            })?;
            match result {
                Ok(()) => body.losses.extend(partition_losses),
                Err(error) => {
                    all_design_bodies_read &= !primary;
                    let part = Part::at(
                        "solidedge",
                        "partition",
                        0,
                        source.window(),
                        [ArenaClass::Model],
                    )
                    .in_stream(stream_name);
                    given_up.push(ctx.give_up_part(part, cause, error)?);
                }
            }
        }
        if !other_partitions.is_empty() {
            body.losses
                .push(SolidEdgeLossCode::PartitionOtherUnread.note(format!(
                    "{} partition stream(s) are not primary partitions and their geometry is not \
                     transferred: {}",
                    other_partitions.len(),
                    other_partitions.join(", ")
                )));
        }
        if !found {
            body.losses.push(
                SolidEdgeLossCode::BodiesPending.note(
                    "document stores no primary body partition stream and no construction partition stream; no saved body geometry is available",
                ),
            );
        }
        material::project(
            ctx,
            &member,
            mass_per_volume,
            &design_bodies,
            &definition,
            &mut ir,
            &mut body.losses,
        )?;
        if let Ok(cluster) = cluster {
            if design {
                stored_bodies.sole =
                    all_design_bodies_read && primary_bodies == 1 && primary_regions == 1;
                features::project(
                    ctx,
                    &member,
                    cluster,
                    &definition,
                    &stored_bodies,
                    &mut ir,
                    &mut body.losses,
                )?;
            }
        }
        let mut layers = dialect::layers();
        for message in cadmpeg_parasolid::push_extras(
            &mut layers,
            cadmpeg_parasolid::extra_layers(kernels, &[]),
        ) {
            body.losses
                .push(SolidEdgeLossCode::KernelUnverified.note(message));
        }
        for matched in layers.iter() {
            if let Some(message) = cadmpeg_parasolid::unverified_message(matched) {
                body.losses
                    .push(SolidEdgeLossCode::KernelUnverified.note(message));
            }
        }
        ir.source = Some(SourceMeta::classified(
            layers,
            std::collections::BTreeMap::default(),
        ));
        ir.state_root_definition(ctx, root_definition(), ExternalDocument::default())?;
        features::part_copy::resolve_bodies(&design_bodies, &mut ir, &mut body.losses);
        features::state_current_bodies(&mut ir);
        for part in given_up {
            body.losses.push(part.commit(ctx, &mut ir, &mut fidelity)?);
        }
        body.losses
            .push(SolidEdgeLossCode::AttributesPending.note("body colours remain undecoded"));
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
    body.transfer = DecodeTransfer::at(
        ctx.depth(),
        !ir.geometry.bodies.is_empty() || !ir.model.drawings.is_empty(),
    );
    Ok(Decoded {
        ir,
        body,
        source_fidelity: fidelity,
    })
}

fn root_definition() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}
