// SPDX-License-Identifier: Apache-2.0
//! `IronCAD` scene decode.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::HashMap;

use cadmpeg_asm::brep::annotations::annotate;
use cadmpeg_asm::brep::identity_rewrite::Qualifier;
use cadmpeg_asm::brep::loss::{retain_records, settle_losses, AsmLoss};
use cadmpeg_asm::brep::transfer::transfer_into_ir;
use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_asm::dialect::{unverified_message, KernelHeaderRef, DECLARED_CARRIER};
use cadmpeg_asm::kernel_header::KernelHeader;
use cadmpeg_container::compound::ledger::StreamLedger;
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::{DialectLayers, LayerInstance};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationBuilder;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{
    AttributeId, BodyId, IdentityKey, OccurrenceId, ProductDefinitionId, UnknownId,
};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::physics::KG_PER_M3_TO_KG_PER_MM3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity, UnknownRecord};

use crate::animation::ANIMATION;
use crate::appearance::PUBLIC_ACCESS_DATA;
use crate::binding::{self, Place, ResultSpan};
use crate::container::{
    Spare, BREP_DATA, DOCUMENT_DATA, PUBLIC_ACCESS, SHAPE_CONTENTS, SHAPE_DATA,
};
use crate::document_properties::{DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION};
use crate::feature_objects::{FeatureObject, ObjectItems, RecordKey};
use crate::history::{FeatureKernel, FeatureRecord, Held, PartShapes};
use crate::hsf::HSF;
use crate::image_data::IMAGE_DATA;
use crate::legacy::{AccessNode, LegacyAccessTree, LegacyShapeContents, LegacyVersion};
use crate::loss::IronCadLossCode;
use crate::meta_info::META_INFO;
use crate::parasolid::TransmitGeometry;
use crate::placement::{PropertyValue, SceneRecord};
use crate::pmi_draft::PMI_DRAFT_DB;
use crate::preview::PREVIEW;
use crate::shape_contents::{self, SceneObject};
use crate::shared_objects::SHARED_OBJECTS;
use crate::tree::{Kernel, KernelRecord};
use crate::view::VIEW;
use crate::{
    acis, animation, appearance, container, dialect, document_properties, feature_objects, frame,
    history, hsf, image_data, kernel, legacy, meta_info, parasolid, placement, pmi_draft, preview,
    shared_objects, tree, units, vba, view,
};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::ids::MassPropertiesId;
use cadmpeg_ir::physics::{MassProperties, PhysicsTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::Tolerances;

enum BrepStream<'a> {
    Modern(tree::Tree<'a>),
    Legacy(View<'a>),
}

enum AccessStream<'a> {
    Modern(View<'a>),
    Legacy(LegacyAccessTree),
}

enum ContentsStream {
    Modern(Vec<SceneObject>),
    Legacy(LegacyShapeContents),
}

struct LegacyPlacement {
    node: AccessNode,
    name: String,
    transform: Option<Transform>,
    smartpaint: Option<appearance::SmartPaint>,
    facet_mesh: Option<appearance::FacetMesh>,
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let (snapshot, kind) = container::open_classified(ctx, root)?;
    if kind == container::DocumentKind::Drawing {
        return crate::drawing::decode(ctx, root, &snapshot);
    }
    let mut layers = dialect::layers();
    let mut streams = StreamLedger::default();
    let mut losses = Vec::new();
    let mut bodies = Bodies::default();
    let mut scene = Scene::default();
    if !ctx.container_only() {
        let brep = container::read(&mut streams, ctx, &snapshot, BREP_DATA, |stream| {
            let frame = frame::payload(ctx, stream)?;
            trailing_loss(BREP_DATA, frame.trailing, &mut losses);
            if frame.block_size == frame::LEGACY_BLOCK_SIZE {
                Ok(BrepStream::Legacy(frame.payload))
            } else {
                tree::read(frame.payload)
                    .map(BrepStream::Modern)
                    .map_err(CodecError::from)
            }
        })?;
        let access = container::read(&mut streams, ctx, &snapshot, PUBLIC_ACCESS, |stream| {
            if frame::is_framed(stream.window()) {
                let frame = frame::payload(ctx, stream)?;
                trailing_loss(PUBLIC_ACCESS, frame.trailing, &mut losses);
                Ok(AccessStream::Modern(frame.payload))
            } else if legacy::is_legacy_public_access(stream.window()) {
                legacy::parse_public_access(stream)
                    .map(AccessStream::Legacy)
                    .map_err(CodecError::from)
            } else {
                let frame = frame::payload(ctx, stream)?;
                trailing_loss(PUBLIC_ACCESS, frame.trailing, &mut losses);
                Ok(AccessStream::Modern(frame.payload))
            }
        })?;
        let read_shapes = ctx.depth() >= DecodeDepth::Design;
        let objects = container::read(&mut streams, ctx, &snapshot, SHAPE_CONTENTS, |stream| {
            let payload = if frame::is_framed(stream.window()) {
                let frame = frame::payload(ctx, stream)?;
                trailing_loss(SHAPE_CONTENTS, frame.trailing, &mut losses);
                frame.payload
            } else if legacy::is_legacy_shape_contents(stream.window()) {
                stream
            } else {
                let frame = frame::payload(ctx, stream)?;
                trailing_loss(SHAPE_CONTENTS, frame.trailing, &mut losses);
                frame.payload
            };
            if legacy::is_legacy_shape_contents(payload.window()) {
                let contents = legacy::parse_shape_contents(payload)?;
                if read_shapes && contents.version == LegacyVersion::V14 {
                    scene.shapes = feature_objects::legacy(payload.window());
                }
                Ok(ContentsStream::Legacy(contents))
            } else {
                if read_shapes {
                    scene.shapes = feature_objects::modern(payload.window());
                }
                Ok(ContentsStream::Modern(shape_contents::objects(
                    payload.window(),
                )))
            }
        })?;
        let document = container::read(&mut streams, ctx, &snapshot, DOCUMENT_DATA, Ok)?;
        let is_legacy = matches!(brep, Some(BrepStream::Legacy(_)))
            || matches!(access, Some(AccessStream::Legacy(_)))
            || matches!(objects, Some(ContentsStream::Legacy(_)));
        let shape_data = if is_legacy || read_shapes {
            container::read(&mut streams, ctx, &snapshot, SHAPE_DATA, |stream| {
                if frame::is_framed(stream.window()) {
                    let frame = frame::payload(ctx, stream)?;
                    trailing_loss(SHAPE_DATA, frame.trailing, &mut losses);
                    Ok(frame.payload)
                } else {
                    Ok(stream)
                }
            })?
        } else {
            None
        };
        scene.shape_data = shape_data;
        if is_legacy {
            let legacy_brep = match brep {
                Some(BrepStream::Legacy(payload)) => Some(payload),
                _ => None,
            };
            let legacy_access = match access {
                Some(AccessStream::Legacy(tree)) => Some(tree),
                _ => None,
            };
            let legacy_contents = match objects {
                Some(ContentsStream::Legacy(contents)) => Some(contents),
                _ => None,
            };
            if snapshot.stream(BREP_DATA).is_none()
                && !matches!(
                    legacy_contents.as_ref().map(|c| c.version),
                    Some(LegacyVersion::V11)
                )
            {
                losses.push(IronCadLossCode::FrameUnreadable.note("`Brep Data` is not a stream"));
            }
            let (decoded_bodies, legacy_placements) = decode_legacy(
                ctx,
                legacy_access.as_ref(),
                legacy_contents.as_ref(),
                shape_data,
                legacy_brep,
                &mut layers,
                &mut losses,
            )?;
            bodies = decoded_bodies;
            scene.legacy_placements = legacy_placements;
        } else {
            if snapshot.stream(BREP_DATA).is_none() {
                losses.push(IronCadLossCode::FrameUnreadable.note("`Brep Data` is not a stream"));
            }
            let nodes_read = brep.is_some();
            if let Some(BrepStream::Modern(tree)) = brep {
                bodies = classify(ctx, &tree.records, &mut layers, &mut losses)?;
                scene.record_assemblies =
                    tree.records.iter().map(|record| record.assembly).collect();
                scene.record_spans = tree
                    .records
                    .iter()
                    .map(|record| {
                        record.child_start.map(|child_start| ResultSpan {
                            child_start,
                            end: record.end,
                            assembly: record.assembly,
                        })
                    })
                    .collect();
                scene.assemblies = tree.assemblies;
                losses.extend(
                    tree.unread
                        .into_iter()
                        .map(|reason| IronCadLossCode::RecordHeaderUnrecognized.note(reason)),
                );
            }
            if snapshot.stream(PUBLIC_ACCESS).is_none() {
                losses.push(
                    IronCadLossCode::PlacementUnbound
                        .note("`Public Access` is not a stream; bodies stay in their part frames"),
                );
            }
            if let Some(AccessStream::Modern(payload)) = access {
                let records = placement::records(payload.window());
                property_losses(&records, &mut losses);
                scene.records = nodes_read.then_some(records);
            }
            if let Some(ContentsStream::Modern(objects)) = objects {
                scene.objects = Some(objects);
            }
        }
        scene.units = document
            .and_then(|stream| unit_losses(units::scene_units(stream.window()), &mut losses));
        scene_streams(&snapshot, &mut losses);
    }
    let (mut container_losses, stream_parts) = container::reports(streams, ctx, &snapshot)?;
    container_losses.append(&mut losses);
    let mut losses = container_losses;
    bodies.given_up.extend(stream_parts);
    let mut ir = CadIr::empty();
    ir.source = Some(SourceMeta::classified(
        layers,
        std::collections::BTreeMap::default(),
    ));
    let digest = Sha256Digest::digest(root.window());
    if ctx.container_only() {
        let mut source_fidelity = SourceFidelity::new(digest);
        GivenUpPart::commit_all(
            bodies.given_up,
            ctx,
            &mut ir,
            &mut source_fidelity,
            &mut losses,
        )?;
        return Ok(Decoded {
            ir,
            body: {
                let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
                body.losses = losses;
                body
            },
            source_fidelity,
        });
    }
    let result_bodies: Vec<Vec<BodyId>> =
        bodies.results.iter().map(|(_, ids)| ids.clone()).collect();
    let legacy_visuals = scene.legacy_placements.as_ref().map(|placements| {
        let mut paints = Vec::new();
        let mut facets = Vec::new();
        for (ordinal, _) in &bodies.results {
            let placement = placements.get(*ordinal);
            paints.push(placement.and_then(|p| p.smartpaint.clone()));
            facets.push(placement.and_then(|p| p.facet_mesh.clone()));
        }
        LegacyVisuals { paints, facets }
    });
    let mut decoded = transfer(ctx, token, ir, bodies, scene, losses, digest)?;
    optional_last(ctx, &snapshot, &result_bodies, legacy_visuals, &mut decoded)?;
    Ok(decoded)
}

struct LegacyVisuals {
    paints: Vec<Option<appearance::SmartPaint>>,
    facets: Vec<Option<appearance::FacetMesh>>,
}

fn optional_last(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    result_bodies: &[Vec<BodyId>],
    legacy_visuals: Option<LegacyVisuals>,
    decoded: &mut Decoded,
) -> Result<(), CodecError> {
    let ir = &mut decoded.ir;
    let mut spare = Spare::default();
    if let Some(visuals) = legacy_visuals {
        appearance::project_legacy(
            ctx,
            &visuals.paints,
            visuals.facets,
            result_bodies,
            ir,
            &mut spare.losses,
        );
    } else {
        appearance::project(ctx, snapshot, result_bodies, ir, &mut spare)?;
    }
    shared_objects::project(ctx, snapshot, ir, &mut spare)?;
    animation::project(ctx, snapshot, &mut spare)?;
    pmi_draft::project(ctx, snapshot, &mut spare)?;
    preview::project(ctx, snapshot, ir, &mut spare)?;
    image_data::project(ctx, snapshot, ir, &mut spare)?;
    view::project(ctx, snapshot, ir, &mut spare)?;
    meta_info::project(ctx, snapshot, ir, &mut spare)?;
    hsf::project(ctx, snapshot, ir, &mut spare)?;
    document_properties::project(ctx, snapshot, ir, &mut spare)?;
    vba::project(ctx, snapshot, ir, &mut spare)?;
    let losses = &mut decoded.body.losses;
    losses.append(&mut spare.losses);
    GivenUpPart::commit_all(
        spare.given_up,
        ctx,
        ir,
        &mut decoded.source_fidelity,
        losses,
    )
}

#[derive(Default)]
struct Scene<'a> {
    records: Option<Vec<SceneRecord>>,
    legacy_placements: Option<Vec<LegacyPlacement>>,
    units: Option<UnitSystem>,
    assemblies: Vec<tree::Assembly>,
    record_assemblies: Vec<Option<usize>>,
    record_spans: Vec<Option<ResultSpan>>,
    objects: Option<Vec<SceneObject>>,
    shapes: Vec<ObjectItems>,
    shape_data: Option<View<'a>>,
}

#[derive(Default)]
struct Bodies<'a> {
    brep: Option<AsmBrep>,
    acis_headers: Vec<KernelHeader>,
    parasolid: Vec<TransmitGeometry>,
    retained: Vec<UnknownRecord>,
    given_up: Vec<GivenUpPart>,
    results: Vec<(usize, Vec<BodyId>)>,
    pending: Vec<(View<'a>, usize, PendingBody)>,
    features: Vec<FeatureRecord<'a>>,
}

impl Bodies<'_> {
    /// Keeps the rank of a part result record that gives no body.
    fn no_body(&mut self, record: &KernelRecord<'_>, ordinal: usize) {
        if record.follows_node {
            self.results.push((ordinal, Vec::new()));
        }
    }
}

enum PendingBody {
    Acis { brep: Box<AsmBrep>, retained: bool },
    Parasolid(Box<TransmitGeometry>),
}

fn kernel_loss(loss: &AsmLoss<'_>) -> LossNote {
    let code = match loss {
        AsmLoss::FaceBoundaryUnstated(face) => {
            return IronCadLossCode::FaceBoundaryUnstated.note(format!(
                "face {} on a {} states no loop: the face is stated partial",
                face.face.as_str(),
                face.surface_kind
            ))
        }
        AsmLoss::SurfaceUndecoded { faces } => {
            return IronCadLossCode::SurfaceUntyped.note(format!(
                "{} face(s) rest on surface constructions without a decoded carrier",
                faces.values().sum::<usize>()
            ))
        }
        AsmLoss::FacesWithoutSurface { .. } => IronCadLossCode::FacesNotEmitted,
        AsmLoss::SurfaceDelegatedToMesh { .. }
        | AsmLoss::SurfaceCacheUntyped { .. }
        | AsmLoss::SurfaceFieldsUnprojected { .. }
        | AsmLoss::BlendSupportPartial { .. } => IronCadLossCode::SurfaceUntyped,
        AsmLoss::CurveUndecoded { .. } => IronCadLossCode::CurveUndecoded,
        AsmLoss::CurveApproximated(_) => IronCadLossCode::CurveApproximated,
        AsmLoss::PcurveUndecoded { .. } => IronCadLossCode::PcurveUndecoded,
        AsmLoss::UseCurveIntervalInvalid { .. } => IronCadLossCode::UseCurveIntervalInvalid,
        AsmLoss::HelixAxisAssumed { .. } => IronCadLossCode::HelixAxisAssumed,
        AsmLoss::IntersectionWayAssumed { .. } => IronCadLossCode::IntersectionWayAssumed,
        AsmLoss::TolerantCoedgeExtensionUnsettled { .. }
        | AsmLoss::TolerantCoedgeExtensionTailUnread { .. } => {
            IronCadLossCode::BodyExtensionsRetained
        }
        AsmLoss::RecordRetained(_)
        | AsmLoss::RecordsUnread(_)
        | AsmLoss::DuplicateRecordIndices { .. } => IronCadLossCode::BodyRecordsRetained,
        AsmLoss::PcurveTailFlagsDropped { .. } => IronCadLossCode::BodyExtensionsRetained,
        AsmLoss::PcurveIntervalFallback { .. } => IronCadLossCode::PcurveUndecoded,
        AsmLoss::UnmappedSupportChart { .. } | AsmLoss::SupportPcurveDropped { .. } => {
            IronCadLossCode::GeometrySupportChartUnresolved
        }
    };
    code.note(loss.to_string())
}

fn transfer(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    mut ir: CadIr,
    bodies: Bodies<'_>,
    scene: Scene<'_>,
    mut losses: Vec<LossNote>,
    digest: Sha256Digest,
) -> Result<Decoded, CodecError> {
    let Bodies {
        brep,
        acis_headers,
        parasolid,
        retained,
        given_up,
        results,
        pending: _,
        features,
    } = bodies;
    for (name, value) in acis_headers
        .iter()
        .flat_map(KernelHeader::refused_tolerances)
    {
        losses.push(IronCadLossCode::HeaderToleranceUnresolved.note(format!(
            "ACIS header {name} tolerance {value} does not yield a positive finite IR value; keeping the default"
        )));
    }
    let stated = acis_headers.iter().map(|header| {
        let mut tolerances = Tolerances::default();
        header.state_tolerances(&mut tolerances);
        tolerances
    });
    if let Some(largest) = stated.reduce(Tolerances::larger) {
        ir.tolerances = largest;
    }
    let had_kernel_body =
        brep.is_some() || parasolid.iter().any(|decoded| decoded.framed_with_nodes);
    let mut annotations = AnnotationBuilder::new();
    let mut unknowns = Vec::new();
    let mut retained_kinds = std::collections::BTreeMap::new();
    if let Some(brep) = brep {
        let (_, remainder) = transfer_into_ir(ctx, &mut ir, token, brep)?;
        losses.extend(settle_losses(
            remainder.losses(),
            &ir.geometry.procedural_curves,
            kernel_loss,
        ));
        let untyped = remainder
            .unknowns
            .iter()
            .filter(|record| !remainder.retained_kinds.contains_key(record.id()))
            .count();
        if untyped > 0 {
            losses.push(IronCadLossCode::BodyRecordsRetained.note(format!(
                "{untyped} ACIS record(s) have no typed projection; source records retained"
            )));
        }
        annotate(&mut annotations, &remainder.annotation_records, |stream| {
            cadmpeg_ir::stream_name!("ironcad:").with_suffix(stream)
        })?;
        unknowns = remainder.unknowns;
        retained_kinds = remainder.retained_kinds;
    }
    for decoded in parasolid {
        ir.geometry.append(decoded.geometry);
        ir.model.attributes.extend(decoded.attributes);
        unknowns.extend(decoded.unknowns);
    }
    unknowns.extend(retained);
    let geometry_transferred = ir.has_transferred_geometry();
    if !geometry_transferred && had_kernel_body {
        losses.push(
            IronCadLossCode::GeometryFramedWithoutCarriers
                .note("the kernel body framed but its records decoded no geometry carriers"),
        );
    }
    let mut source_fidelity = SourceFidelity::with_annotations(annotations.build(), digest);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    let spans: Option<Vec<ResultSpan>> = results
        .iter()
        .map(|(ordinal, _)| scene.record_spans.get(*ordinal).copied().flatten())
        .collect();
    let parts = part_shapes(&scene, spans.as_deref());
    let results: Vec<(Option<usize>, Vec<BodyId>)> = results
        .into_iter()
        .map(|(ordinal, ids)| {
            let assembly = scene.record_assemblies.get(ordinal).copied().flatten();
            (assembly, ids)
        })
        .collect();
    let placed = if let Some(placements) = &scene.legacy_placements {
        place_legacy(ctx, &mut ir, &results, placements)?
    } else {
        match &scene.records {
            Some(records) => {
                let places = match (&scene.objects, spans) {
                    (Some(objects), Some(spans)) if !objects.is_empty() => Some(identity_binding(
                        records,
                        objects,
                        &spans,
                        &scene.assemblies,
                        &mut losses,
                    )),
                    _ => rank_binding(records, results.len(), &scene.assemblies, &mut losses),
                };
                match places {
                    Some(places) => place(
                        ctx,
                        &mut ir,
                        &results,
                        records,
                        &places,
                        &scene.assemblies,
                        &mut losses,
                    )?,
                    None => Vec::new(),
                }
            }
            None => Vec::new(),
        }
    };
    let settled = history::project(ctx, &mut ir, &parts, &features, &mut losses)?;
    for record in features {
        let class = match settled.get(&record.ordinal) {
            Some(Held::All) => continue,
            Some(Held::Solid) => ArenaClass::Model,
            None => {
                if ctx.depth() >= DecodeDepth::Design {
                    losses.push(feature_shape(&record.carrier));
                }
                ArenaClass::Design
            }
        };
        unknowns.push(retained_record(ctx, record.bytes, record.ordinal, class)?);
    }
    retain_records(
        ctx,
        &mut ir,
        &mut source_fidelity,
        dialect::registry_ids::FORMAT,
        unknowns,
        &retained_kinds,
    )?;
    if let Some(root) = ir.state_root_definition(
        ctx,
        ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "model", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        ),
        ExternalDocument::default(),
    )? {
        root.occurrences.extend(placed);
        root.units = scene.units;
    }
    Ok(Decoded {
        ir,
        body: {
            let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
            body.losses = losses;
            body
        },
        source_fidelity,
    })
}

/// The shapes of each part, with the key of its product definition.
fn part_shapes(scene: &Scene<'_>, spans: Option<&[ResultSpan]>) -> Vec<PartShapes> {
    let Some(data) = scene.shape_data.map(View::window) else {
        return Vec::new();
    };
    let work = feature_objects::work(data);
    let shapes: Vec<Vec<FeatureObject>> = if let Some(placements) = &scene.legacy_placements {
        placements
            .iter()
            .map(|placement| {
                feature_objects::legacy_part(&scene.shapes, &placement.node, data, &work)
            })
            .collect()
    } else {
        spans
            .unwrap_or_default()
            .iter()
            .map(|span| {
                feature_objects::modern_part(&scene.shapes, span.child_start..span.end, data, &work)
            })
            .collect()
    };
    shapes
        .into_iter()
        .enumerate()
        .map(|(result, shapes)| PartShapes {
            definition: definition_id(result),
            result,
            shapes,
        })
        .collect()
}

fn definition_id(result: usize) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("ironcad", "model", "product-definition"),
        u64_from_index(result),
    )
}

fn trailing_loss(name: &str, trailing: usize, losses: &mut Vec<LossNote>) {
    if trailing > 0 {
        losses.push(IronCadLossCode::FrameTrailingBytes.note(format!(
            "`{name}`: {trailing} byte(s) after the last block of the frame are not read"
        )));
    }
}

fn classify<'a>(
    ctx: &DecodeContext<'_>,
    records: &[KernelRecord<'a>],
    layers: &mut DialectLayers,
    losses: &mut Vec<LossNote>,
) -> Result<Bodies<'a>, CodecError> {
    let acis_count = records
        .iter()
        .filter(|record| record.kernel == Kernel::Acis)
        .count();
    let acis_instance = if acis_count > 1 {
        LayerInstance::Tagged
    } else {
        LayerInstance::Sole
    };
    let mut parasolid = Vec::new();
    let mut bodies = Bodies::default();
    for (ordinal, record) in records.iter().enumerate() {
        let carrier = format!("{BREP_DATA}/record {ordinal}");
        if !record.canonical_header {
            losses.push(IronCadLossCode::RecordHeaderUnrecognized.note(format!(
                "{carrier}: the marker low byte differs from 0x01 or the header words \
                         differ from 1, 1, 1, 0; the record is read by its kernel tag"
            )));
        }
        match record.kernel {
            Kernel::Parasolid => {
                match kernel::parasolid_schema(record.bytes) {
                    Ok(schema) => {
                        parasolid.push((schema, cadmpeg_parasolid::Carrier::new(carrier.clone())));
                    }
                    Err(error) => losses.push(
                        IronCadLossCode::KernelPrologueUnreadable
                            .note(format!("{carrier}: {error}")),
                    ),
                }
                parasolid_body(ctx, record, ordinal, &mut bodies)?;
            }
            Kernel::Acis => {
                let header = match kernel::acis_header(record.bytes) {
                    Ok(header) => header,
                    Err(error) => {
                        let part = kernel_part(record, ordinal);
                        bodies.given_up.push(ctx.give_up_part(
                            part,
                            Cause::Undecoded,
                            CodecError::malformed(format_args!("{carrier}: {error}")),
                        )?);
                        bodies.no_body(record, ordinal);
                        continue;
                    }
                };
                let matched = cadmpeg_asm::dialect::classify_layer(
                    KernelHeaderRef::Binary(&header),
                    &carrier,
                    acis_instance,
                );
                if let Err(duplicate) = layers.insert(matched) {
                    losses.push(
                        IronCadLossCode::DialectLayerCollision
                            .note(duplicate.omission("the scene")),
                    );
                }
                acis_body(ctx, record, ordinal, &header, &mut bodies, losses)?;
            }
            Kernel::Other(tag) => {
                losses.push(IronCadLossCode::KernelUnrecognized.note(format!(
                    "{carrier}: kernel tag {tag:#010x} is not ACIS or Parasolid"
                )));
                bodies.given_up.push(ctx.give_up_part(
                    kernel_part(record, ordinal),
                    Cause::Undecoded,
                    CodecError::malformed(format_args!(
                        "{carrier}: no decoder reads kernel tag {tag:#010x}"
                    )),
                )?);
                bodies.no_body(record, ordinal);
            }
        }
    }
    let report = cadmpeg_parasolid::add_layers(
        layers,
        parasolid,
        crate::IronCadCodec::VERIFIED_PARASOLID_GRAMMARS,
    );
    for message in report.collisions {
        losses.push(IronCadLossCode::DialectLayerCollision.note(message));
    }
    losses.extend(
        unverified_acis(layers)
            .chain(report.unverified)
            .map(|message| IronCadLossCode::KernelDialectUnverified.note(message)),
    );
    settle(ctx, &mut bodies, losses)?;
    Ok(bodies)
}

/// What each ACIS record of an unverified dialect declares, by its carrier.
fn unverified_acis(layers: &DialectLayers) -> impl Iterator<Item = String> + '_ {
    layers.iter().filter_map(|matched| {
        let carrier = matched.declared().get(DECLARED_CARRIER)?;
        unverified_message(&format!("ACIS record {carrier}"), matched)
    })
}

fn acis_body<'a>(
    ctx: &DecodeContext<'_>,
    record: &KernelRecord<'a>,
    ordinal: usize,
    header: &cadmpeg_asm::kernel_header::BinaryHeader,
    bodies: &mut Bodies<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let carrier = format!("{BREP_DATA}/record {ordinal}");
    if !record.follows_node {
        bodies.features.push(FeatureRecord {
            ordinal,
            carrier,
            bytes: record.bytes,
            key: Some(RecordKey::End(record.end)),
            kernel: FeatureKernel::AcisBinary,
        });
        return Ok(());
    }
    let stream = format!("{BREP_DATA}/record-{ordinal}");
    let mut cause = Cause::Undecoded;
    let decoded = ctx.run_part(|| {
        acis::decode(ctx, record.bytes, header, &stream)
            .map(|decoded| {
                (
                    decoded.brep,
                    decoded.extensions,
                    decoded.unread,
                    decoded.unread_tail,
                )
            })
            .map_err(|failure| {
                cause = failure.cause;
                failure.error
            })
    })?;
    let (brep, extensions, unread, unread_tail) = match decoded {
        Ok(decoded) => decoded,
        Err(error) => {
            bodies.no_body(record, ordinal);
            let part = kernel_part(record, ordinal);
            bodies.given_up.push(ctx.give_up_part(part, cause, error)?);
            return Ok(());
        }
    };
    let retained = unread.is_some() || extensions.is_some();
    bodies.pending.push((
        record.bytes,
        ordinal,
        PendingBody::Acis {
            brep: Box::new(brep),
            retained,
        },
    ));
    bodies.acis_headers.push(header.metadata.clone());
    for field in header.metadata.unreadable_product_fields() {
        losses.push(IronCadLossCode::HeaderMetadataUnresolved.note(format!(
            "{carrier}: ACIS header {field} is unreadable; independent records retained"
        )));
    }
    if let Some(text) = unread_tail {
        losses.push(
            IronCadLossCode::BodyPartitionUnread
                .note(format!("{carrier}: {text}; the kernel record is retained")),
        );
    } else if let Some(offset) = unread {
        losses.push(IronCadLossCode::BodyPartitionUnread.note(format!(
            "{carrier}: the ACIS stream holds bytes after its solved records from offset \
             {offset} of the kernel bytes; the kernel record is retained"
        )));
    }
    if let Some(text) = extensions {
        losses.push(
            IronCadLossCode::BodyExtensionsRetained
                .note(format!("{carrier}: {text}; the kernel record is retained")),
        );
    }
    if retained {
        let record = retained_record(ctx, record.bytes, ordinal, ArenaClass::Model)?;
        bodies.retained.push(record);
    }
    Ok(())
}

fn parasolid_body<'a>(
    ctx: &DecodeContext<'_>,
    record: &KernelRecord<'a>,
    ordinal: usize,
    bodies: &mut Bodies<'a>,
) -> Result<(), CodecError> {
    let carrier = format!("{BREP_DATA}/record {ordinal}");
    if !record.follows_node {
        bodies.features.push(FeatureRecord {
            ordinal,
            carrier,
            bytes: record.bytes,
            key: Some(RecordKey::End(record.end)),
            kernel: FeatureKernel::Parasolid,
        });
        return Ok(());
    }
    let stream = format!("{BREP_DATA}/record-{ordinal}");
    let part = kernel_part(record, ordinal);
    match ctx.decode_part(part, Cause::Undecoded, &mut bodies.given_up, || {
        parasolid::decode(ctx, record.bytes, &stream)
    })? {
        Some(decoded) => {
            bodies.pending.push((
                record.bytes,
                ordinal,
                PendingBody::Parasolid(Box::new(decoded)),
            ));
        }
        None => bodies.no_body(record, ordinal),
    }
    Ok(())
}

fn settle(
    ctx: &DecodeContext<'_>,
    bodies: &mut Bodies<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let pending = std::mem::take(&mut bodies.pending);
    let qualify = pending.len() > 1;
    for (record_bytes, ordinal, body) in pending {
        let carrier = format!("{BREP_DATA}/record {ordinal}");
        let namespace = format!("record-{ordinal}");
        let namespace = qualify.then_some(namespace.as_str());
        let part = kernel_bytes_part(record_bytes, ordinal);
        let settled = ctx.decode_part(
            part,
            Cause::Undecoded,
            &mut bodies.given_up,
            || match body {
                PendingBody::Acis { brep, retained } => match namespace {
                    Some(namespace) => {
                        let brep =
                            Qualifier::new(acis::ID_FORMAT, namespace).qualify(ctx, *brep)?;
                        Ok(PendingBody::Acis {
                            brep: Box::new(brep),
                            retained,
                        })
                    }
                    None => Ok(PendingBody::Acis { brep, retained }),
                },
                PendingBody::Parasolid(decoded) => parasolid::qualify(ctx, *decoded, namespace)
                    .map(|decoded| PendingBody::Parasolid(Box::new(decoded))),
            },
        )?;
        match settled {
            Some(PendingBody::Acis { mut brep, retained }) => {
                let stream = cadmpeg_ir::stream_name!("ironcad:")
                    .with_suffix(format!("{BREP_DATA}/record-{ordinal}"));
                for withheld in std::mem::take(&mut brep.withheld) {
                    let mut part = withheld
                        .part(dialect::registry_ids::FORMAT)
                        .in_stream(stream.clone());
                    if retained {
                        part = part.digest_only();
                    }
                    bodies.given_up.push(ctx.give_up_part(
                        part,
                        withheld.cause,
                        withheld.error(),
                    )?);
                }
                bodies.results.push((
                    ordinal,
                    brep.bodies.iter().map(|body| body.id.clone()).collect(),
                ));
                match &mut bodies.brep {
                    Some(merged) => merged.append(*brep),
                    None => bodies.brep = Some(*brep),
                }
            }
            Some(PendingBody::Parasolid(mut decoded)) => {
                let prefix = parasolid::identity_prefix(namespace);
                for mut loss in std::mem::take(&mut decoded.losses) {
                    loss.message = format!(
                        "{carrier}: {}",
                        parasolid::rewrite_message(&loss.message, &prefix)
                    );
                    losses.push(loss);
                }
                bodies.given_up.append(&mut decoded.given_up);
                bodies.results.push((
                    ordinal,
                    decoded
                        .geometry
                        .bodies
                        .iter()
                        .map(|body| body.id.clone())
                        .collect(),
                ));
                bodies.parasolid.push(*decoded);
            }
            None => bodies.results.push((ordinal, Vec::new())),
        }
    }
    bodies.results.sort_by_key(|(ordinal, _)| *ordinal);
    Ok(())
}

fn kernel_part<'r>(record: &'r KernelRecord<'_>, ordinal: usize) -> Part<'r> {
    kernel_bytes_part(record.bytes, ordinal)
}

fn kernel_bytes_part(bytes: View<'_>, ordinal: usize) -> Part<'_> {
    Part::at(
        "ironcad",
        "kernel-record",
        0,
        bytes.window(),
        [ArenaClass::Model],
    )
    .in_stream(
        cadmpeg_ir::stream_name!("ironcad:").with_suffix(format!("{BREP_DATA}/record-{ordinal}")),
    )
}

fn decode_legacy<'a>(
    ctx: &DecodeContext<'a>,
    access: Option<&LegacyAccessTree>,
    contents: Option<&LegacyShapeContents>,
    shape_data: Option<View<'a>>,
    brep: Option<View<'a>>,
    layers: &mut DialectLayers,
    losses: &mut Vec<LossNote>,
) -> Result<(Bodies<'a>, Option<Vec<LegacyPlacement>>), CodecError> {
    let mut bodies = Bodies::default();
    let (parts, placements, stream_name) =
        if let (Some(access), Some(contents), Some(shape_data)) = (access, contents, shape_data) {
            let resolved = match legacy::resolve_parts(access, contents, shape_data, brep, losses) {
                Ok(parts) => parts,
                Err(error) => {
                    losses.push(IronCadLossCode::FrameUnreadable.note(format!(
                        "legacy scene resolution failed: {}",
                        CodecError::from(error)
                    )));
                    return Ok((bodies, None));
                }
            };
            let source_stream = if contents.version == LegacyVersion::V11 {
                SHAPE_DATA
            } else {
                BREP_DATA
            };
            if let (LegacyVersion::V14, Some(brep_view)) = (contents.version, brep) {
                let part_offsets: Vec<usize> = resolved
                    .iter()
                    .filter_map(|part| part.brep_offset)
                    .collect();
                let max_end = resolved
                    .iter()
                    .filter_map(|part| part.brep_end)
                    .max()
                    .unwrap_or(0);
                let features =
                    legacy::feature_records_in_range(brep_view, max_end, &part_offsets, losses);
                for (index, (offset, sat)) in features.into_iter().enumerate() {
                    bodies.features.push(FeatureRecord {
                        ordinal: resolved.len() + index,
                        carrier: format!("{BREP_DATA}/feature {index}"),
                        bytes: sat,
                        key: Some(RecordKey::Start(offset)),
                        kernel: FeatureKernel::AcisText,
                    });
                }
            }
            let placements: Vec<LegacyPlacement> = resolved
                .iter()
                .map(|part| LegacyPlacement {
                    node: part.node.clone(),
                    name: part.name.clone(),
                    transform: part.transform,
                    smartpaint: part.smartpaint.clone(),
                    facet_mesh: part.facet_mesh.clone(),
                })
                .collect();
            let sats: Vec<Vec<View<'a>>> = resolved.into_iter().map(|part| part.sats).collect();
            (sats, Some(placements), source_stream)
        } else if let Some(brep_view) = brep {
            let walked = legacy::fallback_brep_records(brep_view, losses);
            let mut result_sats = Vec::new();
            let mut feature_ordinal = 0usize;
            for (is_result, sats) in walked {
                if is_result {
                    result_sats.push(sats);
                } else {
                    for sat in sats {
                        bodies.features.push(FeatureRecord {
                            ordinal: 10_000 + feature_ordinal,
                            carrier: format!("{BREP_DATA}/feature {feature_ordinal}"),
                            bytes: sat,
                            key: None,
                            kernel: FeatureKernel::AcisText,
                        });
                        feature_ordinal += 1;
                    }
                }
            }
            (result_sats, None, BREP_DATA)
        } else {
            return Ok((bodies, None));
        };

    let total_sats: usize = parts.iter().map(Vec::len).sum();
    let acis_instance = if total_sats > 1 {
        LayerInstance::Tagged
    } else {
        LayerInstance::Sole
    };

    for (ordinal, sats) in parts.into_iter().enumerate() {
        let multi_sat = sats.len() > 1;
        let mut merged: Option<AsmBrep> = None;
        let mut retained_any = false;
        let mut first_view = None;
        for (sat_idx, sat_view) in sats.into_iter().enumerate() {
            first_view.get_or_insert(sat_view);
            let carrier = if sat_idx == 0 {
                format!("{stream_name}/record {ordinal}")
            } else {
                format!("{stream_name}/record {ordinal}/{sat_idx}")
            };
            let stream = format!("{stream_name}/record-{ordinal}-{sat_idx}");
            let mut cause = Cause::Undecoded;
            let decoded = ctx.run_part(|| {
                acis::decode_text(ctx, sat_view, &stream).map_err(|failure| {
                    cause = failure.cause;
                    failure.error
                })
            })?;
            let decoded = match decoded {
                Ok(decoded) => decoded,
                Err(error) => {
                    let part = kernel_bytes_part(sat_view, ordinal);
                    bodies.given_up.push(ctx.give_up_part(part, cause, error)?);
                    continue;
                }
            };
            let matched = cadmpeg_asm::dialect::classify_layer(
                KernelHeaderRef::Text(decoded.terminator, &decoded.header),
                &carrier,
                acis_instance,
            );
            if let Err(duplicate) = layers.insert(matched) {
                losses.push(
                    IronCadLossCode::DialectLayerCollision.note(duplicate.omission("the scene")),
                );
            }
            if let Some(text) = decoded.extensions {
                losses.push(
                    IronCadLossCode::BodyExtensionsRetained
                        .note(format!("{carrier}: {text}; the kernel record is retained")),
                );
                if !retained_any {
                    let record = retained_record(ctx, sat_view, ordinal, ArenaClass::Model)?;
                    bodies.retained.push(record);
                    retained_any = true;
                }
            }
            if let Some(offset) = decoded.unread {
                losses.push(IronCadLossCode::BodyPartitionUnread.note(format!(
                    "{carrier}: the ACIS stream holds bytes after its solved records from offset \
                     {offset} of the kernel bytes; the kernel record is retained"
                )));
                if !retained_any {
                    let record = retained_record(ctx, sat_view, ordinal, ArenaClass::Model)?;
                    bodies.retained.push(record);
                    retained_any = true;
                }
            }
            for diagnostic in decoded.framing {
                use cadmpeg_asm::sat::StreamDiagnosticKind;
                let code = match diagnostic.kind {
                    StreamDiagnosticKind::SharedPcurveUnit => {
                        IronCadLossCode::GeometrySharedPcurveUnitConflict
                    }
                    StreamDiagnosticKind::Metadata | StreamDiagnosticKind::Terminator => {
                        IronCadLossCode::HeaderMetadataUnresolved
                    }
                    StreamDiagnosticKind::Tolerance => IronCadLossCode::HeaderToleranceUnresolved,
                    StreamDiagnosticKind::Units => IronCadLossCode::UnitsUnrecognized,
                    StreamDiagnosticKind::Unread => IronCadLossCode::BodyPartitionUnread,
                };
                losses.push(code.note(format!(
                    "{carrier}: byte {}: {}",
                    diagnostic.error.offset, diagnostic.error.reason
                )));
            }
            let brep = if multi_sat {
                let scope = format!("sat-{sat_idx}");
                Qualifier::new(acis::ID_FORMAT, &scope).qualify(ctx, decoded.brep)?
            } else {
                decoded.brep
            };
            bodies.acis_headers.push(decoded.header);
            match &mut merged {
                Some(existing) => existing.append(brep),
                None => merged = Some(brep),
            }
        }
        match (merged, first_view) {
            (Some(brep), Some(view)) => {
                bodies.pending.push((
                    view,
                    ordinal,
                    PendingBody::Acis {
                        brep: Box::new(brep),
                        retained: retained_any,
                    },
                ));
            }
            _ => {
                bodies.results.push((ordinal, Vec::new()));
            }
        }
    }
    losses.extend(
        unverified_acis(layers)
            .map(|message| IronCadLossCode::KernelDialectUnverified.note(message)),
    );
    settle(ctx, &mut bodies, losses)?;
    Ok((bodies, placements))
}

fn place_legacy(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    results: &[(Option<usize>, Vec<BodyId>)],
    placements: &[LegacyPlacement],
) -> Result<Vec<OccurrenceId>, CodecError> {
    if placements.is_empty() {
        return Ok(Vec::new());
    }
    ctx.charge_entities(
        u64_from_index(2 * placements.len()),
        "IronCAD legacy part definitions and occurrences",
    )?;
    let mut placed = Vec::new();
    for (ordinal, placement) in placements.iter().enumerate() {
        let bodies = results
            .get(ordinal)
            .map_or(&[][..], |(_, ids)| ids.as_slice());
        let key = u64_from_index(ordinal);
        let definition_id = definition_id(ordinal);
        let mut definition = ProductDefinition::new(definition_id.clone(), Storage::Embedded);
        definition.kind = Some(ProductDefinitionKind::Part);
        definition.source_name = Some(placement.name.clone());
        definition.bodies = bodies.to_vec();
        ir.model.product_definitions.push(definition);
        let occurrence_id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "model", "occurrence"),
            key,
        );
        let mut occurrence =
            Occurrence::new(occurrence_id.clone(), definition_id, placement.transform);
        occurrence.name = Some(placement.name.clone());
        ir.model.occurrences.push(occurrence);
        placed.push(occurrence_id);
    }
    Ok(placed)
}

fn feature_shape(carrier: &str) -> LossNote {
    IronCadLossCode::FeatureShapeRetained.note(format!(
        "{carrier}: the record lies in the node before a part result record and is read as a \
         feature shape of that part; the kernel record is retained"
    ))
}

fn property_losses(records: &[SceneRecord], losses: &mut Vec<LossNote>) {
    for record in records.iter().filter(|record| record.version_unrecognized) {
        losses.push(
            IronCadLossCode::PlacementRecordVersionUnrecognized.note(format!(
                "record `{}` stores a version other than 2 or 3 for a part or assembly, or 1 or 2 \
             for a part copy, and is read in the known form of its class",
                record.name
            )),
        );
    }
    for record in records {
        if let Some(name) = &record.unread_property {
            losses.push(IronCadLossCode::PropertyUnread.note(format!(
                "record `{}`: property `{name}` stores a value type that is not read; it and \
                 each later property of such a type are not transferred",
                record.name
            )));
        }
    }
}

fn embedded_set(
    ir: &mut CadIr,
    body_positions: &HashMap<BodyId, usize>,
    record: &SceneRecord,
    bodies: &[BodyId],
    losses: &mut Vec<LossNote>,
) {
    let Some((class, set)) = &record.embedded else {
        return;
    };
    let mut named = None;
    if let ([body], true) = (bodies, *class == placement::BODY_SET_CLASS) {
        if let Some((_, PropertyValue::Text(name))) = set.iter().find(|(key, _)| key == "PartName")
        {
            if let Some(target) = body_positions
                .get(body)
                .and_then(|&at| ir.geometry.bodies.get_mut(at))
            {
                target.name = Some(name.clone());
                named = Some("PartName");
            }
        }
    }
    let rest: Vec<&str> = set
        .iter()
        .map(|(key, _)| key.as_str())
        .filter(|key| Some(*key) != named)
        .collect();
    if !rest.is_empty() {
        losses.push(IronCadLossCode::PropertyUnread.note(format!(
            "record `{}`: the properties {} of the property set of class {class:#010x} before \
             the matrix are not transferred",
            record.name,
            rest.join(", ")
        )));
    }
}

fn matrix_losses(scene: &[SceneRecord], losses: &mut Vec<LossNote>) {
    for record in scene.iter().filter(|record| record.matrix_searched) {
        losses.push(IronCadLossCode::PlacementMatrixSearched.note(format!(
            "record `{}`: the matrix lies at no fixed offset after the `ModelGUID` text; the \
             first rigid matrix after a flag byte `1` is read as the record matrix",
            record.name
        )));
    }
}

fn rank_binding(
    scene: &[SceneRecord],
    results: usize,
    tree_assemblies: &[tree::Assembly],
    losses: &mut Vec<LossNote>,
) -> Option<Vec<Option<Place>>> {
    let parts = scene
        .iter()
        .filter(|record| record.is_part() && !record.copy)
        .count();
    let assembly_records = scene
        .iter()
        .filter(|record| !record.is_part() && !record.copy)
        .count();
    if parts != results {
        losses.push(IronCadLossCode::PlacementUnbound.note(format!(
            "`Public Access` holds {parts} part record(s) and `Brep Data` holds {results} part \
             result record(s); bodies stay in their part frames"
        )));
        return None;
    }
    if parts == 0 {
        return Some(Vec::new());
    }
    losses.push(IronCadLossCode::PlacementBoundByOrder.note(
        "each `Public Access` part record, a part record after its feature records or a \
         version 2 part copy record, is bound to the `Brep Data` part result record of the \
         same rank, and its matrix places the part frame in its assembly as a row-vector \
         rotation and a translation in metres",
    ));
    let nested = assembly_records == tree_assemblies.len();
    if nested && assembly_records > 0 {
        losses.push(IronCadLossCode::AssemblyBoundByOrder.note(format!(
            "{assembly_records} `Public Access` assembly record(s) are bound to the `Brep Data` \
             nodes that hold pairs, in the order the nodes end"
        )));
    } else if !nested {
        losses.push(IronCadLossCode::AssemblyFlattened.note(format!(
            "`Public Access` holds {assembly_records} assembly record(s) and `Brep Data` holds \
             {} assembly node(s); the assemblies are not transferred, and each part is placed \
             in the scene by its own matrix",
            tree_assemblies.len()
        )));
    }
    let (mut part_rank, mut assembly_rank) = (0, 0);
    for record in scene.iter().filter(|record| record.copy) {
        losses.push(IronCadLossCode::PlacementUnbound.note(format!(
            "record `{}`: rank binds no copy record to its source; it is not placed",
            record.name
        )));
    }
    let places = scene
        .iter()
        .map(|record| {
            if record.copy {
                None
            } else if record.is_part() {
                part_rank += 1;
                Some(Place::Part(part_rank - 1))
            } else if nested {
                assembly_rank += 1;
                Some(Place::Assembly(assembly_rank - 1))
            } else {
                None
            }
        })
        .collect();
    Some(places)
}

pub(crate) fn identity_binding(
    scene: &[SceneRecord],
    objects: &[SceneObject],
    spans: &[ResultSpan],
    tree_assemblies: &[tree::Assembly],
    losses: &mut Vec<LossNote>,
) -> Vec<Option<Place>> {
    let bound = binding::bind(scene, objects, spans, tree_assemblies);
    if !bound.structural {
        losses.push(IronCadLossCode::PlacementBoundByIdentity.note(
            "each `Public Access` record is bound to the `Shape Contents` object of its name and \
             identifier, taken in stored order where several match, and the object to the part \
             result record or assembly node that ends at its `Brep Data` end; the record matrix \
             places the frame in its parent as a row-vector rotation and a translation in metres",
        ));
    }
    for (position, record) in scene.iter().enumerate() {
        let unplaced = if bound.repeats[position] {
            Some("its `Shape Contents` object is bound to an earlier record")
        } else if bound.places[position].is_none() {
            Some("no `Shape Contents` object binds it to a part result record or an assembly node")
        } else {
            None
        };
        if let Some(why) = unplaced {
            losses.push(
                IronCadLossCode::PlacementUnbound
                    .note(format!("record `{}`: {why}; it is not placed", record.name)),
            );
        }
        if bound.unmatched_paths[position] {
            losses.push(IronCadLossCode::PlacementCopyPathUnmatched.note(format!(
                "copy record `{}`: no result record of the source identifier lies in the \
                 assemblies that its copy path names; the copy places a source of its name, \
                 else the first source",
                record.name
            )));
        }
    }
    let places: Vec<Option<Place>> = bound
        .places
        .into_iter()
        .zip(bound.repeats)
        .map(|(place, repeat)| place.filter(|_| !repeat))
        .collect();
    let mut bound_assemblies: Vec<bool> = tree_assemblies.iter().map(|_| false).collect();
    for place in &places {
        if let Some(Place::Assembly(tree)) = place {
            if let Some(slot) = bound_assemblies.get_mut(*tree) {
                *slot = true;
            }
        }
    }
    let unowned = spans
        .iter()
        .filter_map(|span| span.assembly)
        .filter(|tree| bound_assemblies.get(*tree) == Some(&false))
        .count();
    if unowned > 0 {
        losses.push(IronCadLossCode::AssemblyFlattened.note(format!(
            "{unowned} part result record(s) lie in assembly nodes that no assembly record binds; \
             their parts are placed in the next bound parent by their own matrix"
        )));
    }
    places
}

fn place(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    results: &[(Option<usize>, Vec<BodyId>)],
    scene: &[SceneRecord],
    places: &[Option<Place>],
    tree_assemblies: &[tree::Assembly],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<OccurrenceId>, CodecError> {
    let count = places.iter().flatten().count();
    if count == 0 {
        return Ok(Vec::new());
    }
    ctx.charge_entities(
        u64_from_index(2 * count),
        "IronCAD part and assembly definitions and occurrences",
    )?;
    matrix_losses(scene, losses);
    let mut body_positions = HashMap::new();
    for (at, body) in ir.geometry.bodies.iter().enumerate() {
        body_positions.entry(body.id.clone()).or_insert(at);
    }
    let mut part_owners: Vec<Option<usize>> = results.iter().map(|_| None).collect();
    let mut assembly_owners: Vec<Option<usize>> = tree_assemblies.iter().map(|_| None).collect();
    for (position, (record, place)) in scene.iter().zip(places).enumerate() {
        let slot = match place {
            Some(Place::Part(result)) => part_owners.get_mut(*result),
            Some(Place::Assembly(tree)) => assembly_owners.get_mut(*tree),
            None => None,
        };
        if let Some(slot) = slot {
            if slot.is_none_or(|owner| scene[owner].copy && !record.copy) {
                *slot = Some(position);
            }
        }
    }
    let mut assemblies: Vec<Option<ProductDefinition>> =
        tree_assemblies.iter().map(|_| None).collect();
    for (tree, owner) in assembly_owners.iter().enumerate() {
        let Some(record) = owner.map(|position| &scene[position]) else {
            continue;
        };
        let key = u64_from_index(tree);
        let definition_id = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "model", "assembly-definition"),
            key,
        );
        let mut definition = ProductDefinition::new(definition_id, Storage::Embedded);
        definition.kind = Some(ProductDefinitionKind::Assembly);
        definition.source_name = Some(record.name.clone());
        let rank = u64_from_index(results.len() + tree);
        part_properties(ctx, ir, record, &mut definition, rank)?;
        if let Some(mass) = mass_properties(record, &definition.id, rank, losses) {
            ir.model.mass_properties.push(mass);
        }
        assemblies[tree] = Some(definition);
    }
    let owner = |tree: Option<usize>, assemblies: &[Option<ProductDefinition>]| {
        let mut at = tree;
        while let Some(index) = at {
            if assemblies[index].is_some() {
                return Some(index);
            }
            at = tree_assemblies[index].parent;
        }
        None
    };
    let mut definitions: Vec<Option<ProductDefinitionId>> = results.iter().map(|_| None).collect();
    let mut placed = Vec::new();
    for (ordinal, (record, place)) in scene.iter().zip(places).enumerate() {
        let Some(place) = place else {
            continue;
        };
        if record.transform.is_none() {
            losses.push(IronCadLossCode::PlacementUnbound.note(format!(
                "record `{}` stores no affine matrix; its frame is placed at its parent origin",
                record.name
            )));
        }
        let key = u64_from_index(ordinal);
        let (prototype, parent, namespace) = match *place {
            Place::Part(result) => {
                let (pair_assembly, bodies) = &results[result];
                let prototype = match &definitions[result] {
                    Some(id) => id.clone(),
                    None => {
                        let owner = part_owners[result].map_or(record, |position| &scene[position]);
                        let id = part_definition(
                            ctx,
                            ir,
                            &body_positions,
                            owner,
                            result,
                            bodies,
                            losses,
                        )?;
                        definitions[result] = Some(id.clone());
                        id
                    }
                };
                (
                    prototype,
                    owner(*pair_assembly, &assemblies),
                    cadmpeg_ir::identity_namespace!("ironcad", "model", "occurrence"),
                )
            }
            Place::Assembly(tree) => {
                let Some(definition) = &assemblies[tree] else {
                    continue;
                };
                (
                    definition.id.clone(),
                    owner(tree_assemblies[tree].parent, &assemblies),
                    cadmpeg_ir::identity_namespace!("ironcad", "model", "assembly-occurrence"),
                )
            }
        };
        let occurrence_id = OccurrenceId::compose(&namespace, key);
        let mut occurrence = Occurrence::new(occurrence_id.clone(), prototype, record.transform);
        occurrence.name = Some(record.name.clone());
        ir.model.occurrences.push(occurrence);
        match parent.and_then(|index| assemblies[index].as_mut()) {
            Some(definition) => definition.occurrences.push(occurrence_id),
            None => placed.push(occurrence_id),
        }
    }
    ir.model
        .product_definitions
        .extend(assemblies.into_iter().flatten());
    Ok(placed)
}

fn part_definition(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    body_positions: &HashMap<BodyId, usize>,
    record: &SceneRecord,
    result: usize,
    bodies: &[BodyId],
    losses: &mut Vec<LossNote>,
) -> Result<ProductDefinitionId, CodecError> {
    let key = u64_from_index(result);
    let definition_id = definition_id(result);
    let mut definition = ProductDefinition::new(definition_id.clone(), Storage::Embedded);
    definition.kind = Some(ProductDefinitionKind::Part);
    definition.source_name = Some(record.name.clone());
    embedded_set(ir, body_positions, record, bodies, losses);
    definition.bodies = bodies.to_vec();
    part_properties(ctx, ir, record, &mut definition, key)?;
    if let Some(mass) = mass_properties(record, &definition_id, key, losses) {
        ir.model.mass_properties.push(mass);
    }
    ir.model.product_definitions.push(definition);
    Ok(definition_id)
}

fn part_properties(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    part: &SceneRecord,
    definition: &mut ProductDefinition,
    rank: u64,
) -> Result<(), CodecError> {
    ctx.charge_entities(
        u64_from_index(part.properties.len()),
        "IronCAD part and assembly properties",
    )?;
    for (index, (name, value)) in part.properties.iter().enumerate() {
        let field = match (name.as_str(), value) {
            ("PartName", PropertyValue::Text(_)) => Some(&mut definition.label),
            ("Part Number", PropertyValue::Text(_)) => Some(&mut definition.part_number),
            ("Description", PropertyValue::Text(_)) => Some(&mut definition.description),
            ("Title", PropertyValue::Text(_)) => Some(&mut definition.title),
            ("PartMass" | "MassDensity", PropertyValue::Real(stored))
                if PositiveReal::new(*stored).is_some() && part.property(name) == Some(value) =>
            {
                continue;
            }
            _ => None,
        };
        if let (Some(field), PropertyValue::Text(text)) = (field, value) {
            if field.get_or_insert_with(|| text.clone()) == text {
                continue;
            }
        }
        let value = match value {
            PropertyValue::Real(value) => AttributeValue::float(*value),
            PropertyValue::Integer(value) => Some(AttributeValue::Integer(i64::from(*value))),
            PropertyValue::Text(text) => Some(AttributeValue::String(text.clone())),
        };
        ir.model.attributes.push(SourceAttribute {
            values: vec![value],
            ..SourceAttribute::new(
                AttributeId::compose(
                    &cadmpeg_ir::identity_namespace!("ironcad", "model", "attribute"),
                    IdentityKey::from(rank).dash(index),
                ),
                AttributeTarget::ProductDefinition(definition.id.clone()).into(),
                name.clone(),
            )
        });
    }
    Ok(())
}

fn mass_properties(
    part: &SceneRecord,
    definition: &ProductDefinitionId,
    rank: u64,
    losses: &mut Vec<LossNote>,
) -> Option<MassProperties> {
    let real = |name: &str| match part.property(name) {
        Some(PropertyValue::Real(value)) => Some(*value),
        _ => None,
    };
    // A stored zero states no value.
    let mut positive = |name: &str, factor: f64| {
        let stated = real(name)?;
        let value = PositiveReal::new(stated * factor);
        if value.is_none() && stated != 0.0 {
            losses.push(IronCadLossCode::PropertyUnread.note(format!(
                "the {name} {stated} of {definition} is not a positive finite number in the \
                 document units; it is not transferred"
            )));
        }
        value
    };
    let mass = positive("PartMass", 1.0);
    let density = positive("MassDensity", KG_PER_M3_TO_KG_PER_MM3);
    if mass.is_none() && density.is_none() {
        return None;
    }
    Some(MassProperties {
        id: MassPropertiesId::compose(
            &cadmpeg_ir::identity_namespace!("ironcad", "model", "mass-properties"),
            rank,
        ),
        target: InstanceTarget::new(PhysicsTarget::Definition {
            definition: definition.clone(),
        }),
        mass,
        density,
        center_of_mass: None,
        inertia: None,
        material: None,
    })
}

fn unit_losses(scene: Option<units::SceneUnits>, losses: &mut Vec<LossNote>) -> Option<UnitSystem> {
    let Some(scene) = scene else {
        losses.push(IronCadLossCode::UnitsUnrecognized.note(format!(
            "`{DOCUMENT_DATA}`: the stream holds no unit entry; the units are not stated"
        )));
        return None;
    };
    for note in scene.unrecognized {
        losses.push(IronCadLossCode::UnitsUnrecognized.note(format!("`{DOCUMENT_DATA}`: {note}")));
    }
    for note in scene.conflicts {
        losses.push(IronCadLossCode::UnitsScaleConflict.note(format!("`{DOCUMENT_DATA}`: {note}")));
    }
    scene.units
}

/// The kernel bytes of a record as a native record that can hold content of
/// `class` undecoded.
fn retained_record(
    ctx: &DecodeContext<'_>,
    bytes: View<'_>,
    ordinal: usize,
    class: ArenaClass,
) -> Result<UnknownRecord, CodecError> {
    Ok(UnknownRecord::retained(
        UnknownId::mint(format!("ironcad:source:kernel-record#{ordinal}"))
            .map_err(CodecError::malformed)?,
        u64_from_index(bytes.start()),
        ctx.retained_copy(bytes.window(), "IronCAD kernel record")?,
        Vec::new(),
    )
    .with_untyped([class]))
}

fn scene_streams(snapshot: &CompoundSnapshot<'_>, losses: &mut Vec<LossNote>) {
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let read = [
            BREP_DATA,
            PUBLIC_ACCESS,
            PUBLIC_ACCESS_DATA,
            DOCUMENT_DATA,
            SHAPE_CONTENTS,
            SHARED_OBJECTS,
            ANIMATION,
            PREVIEW,
            IMAGE_DATA,
            PMI_DRAFT_DB,
            VIEW,
            META_INFO,
            HSF,
            SUMMARY_INFORMATION,
            DOCUMENT_SUMMARY_INFORMATION,
        ]
        .iter()
        .any(|name| stream.path().eq_ignore_ascii_case(name))
            || vba::reads(stream.path());
        if read || stream.logical_size() == 0 || stream.chain_error().is_some() {
            continue;
        }
        let state = if stream.path().eq_ignore_ascii_case(SHAPE_DATA) {
            "is decoded in part"
        } else {
            "is not decoded"
        };
        losses.push(container::pending(stream, format_args!("{state}")));
    }
}

#[cfg(test)]
mod tests;
